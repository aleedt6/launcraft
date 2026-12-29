use std::fs;
use std::path::{Path, PathBuf};

use minisign::{KeyAlgorithm, KeyPair};

use crate::error::{IoResultExt, PackctlError};

/// A freshly generated Minisign signing key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedKey {
    pub public_key_base64: String,
    pub secret_key_path: PathBuf,
}

/// Generates an unencrypted Ed25519 Minisign key pair and writes the secret key to `out`.
///
/// `publish` reads that file with `into_unencrypted_secret_key`, so no password is used.
pub fn generate_key(out: &Path, force: bool) -> Result<GeneratedKey, PackctlError> {
    if out.exists() && !force {
        return Err(PackctlError::Key(format!(
            "{} already exists; pass --force to overwrite it",
            out.display()
        )));
    }
    let keypair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)
        .map_err(|error| PackctlError::Key(error.to_string()))?;
    let secret_box = keypair
        .sk
        .to_box(Some("Launcraft modpack signing key"))
        .map_err(|error| PackctlError::Key(error.to_string()))?;
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    fs::write(out, secret_box.into_string()).at(out)?;
    Ok(GeneratedKey {
        public_key_base64: keypair.pk.to_base64(),
        secret_key_path: out.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use launcraft_pack_format::{Manifest, SCHEMA_VERSION, TrustedKey, verify_and_parse};
    use minisign::{SecretKeyBox, sign};
    use semver::Version;

    use super::*;

    #[test]
    fn generates_a_key_that_signs_and_verifies_manifests() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("keys/pack-signing.key");
        let generated = generate_key(&path, false).expect("generate key");
        assert!(matches!(
            generate_key(&path, false),
            Err(PackctlError::Key(_))
        ));

        let key = TrustedKey::from_base64(&generated.public_key_base64).expect("trusted key");
        let text = fs::read_to_string(&path).expect("key file");
        let secret = SecretKeyBox::from_string(&text)
            .expect("secret key box")
            .into_unencrypted_secret_key()
            .expect("unencrypted secret key");
        let manifest = Manifest {
            schema: SCHEMA_VERSION,
            sequence: 2,
            version: Version::new(1, 1, 0),
            minecraft: "1.21.1".to_owned(),
            fabric_loader: "0.20.1".to_owned(),
            min_launcher: Version::new(1, 0, 0),
            files: Vec::new(),
        };
        let bytes = manifest.to_json().expect("manifest json");
        let signature = sign(None, &secret, Cursor::new(&bytes), None, None)
            .expect("sign")
            .into_string();

        let verified = verify_and_parse(&key, &bytes, &signature).expect("verified manifest");
        assert_eq!(verified.sequence, 2);
    }
}
