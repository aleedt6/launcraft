#![allow(dead_code)]

pub mod launch;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use launcraft_core::{
    Arch, Endpoints, GameTarget, InstallOptions, InstallProgress, Installer, Os, Paths, Platform,
};
use serde_json::json;
use sha1::{Digest, Sha1};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub const VERSION_MANIFEST_ROUTE: &str = "/mojang/version_manifest_v2.json";
pub const VERSION_JSON_ROUTE: &str = "/mojang/v/1.21.1.json";
pub const ASSET_INDEX_ROUTE: &str = "/mojang/assetindex/17.json";
pub const FABRIC_PROFILE_ROUTE: &str = "/fabric/v2/versions/loader/1.21.1/0.20.1/profile/json";

pub const CLIENT: &str = "client";
pub const ALPHA: &str = "alpha";
pub const ASM_FABRIC: &str = "asm_fabric";
pub const ASM_VANILLA: &str = "asm_vanilla";
pub const WINONLY: &str = "winonly";
pub const LINUXONLY: &str = "linuxonly";
pub const FABRIC_LOADER: &str = "fabric_loader";
pub const INTERMEDIARY: &str = "intermediary";
pub const JAVA_BIN: &str = "java_bin";
pub const JAVA_LIB: &str = "java_lib";
pub const LOG: &str = "log";
pub const ASSET_A: &str = "asset_a";
pub const ASSET_B: &str = "asset_b";

pub fn sha1_hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha1::digest(data);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

#[derive(Clone, Debug)]
pub enum Action {
    Ok,
    Status(u16),
    DropAfter(usize),
}

struct Route {
    status: u16,
    body: Vec<u8>,
    actions: VecDeque<Action>,
}

#[derive(Default)]
struct State {
    routes: HashMap<String, Route>,
    log: Vec<(String, Option<String>)>,
    bodies: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct FakeServer {
    base: String,
    state: Arc<Mutex<State>>,
}

impl FakeServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let state = Arc::new(Mutex::new(State::default()));
        let accept_state = Arc::clone(&state);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let state = Arc::clone(&accept_state);
                tokio::spawn(async move {
                    handle(stream, state).await;
                });
            }
        });
        Self {
            base: format!("http://{address}"),
            state,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Edits a JSON route in place and returns the new body.
    pub fn update_json(&self, path: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut guard = self.state.lock().expect("state");
        let route = guard.routes.get_mut(path).expect("route exists");
        let mut value: serde_json::Value = serde_json::from_slice(&route.body).expect("route json");
        edit(&mut value);
        let body = serde_json::to_vec(&value).expect("route json");
        route.body.clone_from(&body);
        body
    }

    pub fn route(&self, path: &str, body: impl Into<Vec<u8>>) {
        let mut guard = self.state.lock().expect("state");
        guard.routes.insert(
            path.to_owned(),
            Route {
                status: 200,
                body: body.into(),
                actions: VecDeque::new(),
            },
        );
    }

    pub fn route_status(&self, path: &str, status: u16, body: impl Into<Vec<u8>>) {
        let mut guard = self.state.lock().expect("state");
        guard.routes.insert(
            path.to_owned(),
            Route {
                status,
                body: body.into(),
                actions: VecDeque::new(),
            },
        );
    }

    /// Body of the most recent request received at a path.
    pub fn body_for(&self, path: &str) -> Option<String> {
        let guard = self.state.lock().expect("state");
        guard
            .bodies
            .iter()
            .rev()
            .find(|(seen, _)| seen == path)
            .map(|(_, body)| body.clone())
    }

    pub fn push_actions(&self, path: &str, actions: impl IntoIterator<Item = Action>) {
        let mut guard = self.state.lock().expect("state");
        let route = guard.routes.get_mut(path).expect("route exists");
        route.actions.extend(actions);
    }

    pub fn count(&self, path: &str) -> usize {
        self.requests()
            .iter()
            .filter(|(path_seen, _)| path_seen == path)
            .count()
    }

    pub fn ranges(&self, path: &str) -> Vec<Option<String>> {
        self.requests()
            .into_iter()
            .filter(|(path_seen, _)| path_seen == path)
            .map(|(_, range)| range)
            .collect()
    }

    pub fn requests(&self) -> Vec<(String, Option<String>)> {
        self.state.lock().expect("state").log.clone()
    }

    pub fn clear_log(&self) {
        let mut guard = self.state.lock().expect("state");
        guard.log.clear();
        guard.bodies.clear();
    }
}

