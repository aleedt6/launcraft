#![allow(dead_code)]

use std::io::Cursor;

use minisign::{KeyAlgorithm, KeyPair, SecretKey};
use serde_json::{Value, json};

pub struct Signer {
    public_key_base64: String,
    secret_key: SecretKey,
}

impl Signer {
    pub fn generate() -> Self {
        let keypair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)
            .expect("generate test key");
        Self {
            public_key_base64: keypair.pk.to_base64(),
            secret_key: keypair.sk,
        }
    }

    pub fn public_key_base64(&self) -> &str {
        &self.public_key_base64
    }

    pub fn sign(&self, data: &[u8]) -> String {
        minisign::sign(
            None,
            &self.secret_key,
            Cursor::new(data),
            Some("timestamp:0\tfile:pack.json"),
            Some("test signature"),
        )
        .expect("sign manifest")
        .into_string()
    }
}

pub fn sha512(byte: &str) -> String {
    byte.repeat(64)
}

pub fn valid_manifest() -> Value {
    json!({
        "schema": 1,
        "sequence": 12,
        "version": "1.4.0",
        "minecraft": "1.21.1",
        "fabric_loader": "0.20.1",
        "min_launcher": "1.0.0",
        "files": [
            {
                "path": "mods/sodium.jar",
                "sha512": sha512("ab"),
                "size": 1_578_370,
                "url": "https://cdn.modrinth.com/data/AANobbMI/versions/abc123/sodium-fabric-0.8.15.jar",
                "policy": "enforce"
            },
            {
                "path": "config/sodium-options.json",
                "sha512": sha512("cd"),
                "size": 120,
                "url": "https://github.com/aleedt6/launcraft-pack/releases/download/pack-12/sodium-options.json",
                "policy": "once"
            }
        ]
    })
}

pub fn parse(
    value: &Value,
) -> Result<launcraft_pack_format::Manifest, launcraft_pack_format::PackError> {
    let bytes = serde_json::to_vec(value).expect("serialize JSON");
    launcraft_pack_format::Manifest::from_json(&bytes)
}
