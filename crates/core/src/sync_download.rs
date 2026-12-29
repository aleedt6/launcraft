use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, StreamExt};
use reqwest::redirect::Policy;
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;

use launcraft_pack_format::{Manifest, TrustedKey, is_allowed_redirect_host, verify_and_parse};

use crate::download::AttemptFailure;
use crate::error::CoreError;
use crate::fetch::{USER_AGENT, ensure_allowed_url, fetch_bytes};
use crate::sync_plan::{DownloadSpec, sha512_file};

/// Network operations the sync needs. The real implementation uses reqwest.
pub(crate) trait SyncFetch: Send + Sync {
    async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, CoreError>;
    async fn fetch_to_file(&self, url: &str, part: &Path) -> Result<(), AttemptFailure>;
}

/// Real HTTP transport: refuses redirects outside the download allowlist.
pub(crate) struct HttpFetch {
    client: reqwest::Client,
}

impl HttpFetch {
    pub(crate) fn new() -> Result<Self, CoreError> {
        let policy = Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                return attempt.error("too many redirects");
            }
            let url = attempt.url();
            let host = url.host_str().unwrap_or_default();
            let https_allowed = url.scheme() == "https" && is_allowed_redirect_host(host);
            let loopback =
                url.scheme() == "http" && matches!(host, "127.0.0.1" | "localhost" | "::1");
            if https_allowed || loopback {
                attempt.follow()
            } else {
                attempt.error("redirect to a forbidden host")
            }
        });
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .redirect(policy)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|source| CoreError::Http {
                url: "HTTP client".to_owned(),
                source,
            })?;
        Ok(Self { client })
    }
}

impl SyncFetch for HttpFetch {
    async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, CoreError> {
        fetch_bytes(&self.client, url, None, "download").await
    }

    async fn fetch_to_file(&self, url: &str, part: &Path) -> Result<(), AttemptFailure> {
        let response = self.client.get(url).send().await.map_err(|source| {
            AttemptFailure::retryable(CoreError::Http {
                url: url.to_owned(),
                source,
            })
        })?;
        let status = response.status();
        if !status.is_success() {
            let error = CoreError::HttpStatus {
                url: url.to_owned(),
                status: status.as_u16(),
            };
            return Err(if matches!(status.as_u16(), 408 | 429 | 500..=599) {
                AttemptFailure::retryable(error)
            } else {
                AttemptFailure::fatal(error)
            });
        }
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part)
            .await
            .map_err(|source| write_failure(part, source))?;
        let mut response = response;
        while let Some(chunk) = response.chunk().await.map_err(|source| {
            AttemptFailure::retryable(CoreError::Http {
                url: url.to_owned(),
                source,
            })
        })? {
            file.write_all(&chunk)
                .await
                .map_err(|source| write_failure(part, source))?;
        }
        file.flush()
            .await
            .map_err(|source| write_failure(part, source))?;
        Ok(())
    }
}

fn write_failure(part: &Path, source: std::io::Error) -> AttemptFailure {
    AttemptFailure::fatal(CoreError::Io {
        path: part.to_path_buf(),
        source,
    })
}

pub(crate) async fn fetch_manifest<F: SyncFetch>(
    transport: &F,
    url: &str,
    key: &TrustedKey,
) -> Result<Manifest, CoreError> {
    let manifest_bytes = transport.fetch_bytes(url).await?;
    let signature_url = format!("{url}.minisig");
    let signature_bytes = transport.fetch_bytes(&signature_url).await?;
    let signature = String::from_utf8(signature_bytes).map_err(|_| {
        CoreError::Manifest(launcraft_pack_format::PackError::Signature(
            "signature is not valid UTF-8".to_owned(),
        ))
    })?;
    verify_and_parse(key, &manifest_bytes, &signature).map_err(CoreError::Manifest)
}

/// Downloads, verifies (size + SHA-512) and stages files before any instance change.
pub(crate) struct StagingDownload<'a, F: SyncFetch> {
    pub transport: &'a F,
    pub concurrency: usize,
    pub max_attempts: u32,
    pub retry_delay: Duration,
}

