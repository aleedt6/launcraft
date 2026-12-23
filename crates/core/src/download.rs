use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use sha1::{Digest, Sha1};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;

use crate::error::{CoreError, IoResultExt};
use crate::fetch::{ensure_allowed_url, hex};
use crate::install::{DownloadTask, InstallProgress, Stage};

pub(crate) struct DownloadEngine<'a> {
    client: &'a reqwest::Client,
    max_attempts: u32,
    retry_delay: Duration,
    concurrency: usize,
}

pub(crate) struct AttemptFailure {
    pub(crate) retryable: bool,
    pub(crate) error: CoreError,
}

impl AttemptFailure {
    pub(crate) fn retryable(error: CoreError) -> Self {
        Self {
            retryable: true,
            error,
        }
    }

    pub(crate) fn fatal(error: CoreError) -> Self {
        Self {
            retryable: false,
            error,
        }
    }
}

impl<'a> DownloadEngine<'a> {
    pub(crate) fn new(
        client: &'a reqwest::Client,
        max_attempts: u32,
        retry_delay: Duration,
        concurrency: usize,
    ) -> Self {
        Self {
            client,
            max_attempts: max_attempts.max(1),
            retry_delay,
            concurrency: concurrency.max(1),
        }
    }

    /// Returns the tasks whose destination is missing, damaged or of a different size.
    pub(crate) async fn pending_tasks(
        &self,
        tasks: &[DownloadTask],
    ) -> Result<Vec<DownloadTask>, CoreError> {
        let mut pending = Vec::new();
        for task in tasks {
            if file_matches(&task.dest, &task.sha1, task.size).await? {
                #[cfg(unix)]
                if task.executable {
                    make_executable(&task.dest)?;
                }
                continue;
            }
            if let Some(parent) = task.dest.parent() {
                fs::create_dir_all(parent).await.at(parent)?;
            }
            pending.push(task.clone());
        }
        Ok(pending)
    }

    pub(crate) async fn run(
        &self,
        stage: Stage,
        tasks: Vec<DownloadTask>,
        progress: &(dyn Fn(InstallProgress) + Send + Sync),
    ) -> Result<(), CoreError> {
        let total_files = tasks.len();
        let total_bytes: u64 = tasks.iter().map(|task| task.size.unwrap_or(0)).sum();
        let mut completed_files = 0;
        let mut completed_bytes = 0;
        progress(InstallProgress {
            stage,
            completed_files,
            total_files,
            completed_bytes,
            total_bytes,
        });
        let mut stream = stream::iter(tasks.into_iter().map(|task| self.download_one(task)))
            .buffer_unordered(self.concurrency);
        while let Some(result) = stream.next().await {
            let size = result?;
            completed_files += 1;
            completed_bytes += size.unwrap_or(0);
            progress(InstallProgress {
                stage,
                completed_files,
                total_files,
                completed_bytes,
                total_bytes,
            });
        }
        Ok(())
    }

