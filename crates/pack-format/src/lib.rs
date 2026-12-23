//! Manifest of the Launcraft modpack (`pack.json`): schema, validation and signature.

mod manifest;
mod path;
mod url;

pub use manifest::{FilePolicy, Manifest, ManifestFile, PackError};
pub use path::validate_relative_path;
pub use url::{ALLOWED_DOWNLOAD_HOSTS, ALLOWED_REDIRECT_HOSTS, is_allowed_redirect_host};

use minisign_verify::{PublicKey, Signature};

/// Schema version of the manifest understood by this crate.
pub const SCHEMA_VERSION: u32 = 1;

/// Base64 public key that signs the Launcraft modpack.
pub const PACK_PUBLIC_KEY_BASE64: &str = "RWQ9yV3qrYYFRfiqEuRkaAtNRyXaBEkb+o07Yr1vM342ZNn4qjDYXvLc";

/// Public key trusted by the launcher to verify manifests.
#[derive(Debug, Clone)]
pub struct TrustedKey(PublicKey);

impl TrustedKey {
    /// Parses a base64-encoded Minisign public key.
    pub fn from_base64(public_key_base64: &str) -> Result<Self, PackError> {
        PublicKey::from_base64(public_key_base64.trim())
            .map(Self)
            .map_err(|error| PackError::PublicKey(error.to_string()))
    }

    /// Returns the key that signs the Launcraft modpack.
    pub fn pack() -> Result<Self, PackError> {
        Self::from_base64(PACK_PUBLIC_KEY_BASE64)
    }
}

/// Verifies the Minisign signature of a manifest and parses it.
///
/// The signature must cover the exact bytes of the manifest.
pub fn verify_and_parse(
    public_key: &TrustedKey,
    manifest_bytes: &[u8],
    signature_text: &str,
) -> Result<Manifest, PackError> {
    let signature = Signature::decode(signature_text)
        .map_err(|error| PackError::Signature(error.to_string()))?;
    public_key
        .0
        .verify(manifest_bytes, &signature, false)
        .map_err(|error| PackError::Signature(error.to_string()))?;
    Manifest::from_json(manifest_bytes)
}
