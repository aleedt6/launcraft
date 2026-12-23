use std::fs;
use std::path::Path;

use launcraft_core::{
    Arch, GameTarget, InstalledGame, LaunchOptions, LibraryEntry, Os, Paths, Platform,
};
use serde_json::json;
use tempfile::TempDir;

pub fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create directory");
    }
    fs::write(path, bytes).expect("write file");
}

pub fn launch_env(temp: &TempDir, dir_name: &str) -> (Paths, InstalledGame) {
    let paths = Paths::new(temp.path().join(dir_name));
    let game = write_launch_runtime(&paths);
    (paths, game)
}

pub fn launch_options(os: Os, total_ram_mb: u64) -> LaunchOptions {
    LaunchOptions {
        platform: Platform {
            os,
            arch: Arch::X86_64,
        },
        total_ram_mb: Some(total_ram_mb),
    }
}

/// Writes the version JSON, Fabric profile and log config the launch phase reads.
pub fn write_launch_runtime(paths: &Paths) -> InstalledGame {
    let runtime = paths.runtime_dir();
    let version_json = json!({
        "id": "1.21.1",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "arguments": {
            "game": [
                "--username", "${auth_player_name}", "--version", "${version_name}", "--gameDir", "${game_directory}",
                "--assetsDir", "${assets_root}", "--assetIndex", "${assets_index_name}", "--uuid", "${auth_uuid}",
                "--accessToken", "${auth_access_token}", "--clientId", "${clientid}", "--xuid", "${auth_xuid}",
                "--userType", "${user_type}", "--versionType", "${version_type}",
                {"rules": [{"action": "allow", "features": {"is_demo_user": true}}], "value": "--demo"},
                {"rules": [{"action": "allow", "features": {"has_custom_resolution": true}}], "value": ["--width", "${resolution_width}", "--height", "${resolution_height}"]}
            ],
            "jvm": [
                {"rules": [{"action": "allow", "os": {"name": "osx"}}], "value": ["-XstartOnFirstThread"]},
                {"rules": [{"action": "allow", "os": {"name": "windows"}}], "value": "-XX:HeapDumpPath=crash.heapdump"},
                {"rules": [{"action": "allow", "os": {"arch": "x86"}}], "value": ["-Xss1M", "-XX:+UnlockDiagnosticVMOptions"]},
                "-Djava.library.path=${natives_directory}", "-Djna.tmpdir=${natives_directory}",
                "-Dorg.lwjgl.system.SharedLibraryExtractPath=${natives_directory}", "-Dio.netty.native.workdir=${natives_directory}",
                "-Dminecraft.launcher.brand=${launcher_name}", "-Dminecraft.launcher.version=${launcher_version}",
                "-cp", "${classpath}"
            ]
        },
        "libraries": [],
        "downloads": {"client": {"path": null, "sha1": "", "size": 0, "url": "https://example.invalid/client.jar"}},
        "assetIndex": {"id": "17", "sha1": "", "size": 0, "url": "https://example.invalid/17.json"},
        "javaVersion": {"component": "java-runtime-delta", "majorVersion": 21},
        "logging": {"client": {"argument": "-Dlog4j.configurationFile=${path}", "file": {"id": "client-1.12.xml", "sha1": "", "size": 0, "url": "https://example.invalid/log.xml"}}}
    });
    let fabric_profile = json!({
        "id": "fabric-loader-0.20.1-1.21.1",
        "inheritsFrom": "1.21.1",
        "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
        "arguments": {
            "game": [],
            "jvm": ["-XX:+UnlockDiagnosticVMOptions", "-XX:-UseBASE64Intrinsics", "-DFabricMcEmu= net.minecraft.client.main.Main "]
        },
        "libraries": []
    });
    write_file(
        &runtime.join("versions/1.21.1/1.21.1.json"),
        &serde_json::to_vec(&version_json).expect("version json"),
    );
    write_file(
        &runtime.join("versions/fabric-loader-0.20.1-1.21.1/fabric-loader-0.20.1-1.21.1.json"),
        &serde_json::to_vec(&fabric_profile).expect("fabric profile"),
    );
    write_file(
        &runtime.join("logging/client-1.12.xml"),
        b"<Configuration/>",
    );

    InstalledGame {
        target: GameTarget::default(),
        fabric_id: "fabric-loader-0.20.1-1.21.1".to_owned(),
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_owned(),
        version_json: "versions/1.21.1/1.21.1.json".to_owned(),
        fabric_profile: "versions/fabric-loader-0.20.1-1.21.1/fabric-loader-0.20.1-1.21.1.json"
            .to_owned(),
        client_jar: "versions/1.21.1/1.21.1.jar".to_owned(),
        asset_index: "assets/indexes/17.json".to_owned(),
        assets_dir: "assets".to_owned(),
        logging_config: Some("logging/client-1.12.xml".to_owned()),
        java_executable: "java/java-runtime-delta/bin/java".to_owned(),
        java_version: "21.0.13.1-1".to_owned(),
        libraries: vec![
            LibraryEntry {
                path: "com/example/alpha/1.0/alpha-1.0.jar".to_owned(),
                sha1: "a".repeat(40),
                size: Some(10),
            },
            LibraryEntry {
                path: "org/ow2/asm/asm/9.10.1/asm-9.10.1.jar".to_owned(),
                sha1: "b".repeat(40),
                size: Some(20),
            },
        ],
    }
}