    async fn download_one(&self, task: DownloadTask) -> Result<Option<u64>, CoreError> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            match self.download_once(&task).await {
                Ok(()) => return Ok(task.size),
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
                        url: task.url.clone(),
                        attempts: attempt,
                        reason,
                    });
                }
            }
        }
    }

    async fn download_once(&self, task: &DownloadTask) -> Result<(), AttemptFailure> {
        ensure_allowed_url(&task.url).map_err(AttemptFailure::fatal)?;
        let part = part_path(&task.dest);
        let mut existing = part_len(&part).await;
        if task.size.is_some_and(|size| existing > size) {
            remove_if_exists(&part)
                .await
                .map_err(AttemptFailure::fatal)?;
            existing = 0;
        }
        let complete_part = existing > 0 && task.size == Some(existing);
        if !complete_part {
            self.fetch_into_part(task, &part, existing).await?;
        }
        verify_part(&part, &task.sha1).await?;
        install_part(&part, &task.dest).await?;
        #[cfg(unix)]
        if task.executable {
            make_executable(&task.dest).map_err(AttemptFailure::fatal)?;
        }
        Ok(())
    }

    async fn fetch_into_part(
        &self,
        task: &DownloadTask,
        part: &Path,
        existing: u64,
    ) -> Result<(), AttemptFailure> {
        let url = ensure_allowed_url(&task.url).map_err(AttemptFailure::fatal)?;
        let mut request = self.client.get(url);
        if existing > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
        }
        let mut response = request.send().await.map_err(|source| {
            AttemptFailure::retryable(CoreError::Http {
                url: task.url.clone(),
                source,
            })
        })?;
        let status = response.status();
        let offset = match status.as_u16() {
            200 => 0,
            206 if existing > 0 => existing,
            416 => {
                remove_if_exists(part)
                    .await
                    .map_err(AttemptFailure::fatal)?;
                return Err(AttemptFailure::retryable(CoreError::HttpStatus {
                    url: task.url.clone(),
                    status: 416,
                }));
            }
            408 | 429 | 500..=599 => {
                return Err(AttemptFailure::retryable(CoreError::HttpStatus {
                    url: task.url.clone(),
                    status: status.as_u16(),
                }));
            }
            _ => {
                return Err(AttemptFailure::fatal(CoreError::HttpStatus {
                    url: task.url.clone(),
                    status: status.as_u16(),
                }));
            }
        };
        let mut file = open_part(part, offset > 0).await.map_err(|source| {
            AttemptFailure::fatal(CoreError::Io {
                path: part.to_path_buf(),
                source,
            })
        })?;
        let mut written = offset;
        while let Some(chunk) = response.chunk().await.map_err(|source| {
            AttemptFailure::retryable(CoreError::Http {
                url: task.url.clone(),
                source,
            })
        })? {
            file.write_all(&chunk).await.map_err(|source| {
                AttemptFailure::fatal(CoreError::Io {
                    path: part.to_path_buf(),
                    source,
                })
            })?;
            written += chunk.len() as u64;
            if task.size.is_some_and(|size| written > size) {
                drop(file);
                remove_if_exists(part)
                    .await
                    .map_err(AttemptFailure::fatal)?;
                return Err(AttemptFailure::retryable(CoreError::DownloadFailed {
                    url: task.url.clone(),
                    attempts: 0,
                    reason: "server sent more bytes than expected".to_owned(),
                }));
            }
        }
        file.flush().await.map_err(|source| {
            AttemptFailure::fatal(CoreError::Io {
                path: part.to_path_buf(),
                source,
            })
        })?;
        if let Some(size) = task.size
            && written != size
        {
            return Err(AttemptFailure::retryable(CoreError::DownloadFailed {
                url: task.url.clone(),
                attempts: 0,
                reason: format!("incomplete download: {written} of {size} bytes"),
            }));
        }
        Ok(())
    }
}

async fn open_part(part: &Path, append: bool) -> std::io::Result<fs::File> {
    if append {
        OpenOptions::new().append(true).open(part).await
    } else {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part)
            .await
    }
}

async fn verify_part(part: &Path, expected: &str) -> Result<(), AttemptFailure> {
    let path = part.to_path_buf();
    let hash = tokio::task::spawn_blocking(move || hash_file(&path))
        .await
        .map_err(|error| {
            AttemptFailure::retryable(CoreError::Io {
                path: part.to_path_buf(),
                source: std::io::Error::other(error),
            })
        })?;
    let actual = hash.map_err(|source| {
        AttemptFailure::fatal(CoreError::Io {
            path: part.to_path_buf(),
            source,
        })
    })?;
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        remove_if_exists(part)
            .await
            .map_err(AttemptFailure::fatal)?;
        Err(AttemptFailure::retryable(CoreError::ChecksumMismatch {
            what: "download",
            expected: expected.to_owned(),
            actual,
        }))
    }
}

async fn install_part(part: &Path, dest: &Path) -> Result<(), AttemptFailure> {
    if exists(dest).await {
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
    })
}

async fn file_matches(
    dest: &Path,
    expected_sha1: &str,
    expected_size: Option<u64>,
) -> Result<bool, CoreError> {
    let metadata = match fs::metadata(dest).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(source) => {
            return Err(CoreError::Io {
                path: dest.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.is_file() {
        return Ok(false);
    }
    if expected_size.is_some_and(|size| metadata.len() != size) {
        return Ok(false);
    }
    let path = dest.to_path_buf();
    let expected = expected_sha1.to_ascii_lowercase();
    let matches =
        tokio::task::spawn_blocking(move || hash_file(&path).map(|actual| actual == expected))
            .await
            .map_err(|error| CoreError::Io {
                path: dest.to_path_buf(),
                source: std::io::Error::other(error),
            })?
            .at(dest)?;
    Ok(matches)
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

async fn exists(path: &Path) -> bool {
    fs::try_exists(path).await.unwrap_or(false)
}

async fn part_len(part: &Path) -> u64 {
    fs::metadata(part)
        .await
        .map_or(0, |metadata| metadata.len())
}

async fn remove_if_exists(path: &Path) -> Result<(), CoreError> {
    match fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(CoreError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), CoreError> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).at(path)
}
