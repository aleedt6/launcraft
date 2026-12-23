mod common;

use common::{parse, valid_manifest};
use launcraft_pack_format::{PackError, is_allowed_redirect_host};
use serde_json::json;

#[test]
fn accepts_allowed_download_urls() {
    for url in [
        "https://cdn.modrinth.com/data/AANobbMI/versions/abc/sodium.jar",
        "https://github.com/aleedt6/launcraft-pack/releases/download/pack-12/file.jar",
        "https://GitHub.com/aleedt6/launcraft-pack/releases/download/pack-12/file.jar",
        "https://cdn.modrinth.com:443/data/x/file.jar",
    ] {
        let mut value = valid_manifest();
        value["files"][0]["url"] = json!(url);

        assert!(parse(&value).is_ok(), "{url} was rejected");
    }
}

#[test]
fn rejects_foreign_hosts_and_insecure_urls() {
    for url in [
        "http://cdn.modrinth.com/data/x/file.jar",
        "https://evil.example/file.jar",
        "https://cdn.modrinth.com.evil.example/file.jar",
        "https://evil-cdn.modrinth.com/file.jar",
        "https://user:pass@cdn.modrinth.com/file.jar",
        "https://cdn.modrinth.com@evil.example/file.jar",
        "https://cdn.modrinth.com:8443/file.jar",
        "https://github.com.evil.example/file.jar",
        "https://raw.githubusercontent.com/aleedt6/launcraft-pack/main/file.jar",
        "ftp://cdn.modrinth.com/file.jar",
        "file:///etc/passwd",
        "data:text/plain,hello",
        "not a url",
    ] {
        let mut value = valid_manifest();
        value["files"][0]["url"] = json!(url);

        let error = parse(&value).expect_err("forbidden URL must be rejected");
        assert!(
            matches!(error, PackError::ForbiddenUrl { .. }),
            "{url} produced an unexpected error: {error}"
        );
    }
}

#[test]
fn allows_only_known_redirect_hosts() {
    for host in [
        "github.com",
        "GitHub.com",
        "cdn.modrinth.com",
        "raw.githubusercontent.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
    ] {
        assert!(is_allowed_redirect_host(host), "{host} should be allowed");
    }

    for host in [
        "evil.example",
        "github.com.evil.example",
        "objects.githubusercontent.com.evil.example",
        "github.com.",
        "",
        "sub.github.com",
        "codeload.github.com",
    ] {
        assert!(!is_allowed_redirect_host(host), "{host} should be rejected");
    }
}
