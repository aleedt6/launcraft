use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::error::CoreError;

/// Smallest heap a player may configure explicitly, in MiB.
pub const MIN_MEMORY_MB: u32 = 512;

const TWO_GB_TIER_MAX_MIB: u64 = 6 * 1024;
const FOUR_GB_TIER_MIN_MIB: u64 = 15 * 1024;

/// Contents of settings.toml, the player-editable configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub memory: MemorySettings,
}

/// Heap size configuration. `max_mb = None` picks it from the installed RAM.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct MemorySettings {
    pub max_mb: Option<u32>,
}

impl Settings {
    /// Loads settings.toml; a missing file means automatic settings.
    pub fn load(path: &Path) -> Result<Self, CoreError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(CoreError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        toml::from_str(&text).map_err(|error| CoreError::Settings {
            path: path.to_path_buf(),
            message: error.to_string(),
        })
    }
}

/// Chooses the heap size from the total RAM when the player did not set one.
///
/// Up to 6 GiB of RAM: 2 GB. Up to 16 GB machines (about 15 GiB reported by
/// the OS): 3 GB. From 16 GB: 4 GB.
pub fn automatic_memory_mb(total_ram_mb: u64) -> u32 {
    if total_ram_mb <= TWO_GB_TIER_MAX_MIB {
        2048
    } else if total_ram_mb < FOUR_GB_TIER_MIN_MIB {
        3072
    } else {
        4096
    }
}

/// Returns the configured heap size, validating it, or the automatic one.
pub fn max_memory_mb(settings: &Settings, total_ram_mb: u64) -> Result<u32, CoreError> {
    let Some(requested) = settings.memory.max_mb else {
        return Ok(automatic_memory_mb(total_ram_mb));
    };
    let within_ram = total_ram_mb == 0 || u64::from(requested) <= total_ram_mb;
    if requested < MIN_MEMORY_MB || !within_ram {
        return Err(CoreError::InvalidMemory {
            requested_mb: requested,
            total_ram_mb,
        });
    }
    Ok(requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with(max_mb: u32) -> Settings {
        Settings {
            memory: MemorySettings {
                max_mb: Some(max_mb),
            },
        }
    }

    #[test]
    fn picks_memory_from_installed_ram() {
        assert_eq!(automatic_memory_mb(4096), 2048);
        assert_eq!(automatic_memory_mb(5800), 2048);
        assert_eq!(automatic_memory_mb(6 * 1024), 2048);
        assert_eq!(automatic_memory_mb(7 * 1024), 3072);
        assert_eq!(automatic_memory_mb(7700), 3072);
        assert_eq!(automatic_memory_mb(8 * 1024), 3072);
        assert_eq!(automatic_memory_mb(11_800), 3072);
        assert_eq!(automatic_memory_mb(15_500), 4096);
        assert_eq!(automatic_memory_mb(16 * 1024), 4096);
        assert_eq!(automatic_memory_mb(32 * 1024), 4096);
    }

    #[test]
    fn explicit_memory_overrides_the_automatic_choice() {
        let chosen = max_memory_mb(&settings_with(6144), 16_000).expect("valid setting");
        assert_eq!(chosen, 6144);
    }

    #[test]
    fn rejects_memory_that_is_too_small_or_larger_than_ram() {
        assert!(matches!(
            max_memory_mb(&settings_with(256), 16_000),
            Err(CoreError::InvalidMemory {
                requested_mb: 256,
                ..
            })
        ));
        assert!(matches!(
            max_memory_mb(&settings_with(9000), 8000),
            Err(CoreError::InvalidMemory {
                requested_mb: 9000,
                total_ram_mb: 8000
            })
        ));
        assert_eq!(
            max_memory_mb(&settings_with(4096), 0).expect("unknown ram"),
            4096
        );
    }

    #[test]
    fn loads_settings_and_treats_a_missing_file_as_automatic() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.toml");
        assert_eq!(Settings::load(&path).expect("missing"), Settings::default());

        std::fs::write(&path, "[memory]\nmax_mb = 5120\n").expect("write");
        let loaded = Settings::load(&path).expect("valid");
        assert_eq!(loaded.memory.max_mb, Some(5120));

        std::fs::write(&path, "[memory\nmax_mb = nope").expect("write");
        assert!(matches!(
            Settings::load(&path),
            Err(CoreError::Settings { .. })
        ));
    }
}
