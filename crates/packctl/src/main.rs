use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use launcraft_packctl::{
    GitHubClient, ImportOptions, ModrinthClient, PackConfig, PackLock, PackctlError, add_mod,
    check_pack, generate_key, import_instance, import_mrpack, publish, remove_mod, update_mods,
};

#[derive(Parser)]
#[command(
    name = "packctl",
    version,
    about = "Manages, signs and publishes the Launcraft modpack"
)]
struct Cli {
    /// Pack project directory containing pack.toml and pack.lock.json
    #[arg(long, global = true, default_value = ".")]
    dir: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Imports the mods of a Modrinth App instance into a new pack project
    ImportInstance {
        /// Instance directory (the one that contains mods/)
        instance: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "1.21.1")]
        minecraft: String,
        #[arg(long, default_value = "0.20.1")]
        fabric_loader: String,
        #[arg(long, default_value = "1.0.0")]
        min_launcher: String,
        #[arg(long, default_value = "aleedt6/launcraft-pack")]
        repo: String,
    },
    /// Replaces the pack with a Modrinth .mrpack export (Modrinth mods, local jars and extra files)
    ImportMrpack {
        /// Modrinth .mrpack file
        mrpack: PathBuf,
        /// Publishes a release with this version right after importing
        #[arg(long)]
        publish: Option<String>,
        #[arg(long)]
        key: Option<PathBuf>,
        #[arg(long)]
        repo: Option<String>,
    },
    /// Adds a Modrinth mod (slug or slug@version) with its required dependencies, or a local .jar
    Add { spec: String },
    /// Removes a mod by its Modrinth project or local file name
    Remove { project: String },
    /// Shows available updates; --apply writes them to pack.toml and pack.lock.json
    Update {
        #[arg(long)]
        apply: bool,
    },
    /// Validates pack.toml, pack.lock.json, hashes, versions and dependencies
    Check,
    /// Signs pack.json and publishes it as a GitHub release
    Publish {
        version: String,
        #[arg(long)]
        key: Option<PathBuf>,
        #[arg(long)]
        repo: Option<String>,
    },
    /// Generates a new Minisign signing key pair for modpack releases
    Keygen {
        /// Where to write the private key (defaults to the standard key path)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Overwrites an existing key file
        #[arg(long)]
        force: bool,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode, PackctlError> {
    match cli.command {
        Command::ImportInstance {
            instance,
            name,
            minecraft,
            fabric_loader,
            min_launcher,
            repo,
        } => {
            import_cmd(
                &cli.dir,
                instance,
                name,
                minecraft,
                fabric_loader,
                min_launcher,
                repo,
            )
            .await
        }
        Command::ImportMrpack {
            mrpack,
            publish,
            key,
            repo,
        } => import_mrpack_cmd(&cli.dir, &mrpack, publish.as_deref(), key, repo).await,
        Command::Add { spec } => add_cmd(&cli.dir, &spec).await,
        Command::Remove { project } => remove_cmd(&cli.dir, &project),
        Command::Update { apply } => update_cmd(&cli.dir, apply).await,
        Command::Check => check_cmd(&cli.dir),
        Command::Publish { version, key, repo } => publish_cmd(&cli.dir, &version, key, repo).await,
        Command::Keygen { out, force } => keygen_cmd(out, force),
    }
}

fn keygen_cmd(out: Option<PathBuf>, force: bool) -> Result<ExitCode, PackctlError> {
    let path = out.or_else(default_key_path).ok_or_else(|| {
        PackctlError::Key("pass --out <path> or set LAUNCRAFT_PACK_KEY".to_owned())
    })?;
    let generated = generate_key(&path, force)?;
    println!(
        "secret key written to {}",
        generated.secret_key_path.display()
    );
    println!(
        "public key (PACK_PUBLIC_KEY_BASE64): {}",
        generated.public_key_base64
    );
    Ok(ExitCode::SUCCESS)
}

async fn import_cmd(
    dir: &Path,
    instance: PathBuf,
    name: Option<String>,
    minecraft: String,
    fabric_loader: String,
    min_launcher: String,
    repo: String,
) -> Result<ExitCode, PackctlError> {
    let name = name
        .or_else(|| {
            instance
                .file_name()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
        })
        .ok_or_else(|| {
            PackctlError::InvalidConfig("cannot infer the pack name; pass --name".to_owned())
        })?;
    let options = ImportOptions {
        name,
        minecraft,
        fabric_loader,
        min_launcher,
        repo,
    };
    let report = import_instance(&ModrinthClient::production()?, &instance, dir, options).await?;
    println!("imported {} mods", report.imported);
    for skipped in &report.skipped {
        println!("skipped (not matched on Modrinth): {skipped}");
    }
    for duplicate in &report.duplicates {
        println!("skipped (duplicate project): {duplicate}");
    }
    Ok(ExitCode::SUCCESS)
}

async fn import_mrpack_cmd(
    dir: &Path,
    mrpack: &Path,
    publish_version: Option<&str>,
    key: Option<PathBuf>,
    repo: Option<String>,
) -> Result<ExitCode, PackctlError> {
    let mut config = PackConfig::load(dir)?;
    let report = import_mrpack(&ModrinthClient::production()?, mrpack, dir, &mut config).await?;
    println!(
        "imported {} Modrinth mods, {} local files, {} pinned files",
        report.modrinth, report.local, report.files
    );
    if report.ignored_overrides > 0 {
        println!(
            "ignored {} override files outside mods/ (configs and other player files)",
            report.ignored_overrides
        );
    }
    if let Some(version) = publish_version {
        return publish_cmd(dir, version, key, repo).await;
    }
    println!("run packctl check and packctl publish <version> when ready");
    Ok(ExitCode::SUCCESS)
}

async fn add_cmd(dir: &Path, spec: &str) -> Result<ExitCode, PackctlError> {
    let mut config = PackConfig::load(dir)?;
    let messages = add_mod(&ModrinthClient::production()?, dir, &mut config, spec).await?;
    for message in messages {
        println!("{message}");
    }
    Ok(ExitCode::SUCCESS)
}

fn remove_cmd(dir: &Path, project: &str) -> Result<ExitCode, PackctlError> {
    let mut config = PackConfig::load(dir)?;
    for message in remove_mod(dir, &mut config, project)? {
        println!("{message}");
    }
    Ok(ExitCode::SUCCESS)
}

async fn update_cmd(dir: &Path, apply: bool) -> Result<ExitCode, PackctlError> {
    let mut config = PackConfig::load(dir)?;
    let report = update_mods(&ModrinthClient::production()?, dir, &mut config, apply).await?;
    if report.changes.is_empty() {
        println!("all mods are up to date");
    }
    for change in &report.changes {
        println!("{} {} -> {}", change.project, change.from, change.to);
    }
    if report.applied {
        println!("applied; publish with packctl publish <version>");
    } else if !report.changes.is_empty() {
        println!("run again with --apply to write the changes");
    }
    Ok(ExitCode::SUCCESS)
}

fn check_cmd(dir: &Path) -> Result<ExitCode, PackctlError> {
    let config = PackConfig::load(dir)?;
    let lock = PackLock::load(dir)?;
    let problems = check_pack(&config, &lock);
    if problems.is_empty() {
        println!(
            "OK: {} mods, sequence {}",
            config.mods.len(),
            config.pack.sequence
        );
        return Ok(ExitCode::SUCCESS);
    }
    for problem in problems {
        eprintln!("- {problem}");
    }
    Ok(ExitCode::FAILURE)
}

async fn publish_cmd(
    dir: &Path,
    version: &str,
    key: Option<PathBuf>,
    repo: Option<String>,
) -> Result<ExitCode, PackctlError> {
    let token = std::env::var("GITHUB_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or(PackctlError::MissingGitHubToken)?;
    let mut config = PackConfig::load(dir)?;
    let lock = PackLock::load(dir)?;
    let repo = repo.unwrap_or_else(|| config.pack.repo.clone());
    let github = GitHubClient::new(&repo, token)?;
    let key_path = key.or_else(default_key_path).ok_or_else(|| {
        PackctlError::Key("pass --key <path> or set LAUNCRAFT_PACK_KEY".to_owned())
    })?;
    let outcome = publish(&mut config, &lock, dir, version, &repo, &key_path, &github).await?;
    println!(
        "published {} (sequence {}, {} assets)",
        outcome.html_url,
        outcome.sequence,
        outcome.assets.len()
    );
    Ok(ExitCode::SUCCESS)
}

fn default_key_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LAUNCRAFT_PACK_KEY") {
        return Some(PathBuf::from(path));
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|dir| {
            PathBuf::from(dir)
                .join("Launcraft")
                .join("keys")
                .join("pack-signing.key")
        })
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("launcraft")
                .join("keys")
                .join("pack-signing.key")
        })
    }
}
