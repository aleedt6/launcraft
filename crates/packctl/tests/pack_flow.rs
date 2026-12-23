mod support;

use launcraft_packctl::{
    ImportOptions, LockedMod, ModEntry, PackConfig, PackLock, PackctlError, Update, add_mod,
    check_pack, import_instance, remove_mod, update_mods,
};
use support::fixture::{fake_modrinth, sample_config};

fn modrinth(project: &str, version: &str) -> ModEntry {
    ModEntry::Modrinth {
        project: project.to_owned(),
        version: version.to_owned(),
    }
}

fn new_pack(temp: &tempfile::TempDir) -> (PackConfig, std::path::PathBuf) {
    let dir = temp.path().join("pack");
    let config = sample_config();
    config.save(&dir).expect("save config");
    (config, dir)
}

#[tokio::test]
async fn add_resolves_required_dependencies_recursively() {
    let env = fake_modrinth().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut config, dir) = new_pack(&temp);

    let messages = add_mod(&env.client, &dir, &mut config, "moda")
        .await
        .expect("add moda");

    assert_eq!(messages[0], "added moda 2.0.0");
    assert_eq!(config.mods.len(), 4);
    assert!(config.mods.contains(&modrinth("moda", "2.0.0")));
    assert!(config.mods.contains(&modrinth("modb", "1.1.0")));
    assert!(config.mods.contains(&modrinth("modc", "1.2.0")));
    assert!(config.mods.contains(&modrinth("modd", "0.5.0")));
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.starts_with("added dependency"))
            .count(),
        3
    );

    let lock = PackLock::load(&dir).expect("lock");
    assert_eq!(lock.mods.len(), 4);
    let alpha_lock = lock
        .mods
        .iter()
        .find(|entry| entry.filename() == "moda-2.0.0.jar")
        .expect("moda locked");
    assert_eq!(alpha_lock.requires(), ["projB", "projD"]);
    let beta_lock = lock
        .mods
        .iter()
        .find(|entry| entry.filename() == "modb-1.1.0.jar")
        .expect("modb locked");
    assert_eq!(beta_lock.requires(), ["projC"]);
    assert_eq!(check_pack(&config, &lock), Vec::<String>::new());
    assert_eq!(PackConfig::load(&dir).expect("reload"), config);
}

#[tokio::test]
async fn update_previews_then_applies_with_new_dependencies() {
    let env = fake_modrinth().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut config, dir) = new_pack(&temp);
    add_mod(&env.client, &dir, &mut config, "moda@1.0.0")
        .await
        .expect("add pinned");

    let preview = update_mods(&env.client, &dir, &mut config, false)
        .await
        .expect("preview");
    assert_eq!(
        preview.changes,
        vec![Update {
            project: "moda".to_owned(),
            from: "1.0.0".to_owned(),
            to: "2.0.0".to_owned()
        }]
    );
    assert!(!preview.applied);
    assert_eq!(PackConfig::load(&dir).expect("reload").mods.len(), 3);

    let applied = update_mods(&env.client, &dir, &mut config, true)
        .await
        .expect("apply");
    assert!(applied.applied);
    assert!(config.mods.contains(&modrinth("moda", "2.0.0")));
    assert!(config.mods.contains(&modrinth("modd", "0.5.0")));
    assert_eq!(config.mods.len(), 4);
    let lock = PackLock::load(&dir).expect("lock");
    assert_eq!(lock.mods.len(), 4);
    assert_eq!(check_pack(&config, &lock), Vec::<String>::new());
}

#[tokio::test]
async fn remove_warns_about_dependents_and_check_reports_them() {
    let env = fake_modrinth().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut config, dir) = new_pack(&temp);
    add_mod(&env.client, &dir, &mut config, "moda@1.0.0")
        .await
        .expect("add pinned");

    let messages = remove_mod(&dir, &mut config, "modc").expect("remove");
    assert_eq!(messages[0], "removed modc");
    assert!(messages.iter().any(|message| message.contains("warning")));
    let lock = PackLock::load(&dir).expect("lock");
    let problems = check_pack(&config, &lock);
    assert!(
        problems.iter().any(|problem| problem.contains("projC")),
        "{problems:?}"
    );

    assert!(matches!(
        remove_mod(&dir, &mut config, "does-not-exist"),
        Err(PackctlError::ModNotFound(_))
    ));

    add_mod(&env.client, &dir, &mut config, "modc")
        .await
        .expect("re-add");
    let lock = PackLock::load(&dir).expect("lock");
    assert_eq!(check_pack(&config, &lock), Vec::<String>::new());
}