async fn handle(mut stream: tokio::net::TcpStream, state: Arc<Mutex<State>>) {
    let Some((head, request_body)) = read_request(&mut stream).await else {
        return;
    };
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_owned();
    let range = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("range"))
        .and_then(|(_, value)| value.trim().strip_prefix("bytes="))
        .and_then(|value| value.strip_suffix('-'))
        .and_then(|value| value.parse::<usize>().ok());
    let requested = range.map(|start| format!("bytes={start}-"));
    let found = {
        let mut guard = state.lock().expect("state");
        guard.log.push((path.clone(), requested));
        guard.bodies.push((
            path.clone(),
            String::from_utf8_lossy(&request_body).into_owned(),
        ));
        guard.routes.get_mut(&path).map(|route| {
            let action = route.actions.pop_front().unwrap_or(Action::Ok);
            (action, route.body.clone(), route.status)
        })
    };
    let Some((action, body, status)) = found else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        let _ = stream.shutdown().await;
        return;
    };
    let start = range.unwrap_or(0);
    match action {
        Action::Status(code) => {
            let head =
                format!("HTTP/1.1 {code} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(head.as_bytes()).await;
        }
        Action::Ok if start > 0 && start < body.len() => {
            let slice = &body[start..];
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
                slice.len(),
                body.len() - 1,
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(slice).await;
        }
        Action::Ok if start >= body.len() && start > 0 => {
            let _ = stream
                .write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        }
        Action::Ok => {
            let reason = match status {
                200 => "OK",
                201 => "Created",
                400 => "Bad Request",
                401 => "Unauthorized",
                403 => "Forbidden",
                404 => "Not Found",
                422 => "Unprocessable Entity",
                _ => "Status",
            };
            let head = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        }
        Action::DropAfter(limit) => {
            let slice = body.get(start..).unwrap_or_default();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                slice.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&slice[..slice.len().min(limit)]).await;
        }
    }
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buffer = vec![0u8; 16384];
    let mut read = 0;
    let header_end = loop {
        if read == buffer.len() {
            return None;
        }
        let count = stream.read(&mut buffer[read..]).await.ok()?;
        if count == 0 {
            return None;
        }
        read += count;
        if let Some(position) = buffer[..read]
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
        {
            break position + 4;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let content_length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end..read].to_vec();
    if body.len() < content_length {
        let mut rest = vec![0u8; content_length - body.len()];
        stream.read_exact(&mut rest).await.ok()?;
        body.extend_from_slice(&rest);
    }
    body.truncate(content_length);
    Some((head, body))
}

pub struct Entry {
    pub route: String,
    pub dest: PathBuf,
    pub bytes: Vec<u8>,
}

pub struct TestEnv {
    pub temp: TempDir,
    pub server: FakeServer,
    pub paths: Paths,
    pub endpoints: Endpoints,
    pub target: GameTarget,
    pub entries: HashMap<&'static str, Entry>,
}

impl TestEnv {
    pub fn route_url(&self, key: &str) -> String {
        self.server.url(&self.entries[key].route)
    }

    pub fn route(&self, key: &str) -> &str {
        &self.entries[key].route
    }

    pub fn dest(&self, key: &str) -> &PathBuf {
        &self.entries[key].dest
    }

    pub fn bytes(&self, key: &str) -> &[u8] {
        &self.entries[key].bytes
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.paths.runtime_dir()
    }

    /// Edits the version JSON and keeps the version manifest's SHA-1 in sync.
    pub fn update_version_json(&self, edit: impl FnOnce(&mut serde_json::Value)) {
        let bytes = self.server.update_json(VERSION_JSON_ROUTE, edit);
        let sha1 = sha1_hex(&bytes);
        self.server.update_json(VERSION_MANIFEST_ROUTE, |manifest| {
            manifest["versions"][0]["sha1"] = serde_json::Value::String(sha1);
        });
    }

    /// Edits the asset index and keeps the version JSON's SHA-1 in sync.
    pub fn update_asset_index(&self, edit: impl FnOnce(&mut serde_json::Value)) {
        let bytes = self.server.update_json(ASSET_INDEX_ROUTE, edit);
        let sha1 = sha1_hex(&bytes);
        self.update_version_json(|version| {
            version["assetIndex"]["sha1"] = serde_json::Value::String(sha1);
        });
    }

    /// Keys that must exist after a successful install on the test platform (Linux `x86_64`).
    pub fn installed_keys() -> [&'static str; 11] {
        [
            CLIENT,
            ALPHA,
            ASM_FABRIC,
            LINUXONLY,
            FABRIC_LOADER,
            INTERMEDIARY,
            JAVA_BIN,
            JAVA_LIB,
            LOG,
            ASSET_A,
            ASSET_B,
        ]
    }

