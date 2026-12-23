use sha1::{Digest, Sha1};
use url::Url;

use crate::error::CoreError;

pub(crate) const USER_AGENT: &str = concat!("Launcraft/", env!("CARGO_PKG_VERSION"));

/// Accepts HTTPS URLs and plain HTTP only for loopback addresses (tests and local mirrors).
pub(crate) fn ensure_allowed_url(raw: &str) -> Result<Url, CoreError> {
    let url = Url::parse(raw).map_err(|_| CoreError::InvalidUrl {
        url: raw.to_owned(),
        reason: "not a valid URL",
    })?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "::1"));
    match url.scheme() {
        "https" => Ok(url),
        "http" if loopback => Ok(url),
        _ => Err(CoreError::InvalidUrl {
            url: raw.to_owned(),
            reason: "only HTTPS URLs are allowed",
        }),
    }
}

pub(crate) fn sha1_hex(data: &[u8]) -> String {
    hex(&Sha1::digest(data))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

pub(crate) fn is_sha1_lowercase(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) async fn fetch_bytes(
    client: &reqwest::Client,
    raw_url: &str,
    expected_sha1: Option<&str>,
    what: &'static str,
) -> Result<Vec<u8>, CoreError> {
    let url = ensure_allowed_url(raw_url)?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|source| CoreError::Http {
            url: raw_url.to_owned(),
            source,
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(CoreError::HttpStatus {
            url: raw_url.to_owned(),
            status: status.as_u16(),
        });
    }
    let bytes = response.bytes().await.map_err(|source| CoreError::Http {
        url: raw_url.to_owned(),
        source,
    })?;
    if let Some(expected) = expected_sha1 {
        let actual = sha1_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(CoreError::ChecksumMismatch {
                what,
                expected: expected.to_owned(),
                actual,
            });
        }
    }
    Ok(bytes.to_vec())
}

pub(crate) fn parse_json<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    what: &'static str,
) -> Result<T, CoreError> {
    serde_json::from_slice(bytes).map_err(|source| CoreError::Json { what, source })
}
