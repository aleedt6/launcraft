mod common;

use common::{Signer, valid_manifest};
use launcraft_pack_format::{PackError, TrustedKey, verify_and_parse};
use serde_json::Value;

fn signed_manifest(signer: &Signer, value: &Value) -> (Vec<u8>, String) {
    let bytes = serde_json::to_vec(value).expect("serialize manifest");
    let signature = signer.sign(&bytes);
    (bytes, signature)
}

fn trusted_key(signer: &Signer) -> TrustedKey {
    TrustedKey::from_base64(signer.public_key_base64()).expect("trusted key")
}

fn corrupt_signature(signature: &str) -> String {
    let mut lines: Vec<String> = signature.lines().map(str::to_owned).collect();
    let payload = &mut lines[1];
    let mut bytes = payload.clone().into_bytes();
    let middle = bytes.len() / 2;
    bytes[middle] = if bytes[middle] == b'A' { b'B' } else { b'A' };
    *payload = String::from_utf8(bytes).expect("utf8");
    lines.join("\n")
}

#[test]
fn verifies_manifest_signed_by_trusted_key() {
    let signer = Signer::generate();
    let (bytes, signature) = signed_manifest(&signer, &valid_manifest());

    let manifest =
        verify_and_parse(&trusted_key(&signer), &bytes, &signature).expect("verified manifest");

    assert_eq!(manifest.sequence, 12);
    assert_eq!(manifest.files.len(), 2);
    assert_eq!(manifest.files[0].path, "mods/sodium.jar");
}

#[test]
fn rejects_manifest_modified_after_signing() {
    let signer = Signer::generate();
    let (bytes, signature) = signed_manifest(&signer, &valid_manifest());
    let modified = String::from_utf8(bytes)
        .expect("utf8")
        .replace("\"sequence\":12", "\"sequence\":13");

    let error = verify_and_parse(&trusted_key(&signer), modified.as_bytes(), &signature)
        .expect_err("tampered manifest must fail");

    assert!(
        matches!(error, PackError::Signature(_)),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_modified_signature() {
    let signer = Signer::generate();
    let (bytes, signature) = signed_manifest(&signer, &valid_manifest());

    let error = verify_and_parse(
        &trusted_key(&signer),
        &bytes,
        &corrupt_signature(&signature),
    )
    .expect_err("corrupt signature must fail");

    assert!(
        matches!(error, PackError::Signature(_)),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_manifest_signed_by_another_key() {
    let signer = Signer::generate();
    let other = Signer::generate();
    let (bytes, signature) = signed_manifest(&other, &valid_manifest());

    let error = verify_and_parse(&trusted_key(&signer), &bytes, &signature)
        .expect_err("foreign signature must fail");

    assert!(
        matches!(error, PackError::Signature(_)),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_malformed_signature_text() {
    let signer = Signer::generate();
    let (bytes, _) = signed_manifest(&signer, &valid_manifest());

    let error = verify_and_parse(&trusted_key(&signer), &bytes, "not a signature")
        .expect_err("malformed signature must fail");

    assert!(
        matches!(error, PackError::Signature(_)),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_invalid_public_key() {
    assert!(matches!(
        TrustedKey::from_base64("not-a-key"),
        Err(PackError::PublicKey(_))
    ));
}

#[test]
fn verifies_fixture_signed_with_production_key() {
    let key = TrustedKey::pack().expect("embedded production key");

    let manifest = verify_and_parse(
        &key,
        include_bytes!("fixtures/pack.json"),
        include_str!("fixtures/pack.json.minisig"),
    )
    .expect("fixture signed with the production key");

    assert_eq!(manifest.sequence, 1);
    assert_eq!(manifest.version.to_string(), "1.0.0");
}

#[test]
fn embedded_pack_key_is_valid_and_rejects_foreign_signatures() {
    let key = TrustedKey::pack().expect("embedded production key");
    let signer = Signer::generate();
    let (bytes, signature) = signed_manifest(&signer, &valid_manifest());

    let error = verify_and_parse(&key, &bytes, &signature)
        .expect_err("production key must reject a foreign signature");

    assert!(
        matches!(error, PackError::Signature(_)),
        "unexpected error: {error}"
    );
}
