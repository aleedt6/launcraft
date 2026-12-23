use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::{Child, Command};

#[cfg(target_os = "linux")]
use crate::env::sanitize_appimage_env;
use crate::error::{CoreError, IoResultExt};
use crate::fetch::parse_json;
use crate::install::InstalledGame;
use crate::mojang::{Argument, ArgumentValue, FabricProfile, VersionJson};
use crate::paths::Paths;
use crate::platform::{Os, Platform, rules_allow};
use crate::session::Session;
use crate::settings::{Settings, max_memory_mb};

/// Options that influence how the game process is prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOptions {
    pub platform: Platform,
    /// Total system RAM in MiB; detected from the OS when None.
    pub total_ram_mb: Option<u64>,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            platform: Platform::current(),
            total_ram_mb: None,
        }
    }
}

/// Fully resolved Java command line, before spawning anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub java: PathBuf,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    pub game_log: PathBuf,
    pub launcher_log: PathBuf,
    pub max_memory_mb: u32,
}

/// A game process started by the launcher.
pub struct RunningGame {
    child: Child,
    lock: InstanceLock,
    game_log: PathBuf,
    launcher_log: PathBuf,
}

impl RunningGame {
    pub fn game_log(&self) -> &Path {
        &self.game_log
    }

    pub fn launcher_log(&self) -> &Path {
        &self.launcher_log
    }

    /// Stops the game process.
    pub async fn kill(&mut self) -> Result<(), CoreError> {
        self.child.kill().await.map_err(|source| CoreError::Io {
            path: self.launcher_log.clone(),
            source,
        })
    }

    /// Waits for the game to exit; a non-zero exit is reported as `GameCrashed` with both logs.
    pub async fn wait(mut self) -> Result<(), CoreError> {
        let status = self.child.wait().await.map_err(|source| CoreError::Io {
            path: self.launcher_log.clone(),
            source,
        })?;
        self.lock.release()?;
        if status.success() {
            Ok(())
        } else {
            Err(CoreError::GameCrashed {
                code: status.code(),
                game_log: self.game_log.clone(),
                launcher_log: self.launcher_log.clone(),
            })
        }
    }
}

struct PlaceholderContext<'a> {
    session: &'a Session,
    game: &'a InstalledGame,
    version: &'a VersionJson,
    instance_dir: &'a Path,
    assets_root: &'a Path,
    natives_dir: &'a Path,
    libraries_dir: &'a Path,
    classpath: &'a str,
    classpath_separator: &'static str,
    logging_path: Option<&'a Path>,
}

impl PlaceholderContext<'_> {
    fn resolve(&self, name: &str) -> Result<Option<String>, CoreError> {
        let value = match name {
            "auth_player_name" => self.session.username.clone(),
            "version_name" => self.game.fabric_id.clone(),
            "game_directory" => path_string(self.instance_dir)?,
            "assets_root" => path_string(self.assets_root)?,
            "assets_index_name" => self.version.asset_index.id.clone(),
            "auth_uuid" => self.session.uuid.simple().to_string(),
            "auth_access_token" => self.session.access_token.clone(),
            "clientid" => self.session.client_id.clone(),
            "auth_xuid" => self.session.xuid.clone(),
            "user_type" => self.session.user_type.as_str().to_owned(),
            "version_type" => self.version.version_type.clone(),
            "natives_directory" => path_string(self.natives_dir)?,
            "library_directory" => path_string(self.libraries_dir)?,
            "launcher_name" => "Launcraft".to_owned(),
            "launcher_version" => env!("CARGO_PKG_VERSION").to_owned(),
            "classpath" => self.classpath.to_owned(),
            "classpath_separator" => self.classpath_separator.to_owned(),
            "path" => match self.logging_path {
                Some(path) => path_string(path)?,
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        Ok(Some(value))
    }
}

fn path_string(path: &Path) -> Result<String, CoreError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| CoreError::NonUtf8Path(path.to_path_buf()))
}

