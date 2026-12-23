const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const WINDOWS_FORBIDDEN_CHARS: &[char] = &['<', '>', '"', '|', '?', '*'];

/// Checks that a manifest path stays inside the instance on Windows and Linux.
///
/// Paths must be relative, use forward slashes and avoid components that Windows
/// interprets specially (drive prefixes, reserved device names, trailing dots).
pub fn validate_relative_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("path is empty");
    }
    if path.starts_with('/') {
        return Err("absolute paths are not allowed");
    }
    if path.contains('\\') {
        return Err("backslashes are not allowed");
    }
    if path.chars().any(char::is_control) {
        return Err("control characters are not allowed");
    }
    path.split('/').try_for_each(validate_component)
}

fn validate_component(component: &str) -> Result<(), &'static str> {
    if component.is_empty() {
        return Err("empty path component");
    }
    if component == "." || component == ".." {
        return Err("dot components are not allowed");
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return Err("components cannot end with a dot or a space");
    }
    if component.contains(':') {
        return Err("colons and drive prefixes are not allowed");
    }
    if component
        .chars()
        .any(|c| WINDOWS_FORBIDDEN_CHARS.contains(&c))
    {
        return Err("characters not allowed on Windows");
    }
    let base = component.split('.').next().unwrap_or_default();
    if WINDOWS_RESERVED_NAMES
        .iter()
        .any(|name| base.eq_ignore_ascii_case(name))
    {
        return Err("Windows reserved names are not allowed");
    }
    Ok(())
}
