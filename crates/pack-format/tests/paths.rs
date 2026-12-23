mod common;

use common::{parse, valid_manifest};
use launcraft_pack_format::PackError;
use serde_json::json;

#[test]
fn accepts_safe_relative_paths() {
    for path in [
        "mods/sodium.jar",
        "config/sodium-extra.json",
        "options.txt",
        "shaderpacks/Complementary.zip",
        "mods/1.21.1+fabric.jar",
        "config/with spaces.json",
    ] {
        let mut value = valid_manifest();
        value["files"][0]["path"] = json!(path);

        assert!(parse(&value).is_ok(), "{path} was rejected");
    }
}

#[test]
fn rejects_unsafe_paths_in_manifest() {
    let bad_paths = [
        "",
        "../mods/evil.jar",
        "mods/../../evil.jar",
        "mods/..",
        "/etc/passwd",
        "C:/Windows/System32/evil.jar",
        "C:evil.jar",
        "mods\\sodium.jar",
        "mods//sodium.jar",
        "mods/./sodium.jar",
        "mods/",
        "mods/CON",
        "mods/con.jar",
        "mods/NUL.txt",
        "mods/COM1",
        "mods/lpt9.zip",
        "mods/file:stream",
        "mods/a<b>.jar",
        "mods/a|b.jar",
        "mods/a?b.jar",
        "mods/a*b.jar",
        "mods/trailing.",
        "mods/trailing ",
        "mods/\u{0000}.jar",
        "mods/new\nline.jar",
        "mods/PRN",
        "mods/AUX.json",
    ];

    for path in bad_paths {
        let mut value = valid_manifest();
        value["files"][0]["path"] = json!(path);

        let error = parse(&value).expect_err("unsafe path must be rejected");
        assert!(
            matches!(error, PackError::UnsafePath { .. }),
            "{path:?} produced an unexpected error: {error}"
        );
    }
}
