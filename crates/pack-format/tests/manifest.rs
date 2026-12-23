mod common;

use common::{parse, sha512, valid_manifest};
use launcraft_pack_format::{FilePolicy, Manifest, PackError, SCHEMA_VERSION};
use serde_json::{Value, json};

fn files_array(value: &mut Value) -> &mut Vec<Value> {
    value["files"].as_array_mut().expect("files array")
}

#[test]
fn parses_and_validates_a_manifest() {
    let manifest = parse(&valid_manifest()).expect("valid manifest");

    assert_eq!(manifest.schema, SCHEMA_VERSION);
    assert_eq!(manifest.sequence, 12);
    assert_eq!(manifest.version.to_string(), "1.4.0");
    assert_eq!(manifest.minecraft, "1.21.1");
    assert_eq!(manifest.fabric_loader, "0.20.1");
    assert_eq!(manifest.min_launcher.to_string(), "1.0.0");
    assert_eq!(manifest.files.len(), 2);
    assert_eq!(manifest.files[0].policy, FilePolicy::Enforce);
    assert_eq!(manifest.files[1].policy, FilePolicy::Once);
}

#[test]
fn round_trips_through_json() {
    let manifest = parse(&valid_manifest()).expect("valid manifest");
    let bytes = manifest.to_json().expect("serialize manifest");

    assert_eq!(Manifest::from_json(&bytes).expect("reparse"), manifest);
}

#[test]
fn rejects_unsupported_schema() {
    for schema in [0, 2, 99] {
        let mut value = valid_manifest();
        value["schema"] = json!(schema);

        assert!(
            matches!(
                parse(&value),
                Err(PackError::UnsupportedSchema { found, supported })
                    if found == schema && supported == SCHEMA_VERSION
            ),
            "schema {schema} was accepted"
        );
    }
}

#[test]
fn rejects_zero_sequence() {
    let mut value = valid_manifest();
    value["sequence"] = json!(0);

    assert!(matches!(parse(&value), Err(PackError::ZeroSequence)));
}

#[test]
fn rejects_invalid_versions() {
    for field in ["version", "min_launcher"] {
        for bad in ["1.4", "v1.0.0", "", "latest", "1.0.0.0"] {
            let mut value = valid_manifest();
            value[field] = json!(bad);

            assert!(
                matches!(parse(&value), Err(PackError::Json(_))),
                "{field} = {bad:?} was accepted"
            );
        }
    }
}

#[test]
fn rejects_invalid_game_fields() {
    for field in ["minecraft", "fabric_loader"] {
        for bad in ["", "1.21.1 ", "1.21.1;rm -rf", "1.21.1/../x"] {
            let mut value = valid_manifest();
            value[field] = json!(bad);

            assert!(
                matches!(parse(&value), Err(PackError::InvalidGameField { field: f }) if f == field),
                "{field} = {bad:?} was accepted"
            );
        }
    }
}

#[test]
fn rejects_unknown_fields() {
    let mut value = valid_manifest();
    value["extra"] = json!(true);
    assert!(matches!(parse(&value), Err(PackError::Json(_))));

    let mut value = valid_manifest();
    value["files"][0]["execute"] = json!(true);
    assert!(matches!(parse(&value), Err(PackError::Json(_))));
}

#[test]
fn rejects_duplicate_paths_ignoring_case() {
    let mut value = valid_manifest();
    let duplicate = value["files"][0].clone();
    files_array(&mut value).push(duplicate);
    assert!(matches!(
        parse(&value),
        Err(PackError::DuplicatePath { .. })
    ));

    let mut value = valid_manifest();
    let mut other = value["files"][0].clone();
    other["path"] = json!("mods/SODIUM.jar");
    files_array(&mut value).push(other);
    assert!(matches!(
        parse(&value),
        Err(PackError::DuplicatePath { .. })
    ));
}

#[test]
fn rejects_invalid_hash_and_zero_size() {
    for bad_hash in [json!("abc"), json!(sha512("AB")), json!(sha512("zz"))] {
        let mut value = valid_manifest();
        value["files"][0]["sha512"] = bad_hash;
        assert!(matches!(parse(&value), Err(PackError::InvalidHash { .. })));
    }

    let mut value = valid_manifest();
    value["files"][0]["size"] = json!(0);
    assert!(matches!(parse(&value), Err(PackError::ZeroSize { .. })));
}

#[test]
fn rejects_unknown_policy() {
    let mut value = valid_manifest();
    value["files"][0]["policy"] = json!("always");

    assert!(matches!(parse(&value), Err(PackError::Json(_))));
}

#[test]
fn applies_only_newer_sequences() {
    let manifest = parse(&valid_manifest()).expect("valid manifest");

    assert!(manifest.needs_update(None));
    assert!(manifest.needs_update(Some(11)));
    assert!(!manifest.needs_update(Some(12)));
    assert!(!manifest.needs_update(Some(13)));

    assert!(manifest.ensure_newer_than(11).is_ok());
    assert!(matches!(
        manifest.ensure_newer_than(12),
        Err(PackError::NotNewer {
            installed: 12,
            incoming: 12
        })
    ));
    assert!(matches!(
        manifest.ensure_newer_than(13),
        Err(PackError::NotNewer {
            installed: 13,
            incoming: 12
        })
    ));
}