impl<F: SyncFetch> StagingDownload<'_, F> {
    pub(crate) async fn fetch_all(
        &self,
        staging_dir: &Path,
        downloads: &[DownloadSpec],
    ) -> Result<(), CoreError> {
        if downloads.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(staging_dir)
            .await
            .map_err(|source| CoreError::Io {
                path: staging_dir.to_path_buf(),
                source,
            })?;
        // Keep at most `concurrency` downloads in flight. After the first failure no
        // new download starts, but the in-flight ones are awaited before returning:
        // their blocking file writes must finish so the caller can remove `staging/`
        // without racing against a late directory or file creation.
        let mut queue = downloads.iter();
        let mut in_flight = FuturesUnordered::new();
        let mut failure: Option<CoreError> = None;
        loop {
            if failure.is_none() {
                while in_flight.len() < self.concurrency.max(1) {
                    let Some(spec) = queue.next() else { break };
                    in_flight.push(self.fetch_one(staging_dir, spec));
                }
            }
            let Some(result) = in_flight.next().await else {
                break;
            };
            if let Err(error) = result
                && failure.is_none()
            {
                failure = Some(error);
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    async fn fetch_one(&self, staging_dir: &Path, spec: &DownloadSpec) -> Result<(), CoreError> {
        ensure_allowed_url(&spec.url)?;
        let dest = staging_dir.join(&spec.staging);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|source| CoreError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
        }
        let part = part_path(&dest);
        let mut attempt = 0;
        loop {
            attempt += 1;
            match self.attempt(spec, &dest, &part).await {
                Ok(()) => return Ok(()),
                Err(failure) if failure.retryable && attempt < self.max_attempts => {
                    let factor = 1u32 << (attempt - 1).min(2);
                    tokio::time::sleep(self.retry_delay * factor).await;
                }
                Err(failure) => {
                    let reason = match failure.error {
                        CoreError::DownloadFailed { reason, .. } => reason,
                        other => other.to_string(),
                    };
                    return Err(CoreError::DownloadFailed {
                        url: spec.url.clone(),
                        attempts: attempt,
                        reason,
                    });
                }
            }
        }
    }

    async fn attempt(
        &self,
        spec: &DownloadSpec,
        dest: &Path,
        part: &Path,
    ) -> Result<(), AttemptFailure> {
        self.transport.fetch_to_file(&spec.url, part).await?;
        let metadata = fs::metadata(part).await.map_err(|source| {
            AttemptFailure::retryable(CoreError::Io {
                path: part.to_path_buf(),
                source,
            })
        })?;
        if metadata.len() != spec.size {
            remove_part(part).await;
            return Err(AttemptFailure::retryable(CoreError::DownloadFailed {
                url: spec.url.clone(),
                attempts: 0,
                reason: format!(
                    "incomplete download: {} of {} bytes",
                    metadata.len(),
                    spec.size
                ),
            }));
        }
        let path = part.to_path_buf();
        let actual = tokio::task::spawn_blocking(move || sha512_file(&path))
            .await
            .map_err(|error| {
                AttemptFailure::retryable(CoreError::SyncState(format!(
                    "hash task failed: {error}"
                )))
            })?
            .map_err(AttemptFailure::retryable)?;
        if !actual.eq_ignore_ascii_case(&spec.sha512) {
            remove_part(part).await;
            return Err(AttemptFailure::retryable(CoreError::ChecksumMismatch {
                what: "download",
                expected: spec.sha512.clone(),
                actual,
            }));
        }
        if fs::try_exists(dest).await.unwrap_or(false) {
            fs::remove_file(dest).await.map_err(|source| {
                AttemptFailure::fatal(CoreError::Io {
                    path: dest.to_path_buf(),
                    source,
                })
            })?;
        }
        fs::rename(part, dest).await.map_err(|source| {
            AttemptFailure::fatal(CoreError::Io {
                path: dest.to_path_buf(),
                source,
            })
        })?;
        Ok(())
    }
}

async fn remove_part(part: &Path) {
    match fs::remove_file(part).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => eprintln!("warning: could not remove {}: {error}", part.display()),
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}
