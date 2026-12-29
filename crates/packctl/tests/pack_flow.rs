mod support;

use std::io::Write as _;

use launcraft_packctl::{
    ImportOptions, LockedMod, ModEntry, MrpackReport, PackConfig, PackLock, PackctlError, Update,
    add_mod, build_manifest, check_pack, import_instance, import_mrpack, remove_mod, update_mods,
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

#[tokio::test]
async fn import_mrpack_pins_modrinth_mods_local_overrides_and_extra_files() {
    let env = fake_modrinth().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut config, dir) = new_pack(&temp);
    let mrpack_path = temp.path().join("EEEEEEEEEE 1.0.0.mrpack");
    let index = mrpack_index(&env);
    write_mrpack(&mrpack_path, &index);

    let report = import_mrpack(&env.client, &mrpack_path, &dir, &mut config)
        .await
        .expect("import mrpack");

    assert_eq!(
        report,
        MrpackReport {
            modrinth: 3,
            local: 1,
            files: 1,
            ignored_overrides: 1,
        }
    );
    for expected in [
        modrinth("modb", "1.1.0"),
        modrinth("modc", "1.2.0"),
        modrinth("modd", "0.5.0"),
        ModEntry::Local {
            path: "local/mi-mod-local.jar".to_owned(),
        },
    ] {
        assert!(config.mods.contains(&expected), "missing {expected:?}");
    }
    let (pack_sha1, pack_sha512) = launcraft_packctl::hashes(b"resource-pack-bytes");
    assert!(config.mods.contains(&ModEntry::Url {
        path: "resourcepacks/Prueba.zip".to_owned(),
        url: "https://cdn.modrinth.com/data/xyz/versions/1/Prueba.zip".to_owned(),
        sha1: pack_sha1,
        sha512: pack_sha512,
        size: 19,
    }));
    assert_eq!(
        std::fs::read(dir.join("local/mi-mod-local.jar")).expect("local jar"),
        b"local-mod-bytes"
    );
    let lock = PackLock::load(&dir).expect("lock");
    assert_eq!(lock.mods.len(), 5);
    let manifest = build_manifest(
        &config,
        &lock,
        &semver::Version::new(1, 1, 0),
        "test/pack",
        "v1.1.0",
    )
    .expect("manifest");
    let extra = manifest
        .files
        .iter()
        .find(|file| file.path == "resourcepacks/Prueba.zip")
        .expect("extra file in manifest");
    assert_eq!(
        extra.url,
        "https://cdn.modrinth.com/data/xyz/versions/1/Prueba.zip"
    );
    let local = manifest
        .files
        .iter()
        .find(|file| file.path == "mods/mi-mod-local.jar")
        .expect("local jar in manifest");
    assert!(
        local
            .url
            .ends_with("/releases/download/v1.1.0/mi-mod-local.jar")
    );
    assert_eq!(check_pack(&config, &lock), Vec::<String>::new());
    assert_eq!(PackConfig::load(&dir).expect("reload"), config);
}

fn mrpack_index(env: &support::fixture::FakeModrinth) -> serde_json::Value {
    let files: Vec<serde_json::Value> = [
        ("modb-1.1.0.jar", "projB", "verB1"),
        ("modc-1.2.0.jar", "projC", "verC1"),
        ("modd-0.5.0.jar", "projD", "verD1"),
    ]
    .into_iter()
    .map(|(name, project, version)| {
        let bytes = &env.jars[name];
        let (sha1, sha512) = launcraft_packctl::hashes(bytes);
        serde_json::json!({
            "path": format!("mods/{name}"),
            "hashes": {"sha1": sha1, "sha512": sha512},
            "fileSize": bytes.len(),
            "downloads": [format!("https://cdn.modrinth.com/data/{project}/versions/{version}/{name}")]
        })
    })
    .chain(std::iter::once({
        let (sha1, sha512) = launcraft_packctl::hashes(b"resource-pack-bytes");
        serde_json::json!({
            "path": "resourcepacks/Prueba.zip",
            "hashes": {"sha1": sha1, "sha512": sha512},
            "fileSize": 19,
            "downloads": ["https://cdn.modrinth.com/data/xyz/versions/1/Prueba.zip"]
        })
    }))
    .collect();
    serde_json::json!({
        "formatVersion": 1,
        "game": "minecraft",
        "versionId": "1.0.0",
        "name": "EEEEEEEEEE",
        "dependencies": {"minecraft": "1.21.1", "fabric-loader": "0.20.1"},
        "files": files
    })
}

fn write_mrpack(path: &std::path::Path, index: &serde_json::Value) {
    let file = std::fs::File::create(path).expect("create mrpack");
    let mut writer = zip::ZipWriter::new(file);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer
        .start_file("modrinth.index.json", options)
        .expect("index entry");
    writer
        .write_all(serde_json::to_string(index).expect("json").as_bytes())
        .expect("write index");
    for (name, bytes) in [
        ("overrides/mods/mi-mod-local.jar", &b"local-mod-bytes"[..]),
        ("overrides/config/moda.json", &b"{\"key\": true}"[..]),
    ] {
        writer.start_file(name, options).expect("override entry");
        writer.write_all(bytes).expect("write override");
    }
    writer.finish().expect("finish mrpack");
}