    pub fn assert_installed(&self) {
        for key in Self::installed_keys() {
            let entry = &self.entries[key];
            let actual = std::fs::read(&entry.dest)
                .unwrap_or_else(|_| panic!("{key} was not installed at {}", entry.dest.display()));
            assert_eq!(actual, entry.bytes, "{key} has wrong content");
            assert!(
                !part_file(&entry.dest).exists(),
                "{key} left a partial file"
            );
        }
        for key in [WINONLY, ASM_VANILLA] {
            assert!(
                !self.entries[key].dest.exists(),
                "{key} must not be installed on Linux"
            );
        }
    }
}

pub fn part_file(dest: &std::path::Path) -> PathBuf {
    let mut name = dest.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

fn pattern(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|index| {
            let low = u8::try_from(index % 256).unwrap_or(0);
            let block = u8::try_from((index / 251) % 256).unwrap_or(0);
            low.wrapping_mul(31).wrapping_add(seed).wrapping_add(block)
        })
        .collect()
}

fn push_entry(
    server: &FakeServer,
    entries: &mut HashMap<&'static str, Entry>,
    key: &'static str,
    route: String,
    dest: PathBuf,
    bytes: Vec<u8>,
) {
    server.route(&route, bytes.clone());
    entries.insert(key, Entry { route, dest, bytes });
}

fn register_vanilla_entries(
    server: &FakeServer,
    entries: &mut HashMap<&'static str, Entry>,
    runtime: &std::path::Path,
) {
    let libraries = runtime.join("libraries");
    push_entry(
        server,
        entries,
        CLIENT,
        "/mojang/client.jar".into(),
        runtime.join("versions/1.21.1/1.21.1.jar"),
        pattern(1, 300_000),
    );
    push_entry(
        server,
        entries,
        ALPHA,
        "/libs/com/example/alpha/1.0/alpha-1.0.jar".into(),
        libraries.join("com/example/alpha/1.0/alpha-1.0.jar"),
        pattern(2, 4_000),
    );
    push_entry(
        server,
        entries,
        ASM_VANILLA,
        "/libs/org/ow2/asm/asm/9.6/asm-9.6.jar".into(),
        libraries.join("org/ow2/asm/asm/9.6/asm-9.6.jar"),
        pattern(4, 2_500),
    );
    push_entry(
        server,
        entries,
        WINONLY,
        "/libs/com/example/winonly/1.0/winonly-1.0.jar".into(),
        libraries.join("com/example/winonly/1.0/winonly-1.0.jar"),
        pattern(5, 1_500),
    );
    push_entry(
        server,
        entries,
        LINUXONLY,
        "/libs/com/example/linuxonly/1.0/linuxonly-1.0.jar".into(),
        libraries.join("com/example/linuxonly/1.0/linuxonly-1.0.jar"),
        pattern(6, 1_700),
    );
    push_entry(
        server,
        entries,
        LOG,
        "/mojang/log/client-1.12.xml".into(),
        runtime.join("logging/client-1.12.xml"),
        b"<Configuration status=\"WARN\"/>".to_vec(),
    );
}

fn register_fabric_entries(
    server: &FakeServer,
    entries: &mut HashMap<&'static str, Entry>,
    runtime: &std::path::Path,
) {
    let libraries = runtime.join("libraries");
    let java = runtime.join("java/java-runtime-delta");
    push_entry(
        server,
        entries,
        ASM_FABRIC,
        "/maven/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar".into(),
        libraries.join("org/ow2/asm/asm/9.10.1/asm-9.10.1.jar"),
        pattern(3, 2_000),
    );
    push_entry(
        server,
        entries,
        FABRIC_LOADER,
        "/maven/net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar".into(),
        libraries.join("net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar"),
        pattern(7, 3_000),
    );
    push_entry(
        server,
        entries,
        INTERMEDIARY,
        "/maven/net/fabricmc/intermediary/1.21.1/intermediary-1.21.1.jar".into(),
        libraries.join("net/fabricmc/intermediary/1.21.1/intermediary-1.21.1.jar"),
        pattern(8, 1_100),
    );
    push_entry(
        server,
        entries,
        JAVA_BIN,
        "/java/bin/java".into(),
        java.join("bin/java"),
        pattern(9, 5_000),
    );
    push_entry(
        server,
        entries,
        JAVA_LIB,
        "/java/lib/jli.so".into(),
        java.join("lib/jli.so"),
        pattern(10, 2_500),
    );
    server.route(
        &format!("{}.sha1", entries[FABRIC_LOADER].route),
        format!("{}\n", sha1_hex(&entries[FABRIC_LOADER].bytes)),
    );
    server.route(
        &format!("{}.sha1", entries[INTERMEDIARY].route),
        format!(
            "{}  intermediary.jar\n",
            sha1_hex(&entries[INTERMEDIARY].bytes)
        ),
    );
}

