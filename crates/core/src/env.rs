use std::collections::BTreeMap;

const APPIMAGE_VARS: [&str; 4] = ["APPDIR", "APPIMAGE", "OWD", "ARGV0"];

/// Changes to apply to the environment before starting Java.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvCleanup {
    /// Variables to remove.
    pub remove: Vec<String>,
    /// Replacement for `LD_LIBRARY_PATH`, or `None` to leave it alone.
    pub ld_library_path: Option<String>,
}

/// Removes `AppImage` runtime variables and strips `AppImage` paths from `LD_LIBRARY_PATH`.
///
/// `AppImage` prepends its bundled libraries to `LD_LIBRARY_PATH`, which makes
/// Java load the bundle's libstdc++ or graphics libraries instead of the system ones.
pub fn sanitize_appimage_env(vars: &BTreeMap<String, String>) -> EnvCleanup {
    let mut remove: Vec<String> = APPIMAGE_VARS
        .iter()
        .filter(|name| vars.contains_key(**name))
        .map(|name| (*name).to_owned())
        .collect();
    let appdir = vars
        .get("APPDIR")
        .map(String::as_str)
        .filter(|dir| !dir.is_empty())
        .map(|dir| dir.trim_end_matches('/'));
    let Some(current) = vars.get("LD_LIBRARY_PATH") else {
        return EnvCleanup {
            remove,
            ld_library_path: None,
        };
    };
    let kept: Vec<&str> = current
        .split(':')
        .filter(|entry| !entry.is_empty() && !inside_appdir(entry, appdir))
        .collect();
    if kept.is_empty() {
        remove.push("LD_LIBRARY_PATH".to_owned());
        return EnvCleanup {
            remove,
            ld_library_path: None,
        };
    }
    EnvCleanup {
        remove,
        ld_library_path: Some(kept.join(":")),
    }
}

fn inside_appdir(entry: &str, appdir: Option<&str>) -> bool {
    appdir.is_some_and(|dir| {
        entry == dir
            || entry
                .strip_prefix(dir)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn strips_appimage_variables_and_library_paths() {
        let env = vars(&[
            ("APPDIR", "/tmp/.mount_LauncrAbc/"),
            ("APPIMAGE", "/home/player/Launcraft.AppImage"),
            ("OWD", "/home/player"),
            ("ARGV0", "/home/player/Launcraft.AppImage"),
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_LauncrAbc/usr/lib:/tmp/.mount_LauncrAbc/lib:/usr/lib:/tmp/.mount_LauncrAbc",
            ),
        ]);

        let cleanup = sanitize_appimage_env(&env);

        assert_eq!(cleanup.remove, ["APPDIR", "APPIMAGE", "OWD", "ARGV0"]);
        assert_eq!(cleanup.ld_library_path.as_deref(), Some("/usr/lib"));
    }

    #[test]
    fn removes_ld_library_path_when_only_appimage_entries_remain() {
        let env = vars(&[
            ("APPDIR", "/tmp/.mount_X"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_X/usr/lib:/tmp/.mount_X"),
        ]);

        let cleanup = sanitize_appimage_env(&env);

        assert!(cleanup.remove.contains(&"LD_LIBRARY_PATH".to_owned()));
        assert_eq!(cleanup.ld_library_path, None);
    }

    #[test]
    fn leaves_a_normal_environment_untouched() {
        let env = vars(&[("PATH", "/usr/bin"), ("LD_LIBRARY_PATH", "/opt/cuda/lib64")]);

        let cleanup = sanitize_appimage_env(&env);

        assert_eq!(cleanup.remove, Vec::<String>::new());
        assert_eq!(cleanup.ld_library_path, Some("/opt/cuda/lib64".to_owned()));
    }

    #[test]
    fn does_not_strip_paths_that_share_an_appdir_prefix() {
        let env = vars(&[
            ("APPDIR", "/tmp/.mount_X"),
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_Xtra/lib:/tmp/.mount_X/usr/lib",
            ),
        ]);

        let cleanup = sanitize_appimage_env(&env);

        assert_eq!(
            cleanup.ld_library_path.as_deref(),
            Some("/tmp/.mount_Xtra/lib")
        );
    }
}