#[test]
fn check_reports_every_kind_of_problem() {
    let mut config = sample_config();
    config.pack.name = "  ".to_owned();
    config.mods = vec![modrinth("moda", "2.0.0")];
    let lock = PackLock {
        schema: 2,
        mods: vec![LockedMod::Modrinth {
            project_id: "projA".to_owned(),
            project: "moda".to_owned(),
            version_id: "verA1".to_owned(),
            version: "1.0.0".to_owned(),
            filename: "moda.jar".to_owned(),
            url: "https://cdn.modrinth.com/data/x/moda.jar".to_owned(),
            sha1: "xyz".to_owned(),
            sha512: "abc".to_owned(),
            size: 10,
            requires: vec!["projMissing".to_owned()],
        }],
    };

    let problems = check_pack(&config, &lock);
    let joined = problems.join("\n");
    for expected in [
        "pack.name is empty",
        "schema 2 is not supported",
        "is not resolved in pack.lock.json",
        "which is not in pack.toml",
        "requires Modrinth project projMissing",
        "invalid hash",
    ] {
        assert!(
            joined.contains(expected),
            "missing {expected:?} in:\n{joined}"
        );
    }
}

#[tokio::test]
async fn adds_a_local_jar_and_copies_it_into_the_pack() {
    let env = fake_modrinth().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut config, dir) = new_pack(&temp);
    let source = temp.path().join("mi-mod.jar");
    std::fs::write(&source, b"local-mod-bytes").expect("write jar");

    let messages = add_mod(
        &env.client,
        &dir,
        &mut config,
        source.to_str().expect("utf8"),
    )
    .await
    .expect("add local");

    assert_eq!(messages, ["added local mi-mod.jar"]);
    assert_eq!(
        config.mods,
        [ModEntry::Local {
            path: "local/mi-mod.jar".to_owned()
        }]
    );
    assert_eq!(
        std::fs::read(dir.join("local/mi-mod.jar")).expect("copied"),
        b"local-mod-bytes"
    );
    let lock = PackLock::load(&dir).expect("lock");
    let (sha1, sha512) = launcraft_packctl::hashes(b"local-mod-bytes");
    assert!(matches!(
        &lock.mods[0],
        LockedMod::Local { path, filename, sha1: locked_sha1, sha512: locked_sha512, size }
            if path == "local/mi-mod.jar" && filename == "mi-mod.jar" && locked_sha1 == &sha1 && locked_sha512 == &sha512 && *size == 15
    ));
    assert_eq!(check_pack(&config, &lock), Vec::<String>::new());
}

#[tokio::test]
async fn import_instance_matches_jars_by_hash_and_skips_unknown_files() {
    let env = fake_modrinth().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let instance = temp.path().join("Instance");
    let mods_dir = instance.join("mods");
    std::fs::create_dir_all(&mods_dir).expect("mods dir");
    for name in [
        "moda-2.0.0.jar",
        "modb-1.1.0.jar",
        "modc-1.2.0.jar",
        "modd-0.5.0.jar",
    ] {
        std::fs::write(mods_dir.join(name), &env.jars[name]).expect("copy jar");
    }
    std::fs::write(mods_dir.join("unmatched.jar"), b"unknown-jar").expect("unmatched");
    std::fs::write(mods_dir.join("readme.txt"), b"not a jar").expect("ignored file");
    let dest = temp.path().join("imported");

    let report = import_instance(
        &env.client,
        &instance,
        &dest,
        ImportOptions {
            name: "SERVER QUE VOY A ABANDONAR A LA SEMANA".to_owned(),
            minecraft: "1.21.1".to_owned(),
            fabric_loader: "0.20.1".to_owned(),
            min_launcher: "1.0.0".to_owned(),
            repo: "test/pack".to_owned(),
        },
    )
    .await
    .expect("import");

    assert_eq!(report.imported, 4);
    assert_eq!(report.skipped, ["unmatched.jar"]);
    assert_eq!(report.duplicates, Vec::<String>::new());
    let config = PackConfig::load(&dest).expect("config");
    assert_eq!(
        config.mods,
        vec![
            modrinth("moda", "2.0.0"),
            modrinth("modb", "1.1.0"),
            modrinth("modc", "1.2.0"),
            modrinth("modd", "0.5.0"),
        ]
    );
    let lock = PackLock::load(&dest).expect("lock");
    assert_eq!(check_pack(&config, &lock), Vec::<String>::new());
}