fn register_asset_entries(
    server: &FakeServer,
    entries: &mut HashMap<&'static str, Entry>,
    runtime: &std::path::Path,
) {
    let asset_a = pattern(11, 900);
    let asset_b = pattern(12, 1_300);
    let sounds_hash = sha1_hex(&asset_a);
    let icon_hash = sha1_hex(&asset_b);
    let sounds_route = format!("/resources/{}/{}", &sounds_hash[..2], sounds_hash);
    let icon_route = format!("/resources/{}/{}", &icon_hash[..2], icon_hash);
    let sounds_dest = runtime
        .join("assets/objects")
        .join(&sounds_hash[..2])
        .join(&sounds_hash);
    let icon_dest = runtime
        .join("assets/objects")
        .join(&icon_hash[..2])
        .join(&icon_hash);
    push_entry(server, entries, ASSET_A, sounds_route, sounds_dest, asset_a);
    push_entry(server, entries, ASSET_B, icon_route, icon_dest, asset_b);
}

fn register_entries(server: &FakeServer, paths: &Paths) -> HashMap<&'static str, Entry> {
    let runtime = paths.runtime_dir();
    let mut entries = HashMap::new();
    register_vanilla_entries(server, &mut entries, &runtime);
    register_fabric_entries(server, &mut entries, &runtime);
    register_asset_entries(server, &mut entries, &runtime);
    entries
}

fn raw_download(
    server: &FakeServer,
    entries: &HashMap<&'static str, Entry>,
    key: &str,
) -> serde_json::Value {
    let entry = &entries[key];
    json!({"sha1": sha1_hex(&entry.bytes), "size": entry.bytes.len(), "url": server.url(&entry.route)})
}

fn register_java(server: &FakeServer, entries: &HashMap<&'static str, Entry>) {
    let mut files = serde_json::Map::new();
    files.insert("bin".into(), json!({"type": "directory"}));
    files.insert("lib".into(), json!({"type": "directory"}));
    files.insert("bin/java".into(), json!({"type": "file", "executable": true, "downloads": {"raw": raw_download(server, entries, JAVA_BIN)}}));
    files.insert("lib/jli.so".into(), json!({"type": "file", "executable": false, "downloads": {"raw": raw_download(server, entries, JAVA_LIB)}}));
    if cfg!(unix) {
        files.insert(
            "lib/alias".into(),
            json!({"type": "link", "target": "../bin/java"}),
        );
    }
    let manifest = serde_json::to_vec(&json!({"files": files})).expect("java manifest");
    server.route("/mojang/java/manifest-linux.json", manifest.clone());
    let index = serde_json::to_vec(&json!({
        "gamecore": [],
        "linux": {
            "java-runtime-delta": [{
                "version": {"name": "21.0.13.1-1"},
                "manifest": {"url": server.url("/mojang/java/manifest-linux.json"), "sha1": sha1_hex(&manifest), "size": manifest.len()}
            }]
        }
    }))
    .expect("java index");
    server.route("/mojang/java/all.json", index);
}

fn register_asset_index(server: &FakeServer, entries: &HashMap<&'static str, Entry>) -> Vec<u8> {
    let index = serde_json::to_vec(&json!({
        "objects": {
            "minecraft/sounds/a.ogg": {"hash": sha1_hex(&entries[ASSET_A].bytes), "size": entries[ASSET_A].bytes.len()},
            "icons/icon_16x16.png": {"hash": sha1_hex(&entries[ASSET_B].bytes), "size": entries[ASSET_B].bytes.len()}
        }
    }))
    .expect("asset index");
    server.route(ASSET_INDEX_ROUTE, index.clone());
    index
}