/// Builds the Java program, arguments and logs for launching the installed game.
pub fn prepare_launch(
    paths: &Paths,
    game: &InstalledGame,
    session: &Session,
    options: &LaunchOptions,
) -> Result<LaunchSpec, CoreError> {
    let runtime = paths.runtime_dir();
    let version: VersionJson = read_json(&runtime.join(&game.version_json), "version JSON")?;
    let fabric: FabricProfile = read_json(&runtime.join(&game.fabric_profile), "Fabric profile")?;
    let settings = Settings::load(&paths.settings_file())?;
    let total_ram_mb = options.total_ram_mb.unwrap_or_else(detect_total_ram_mb);
    let heap_mb = max_memory_mb(&settings, total_ram_mb)?;
    let separator = if options.platform.os == Os::Windows {
        ";"
    } else {
        ":"
    };
    let libraries_dir = paths.libraries_dir();
    let instance_dir = paths.instance_dir();
    let natives_dir = paths.natives_dir();
    let assets_root = runtime.join(&game.assets_dir);
    let logging_path = game
        .logging_config
        .as_ref()
        .map(|relative| runtime.join(relative));
    let classpath = build_classpath(&libraries_dir, &runtime, game, separator)?;
    let context = PlaceholderContext {
        session,
        game,
        version: &version,
        instance_dir: &instance_dir,
        assets_root: &assets_root,
        natives_dir: &natives_dir,
        libraries_dir: &libraries_dir,
        classpath: &classpath,
        classpath_separator: separator,
        logging_path: logging_path.as_deref(),
    };
    let features = BTreeMap::new();
    let mut args = vec![format!("-Xmx{heap_mb}M")];
    args.extend(expand_args(
        &version.arguments.jvm,
        options.platform,
        &features,
        &context,
    )?);
    args.extend(expand_args(
        &fabric.arguments.jvm,
        options.platform,
        &features,
        &context,
    )?);
    let client_logging = version
        .logging
        .as_ref()
        .and_then(|logging| logging.client.as_ref());
    if let (Some(client), Some(_)) = (client_logging, logging_path.as_ref()) {
        args.push(substitute(&client.argument, &|name| context.resolve(name))?);
    }
    args.push(fabric.main_class.clone());
    args.extend(expand_args(
        &version.arguments.game,
        options.platform,
        &features,
        &context,
    )?);
    args.extend(expand_args(
        &fabric.arguments.game,
        options.platform,
        &features,
        &context,
    )?);
    Ok(LaunchSpec {
        java: runtime.join(&game.java_executable),
        args,
        working_dir: instance_dir,
        game_log: paths.game_log(),
        launcher_log: paths.launcher_log(),
        max_memory_mb: heap_mb,
    })
}

/// Starts the game and returns a handle to wait for it.
pub async fn launch(
    paths: &Paths,
    game: &InstalledGame,
    session: &Session,
    options: &LaunchOptions,
) -> Result<RunningGame, CoreError> {
    let spec = prepare_launch(paths, game, session, options)?;
    for directory in [
        spec.working_dir.as_path(),
        paths.natives_dir().as_path(),
        paths.runtime_logs_dir().as_path(),
        spec.game_log.parent().unwrap_or(&spec.working_dir),
    ] {
        fs::create_dir_all(directory).at(directory)?;
    }
    let lock = InstanceLock::acquire(&paths.instance_lock())?;
    let log = fs::File::create(&spec.launcher_log).at(&spec.launcher_log)?;
    let log_err = log.try_clone().at(&spec.launcher_log)?;
    let mut command = Command::new(&spec.java);
    command
        .args(&spec.args)
        .current_dir(&spec.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    #[cfg(target_os = "linux")]
    apply_appimage_cleanup(&mut command);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(source) => {
            drop(lock.release());
            return Err(CoreError::Io {
                path: spec.java,
                source,
            });
        }
    };
    if let Some(pid) = child.id()
        && let Err(error) = lock.write_pid(pid)
    {
        drop(lock.release());
        return Err(error);
    }
    Ok(RunningGame {
        child,
        lock,
        game_log: spec.game_log,
        launcher_log: spec.launcher_log,
    })
}

fn build_classpath(
    libraries_dir: &Path,
    runtime: &Path,
    game: &InstalledGame,
    separator: &str,
) -> Result<String, CoreError> {
    let mut entries: Vec<String> = Vec::with_capacity(game.libraries.len() + 1);
    for library in &game.libraries {
        entries.push(path_string(&libraries_dir.join(&library.path))?);
    }
    entries.push(path_string(&runtime.join(&game.client_jar))?);
    Ok(entries.join(separator))
}

