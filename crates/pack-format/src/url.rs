use url::Url;

/// Hosts allowed as direct download URLs inside a manifest.
pub const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &["cdn.modrinth.com", "github.com"];

/// Hosts allowed as redirect targets when downloading a manifest file.
pub const ALLOWED_REDIRECT_HOSTS: &[&str] = &[
    "cdn.modrinth.com",
    "github.com",
    "objects.githubusercontent.com",
    "raw.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Checks that a manifest URL is HTTPS, carries no credentials or custom port,
/// and points to a host in the download allowlist.
pub(crate) fn check_download_url(url: &Url) -> Result<(), &'static str> {
    if url.scheme() != "https" {
        return Err("scheme must be https");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials are not allowed in URLs");
    }
    if url.port().is_some() {
        return Err("custom ports are not allowed");
    }
    let host = url.host_str().ok_or("missing host")?;
    if ALLOWED_DOWNLOAD_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        Ok(())
    } else {
        Err("host is not in the download allowlist")
    }
}

/// Returns whether a redirect target host is allowed for manifest downloads.
pub fn is_allowed_redirect_host(host: &str) -> bool {
    ALLOWED_REDIRECT_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}