fn register_version(
    server: &FakeServer,
    entries: &HashMap<&'static str, Entry>,
    asset_index: &[u8],
) {
    let artifact = |key: &str, path: &str| {
        json!({
            "path": path,
            "sha1": sha1_hex(&entries[key].bytes),
            "size": entries[key].bytes.len(),
            "url": server.url(&entries[key].route)
        })
    };
    let log = raw_download(server, entries, LOG);
    let client = raw_download(server, entries, CLIENT);
    let version = serde_json::to_vec(&json!({
        "id": "1.21.1",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "javaVersion": {"component": "java-runtime-delta", "majorVersion": 21},
        "assetIndex": {"id": "17", "sha1": sha1_hex(asset_index), "size": asset_index.len(), "totalSize": 1, "url": server.url(ASSET_INDEX_ROUTE)},
        "downloads": {"client": client},
        "logging": {"client": {"argument": "-Dlog4j.configurationFile=${path}", "type": "log4j2-xml", "file": {"id": "client-1.12.xml", "sha1": log["sha1"], "size": log["size"], "url": log["url"]}}},
        "libraries": [
            {"name": "com.example:alpha:1.0", "downloads": {"artifact": artifact(ALPHA, "com/example/alpha/1.0/alpha-1.0.jar")}},
            {"name": "org.ow2.asm:asm:9.6", "downloads": {"artifact": artifact(ASM_VANILLA, "org/ow2/asm/asm/9.6/asm-9.6.jar")}},
            {"name": "com.example:winonly:1.0", "rules": [{"action": "allow", "os": {"name": "windows"}}], "downloads": {"artifact": artifact(WINONLY, "com/example/winonly/1.0/winonly-1.0.jar")}},
            {"name": "com.example:linuxonly:1.0", "rules": [{"action": "allow", "os": {"name": "linux"}}], "downloads": {"artifact": artifact(LINUXONLY, "com/example/linuxonly/1.0/linuxonly-1.0.jar")}}
        ]
    }))
    .expect("version json");
    server.route(VERSION_JSON_ROUTE, version.clone());
    let manifest = serde_json::to_vec(&json!({
        "latest": {"release": "1.21.1", "snapshot": "1.21.1"},
        "versions": [{"id": "1.21.1", "type": "release", "url": server.url(VERSION_JSON_ROUTE), "sha1": sha1_hex(&version)}]
    }))
    .expect("version manifest");
    server.route(VERSION_MANIFEST_ROUTE, manifest);
}

fn register_fabric_profile(server: &FakeServer, entries: &HashMap<&'static str, Entry>) {
    let profile = serde_json::to_vec(&json!({
        "id": "fabric-loader-0.20.1-1.21.1",
        "inheritsFrom": "1.21.1",
        "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
        "arguments": {"game": [], "jvm": ["-DFabricMcEmu= net.minecraft.client.main.Main "]},
        "libraries": [
            {"name": "org.ow2.asm:asm:9.10.1", "url": server.url("/maven/"), "sha1": sha1_hex(&entries[ASM_FABRIC].bytes), "size": entries[ASM_FABRIC].bytes.len()},
            {"name": "net.fabricmc:intermediary:1.21.1", "url": server.url("/maven/")},
            {"name": "net.fabricmc:fabric-loader:0.20.1", "url": server.url("/maven/")}
        ]
    }))
    .expect("fabric profile");
    server.route(FABRIC_PROFILE_ROUTE, profile);
}

pub async fn setup() -> TestEnv {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = Paths::new(temp.path().join("data"));
    let server = FakeServer::start().await;
    let entries = register_entries(&server, &paths);
    register_java(&server, &entries);
    let asset_index = register_asset_index(&server, &entries);
    register_version(&server, &entries, &asset_index);
    register_fabric_profile(&server, &entries);
    let endpoints = Endpoints {
        version_manifest: server.url(VERSION_MANIFEST_ROUTE),
        java_runtime_index: server.url("/mojang/java/all.json"),
        fabric_meta_base: server.url("/fabric"),
        resources_base: server.url("/resources"),
    };
    let target = GameTarget {
        minecraft: "1.21.1".to_owned(),
        fabric_loader: "0.20.1".to_owned(),
    };
    TestEnv {
        temp,
        server,
        paths,
        endpoints,
        target,
        entries,
    }
}

pub fn test_options() -> InstallOptions {
    InstallOptions {
        platform: Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        },
        concurrency: 4,
        max_attempts: 3,
        retry_delay: Duration::from_millis(1),
        disk_space_margin: 0,
        space_probe: Arc::new(|_| Ok(u64::MAX / 2)),
    }
}

type ProgressSink = Arc<Mutex<Vec<InstallProgress>>>;

pub async fn run_install(
    env: &TestEnv,
    options: InstallOptions,
) -> (
    Result<launcraft_core::InstalledGame, launcraft_core::CoreError>,
    Vec<InstallProgress>,
) {
    let events: ProgressSink = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let callback = move |progress| {
        sink.lock().expect("sink").push(progress);
    };
    let installer =
        Installer::new(env.paths.clone(), env.endpoints.clone(), options).expect("installer");
    let result = installer.install(&env.target, &callback).await;
    let collected = events.lock().expect("events").clone();
    (result, collected)
}