fn expand_args(
    args: &[Argument],
    platform: Platform,
    features: &BTreeMap<String, bool>,
    context: &PlaceholderContext<'_>,
) -> Result<Vec<String>, CoreError> {
    let mut expanded = Vec::new();
    for argument in args {
        match argument {
            Argument::Plain(template) => {
                expanded.push(substitute(template, &|name| context.resolve(name))?);
            }
            Argument::Conditional { rules, value } => {
                if !rules_allow(rules, platform, features) {
                    continue;
                }
                match value {
                    ArgumentValue::One(template) => {
                        expanded.push(substitute(template, &|name| context.resolve(name))?);
                    }
                    ArgumentValue::Many(templates) => {
                        for template in templates {
                            expanded.push(substitute(template, &|name| context.resolve(name))?);
                        }
                    }
                }
            }
        }
    }
    Ok(expanded)
}

fn substitute(
    template: &str,
    resolve: &dyn Fn(&str) -> Result<Option<String>, CoreError>,
) -> Result<String, CoreError> {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            return Err(CoreError::UnknownPlaceholder {
                name: rest[start..].to_owned(),
            });
        };
        let name = &after[..end];
        let value = resolve(name)?.ok_or_else(|| CoreError::UnknownPlaceholder {
            name: name.to_owned(),
        })?;
        output.push_str(&value);
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    Ok(output)
}

fn read_json<T: serde::de::DeserializeOwned>(
    path: &Path,
    what: &'static str,
) -> Result<T, CoreError> {
    let bytes = fs::read(path).at(path)?;
    parse_json(&bytes, what)
}

fn detect_total_ram_mb() -> u64 {
    let Ok(mut system) = sysinfo::System::new() else {
        return 0;
    };
    system.refresh_memory();
    system.total_memory() / (1024 * 1024)
}

#[cfg(target_os = "linux")]
fn apply_appimage_cleanup(command: &mut Command) {
    let vars: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let cleanup = sanitize_appimage_env(&vars);
    for name in cleanup.remove {
        command.env_remove(name);
    }
    if let Some(value) = cleanup.ld_library_path {
        command.env("LD_LIBRARY_PATH", value);
    }
}

fn is_process_alive(pid: u32) -> bool {
    let Ok(mut system) = sysinfo::System::new() else {
        return false;
    };
    let pid = sysinfo::Pid::from_u32(pid);
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    system.process(pid).is_some()
}

struct InstanceLock {
    path: PathBuf,
}

impl InstanceLock {
    fn acquire(path: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        for attempt in 0..2 {
            match Self::create(path) {
                Ok(lock) => return Ok(lock),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let existing = fs::read_to_string(path)
                        .ok()
                        .and_then(|text| text.trim().parse::<u32>().ok());
                    if let Some(pid) = existing
                        && is_process_alive(pid)
                    {
                        return Err(CoreError::AlreadyRunning { pid: Some(pid) });
                    }
                    if attempt == 1 {
                        return Err(CoreError::AlreadyRunning { pid: existing });
                    }
                    fs::remove_file(path).at(path)?;
                }
                Err(source) => {
                    return Err(CoreError::Io {
                        path: path.to_path_buf(),
                        source,
                    });
                }
            }
        }
        Err(CoreError::AlreadyRunning { pid: None })
    }

    fn create(path: &Path) -> std::io::Result<Self> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let pid = sysinfo::get_current_pid().map_or(0, sysinfo::Pid::as_u32);
        file.write_all(pid.to_string().as_bytes())?;
        Ok(Self {
            path: path.to_path_buf(),
        })
    }

    fn write_pid(&self, pid: u32) -> Result<(), CoreError> {
        fs::write(&self.path, pid.to_string()).at(&self.path)
    }

    fn release(self) -> Result<(), CoreError> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(CoreError::Io {
                path: self.path,
                source,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_blocks_a_second_launch_and_releases() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("runtime").join("instance.lock");
        let lock = InstanceLock::acquire(&path).expect("first lock");
        assert!(matches!(
            InstanceLock::acquire(&path),
            Err(CoreError::AlreadyRunning { .. })
        ));
        lock.release().expect("release");
        let again = InstanceLock::acquire(&path).expect("reacquire");
        again.release().expect("release again");
    }

    #[test]
    fn lock_replaces_a_stale_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("instance.lock");
        std::fs::write(&path, u32::MAX.to_string()).expect("write stale pid");
        let lock = InstanceLock::acquire(&path).expect("stale lock removed");
        lock.release().expect("release");
    }

    #[test]
    fn lock_respects_a_live_process() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("instance.lock");
        let own = std::process::id();
        std::fs::write(&path, own.to_string()).expect("write live pid");
        assert!(matches!(
            InstanceLock::acquire(&path),
            Err(CoreError::AlreadyRunning { pid: Some(pid) }) if pid == own
        ));
    }
}
