use std::fs;
use std::path::Path;

use crate::error::{CoreError, IoResultExt};

/// Writes a small file atomically, skipping the write when the content is unchanged.
pub(crate) fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    if fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    let mut temp = path.as_os_str().to_os_string();
    temp.push(".tmp");
    let temp = std::path::PathBuf::from(temp);
    fs::write(&temp, bytes).at(&temp)?;
    if path.exists() {
        fs::remove_file(path).at(path)?;
    }
    fs::rename(&temp, path).at(path)?;
    Ok(())
}
