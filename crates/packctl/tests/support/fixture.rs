use std::collections::HashMap;

use launcraft_packctl::ModrinthClient;
use serde_json::{Value, json};

use super::FakeServer;

pub struct FakeModrinth {
    pub server: FakeServer,
    pub client: ModrinthClient,
    pub jars: HashMap<&'static str, Vec<u8>>,
}

struct ProjectSpec {
    id: &'static str,
    slug: &'static str,
    versions: Vec<Value>,
}

struct VersionSpec<'a> {
    id: &'a str,
    number: &'a str,
    kind: &'a str,
    date: &'a str,
    bytes: &'a [u8],
    deps: Value,
}

fn version(project_id: &str, slug: &str, spec: &VersionSpec<'_>) -> Value {
    let (sha1, sha512) = launcraft_packctl::hashes(spec.bytes);
    let game_versions = if spec.number == "0.9.0" {
        vec!["1.20.1"]
    } else {
        vec!["1.21.1", "1.21"]
    };
    let filename = format!("{slug}-{}.jar", spec.number);
    json!({
        "id": spec.id,
        "project_id": project_id,
        "version_number": spec.number,
        "version_type": spec.kind,
        "game_versions": game_versions,
        "loaders": ["fabric"],
        "date_published": spec.date,
        "files": [{
            "hashes": {"sha1": sha1, "sha512": sha512},
            "url": format!("https://cdn.modrinth.com/data/{project_id}/versions/{}/{filename}", spec.id),
            "filename": filename,
            "size": spec.bytes.len(),
            "primary": true
        }],
        "dependencies": spec.deps
    })
}

fn decoy(project_id: &str, slug: &str) -> Value {
    let mut value = version(
        project_id,
        slug,
        &VersionSpec {
            id: "verDecoy",
            number: "1.0.0",
            kind: "release",
            date: "2026-05-01",
            bytes: b"wrong-game-version",
            deps: json!([]),
        },
    );
    value["game_versions"] = json!(["1.20.1"]);
    value
}

fn mod_a(first_jar: &[u8], upgraded_jar: &[u8]) -> ProjectSpec {
    ProjectSpec {
        id: "projA",
        slug: "moda",
        versions: vec![
            decoy("projA", "moda"),
            version(
                "projA",
                "moda",
                &VersionSpec {
                    id: "verA0",
                    number: "0.9.0",
                    kind: "release",
                    date: "2026-04-01",
                    bytes: b"old",
                    deps: json!([]),
                },
            ),
            version(
                "projA",
                "moda",
                &VersionSpec {
                    id: "verA1",
                    number: "1.0.0",
                    kind: "release",
                    date: "2026-01-01",
                    bytes: first_jar,
                    deps: json!([
                        {"version_id": null, "project_id": "projB", "dependency_type": "required"},
                        {"version_id": null, "project_id": "projOptional", "dependency_type": "optional"}
                    ]),
                },
            ),
            version(
                "projA",
                "moda",
                &VersionSpec {
                    id: "verA2",
                    number: "2.0.0",
                    kind: "release",
                    date: "2026-02-01",
                    bytes: upgraded_jar,
                    deps: json!([
                        {"version_id": null, "project_id": "projB", "dependency_type": "required"},
                        {"version_id": "verD1", "project_id": "projD", "dependency_type": "required"}
                    ]),
                },
            ),
            version(
                "projA",
                "moda",
                &VersionSpec {
                    id: "verA3",
                    number: "3.0.0-beta",
                    kind: "beta",
                    date: "2026-03-01",
                    bytes: b"beta",
                    deps: json!([]),
                },
            ),
        ],
    }
}

fn dependency_projects(chain_jar: &[u8], leaf_jar: &[u8], extra_jar: &[u8]) -> Vec<ProjectSpec> {
    vec![
        ProjectSpec {
            id: "projB",
            slug: "modb",
            versions: vec![version(
                "projB",
                "modb",
                &VersionSpec {
                    id: "verB1",
                    number: "1.1.0",
                    kind: "release",
                    date: "2026-01-05",
                    bytes: chain_jar,
                    deps: json!([{"version_id": "verC1", "project_id": null, "dependency_type": "required"}]),
                },
            )],
        },
        ProjectSpec {
            id: "projC",
            slug: "modc",
            versions: vec![version(
                "projC",
                "modc",
                &VersionSpec {
                    id: "verC1",
                    number: "1.2.0",
                    kind: "release",
                    date: "2026-01-02",
                    bytes: leaf_jar,
                    deps: json!([]),
                },
            )],
        },
        ProjectSpec {
            id: "projD",
            slug: "modd",
            versions: vec![version(
                "projD",
                "modd",
                &VersionSpec {
                    id: "verD1",
                    number: "0.5.0",
                    kind: "release",
                    date: "2026-01-20",
                    bytes: extra_jar,
                    deps: json!([]),
                },
            )],
        },
    ]
}

fn register_routes(server: &FakeServer, projects: &[ProjectSpec]) -> Vec<Value> {
    let mut all_projects = Vec::new();
    for project in projects {
        let info = json!({"id": project.id, "slug": project.slug, "title": project.slug});
        server.route_json("GET", &format!("/v2/project/{}", project.slug), &info);
        server.route_json("GET", &format!("/v2/project/{}", project.id), &info);
        server.route_json(
            "GET",
            &format!("/v2/project/{}/version", project.id),
            &Value::Array(project.versions.clone()),
        );
        for item in &project.versions {
            let id = item["id"].as_str().expect("id");
            server.route_json("GET", &format!("/v2/version/{id}"), item);
        }
        all_projects.push(info);
    }
    all_projects
}

pub async fn fake_modrinth() -> FakeModrinth {
    let server = FakeServer::start().await;
    let first_jar = b"moda-1.0.0-jar-bytes".to_vec();
    let upgraded_jar = b"moda-2.0.0-jar-bytes".to_vec();
    let chain_jar = b"modb-1.1.0-jar-bytes".to_vec();
    let leaf_jar = b"modc-1.2.0-jar-bytes".to_vec();
    let extra_jar = b"modd-0.5.0-jar-bytes".to_vec();
    let mut jars: HashMap<&'static str, Vec<u8>> = HashMap::new();
    jars.insert("moda-1.0.0.jar", first_jar.clone());
    jars.insert("moda-2.0.0.jar", upgraded_jar.clone());
    jars.insert("modb-1.1.0.jar", chain_jar.clone());
    jars.insert("modc-1.2.0.jar", leaf_jar.clone());
    jars.insert("modd-0.5.0.jar", extra_jar.clone());

    let mut projects = vec![mod_a(&first_jar, &upgraded_jar)];
    projects.extend(dependency_projects(&chain_jar, &leaf_jar, &extra_jar));
    let all_projects = register_routes(&server, &projects);
    server.route_json("GET", "/v2/projects", &Value::Array(all_projects));
    let by_hash = json!({
        launcraft_packctl::hashes(&upgraded_jar).0: projects[0].versions[3].clone(),
        launcraft_packctl::hashes(&chain_jar).0: projects[1].versions[0].clone(),
        launcraft_packctl::hashes(&leaf_jar).0: projects[2].versions[0].clone(),
        launcraft_packctl::hashes(&extra_jar).0: projects[3].versions[0].clone()
    });
    server.route_json("POST", "/v2/version_files", &by_hash);
    let client = ModrinthClient::new(server.base()).expect("client");
    FakeModrinth {
        server,
        client,
        jars,
    }
}

pub fn sample_config() -> launcraft_packctl::PackConfig {
    launcraft_packctl::PackConfig {
        pack: launcraft_packctl::PackMeta {
            name: "Pack de prueba".to_owned(),
            minecraft: "1.21.1".to_owned(),
            fabric_loader: "0.20.1".to_owned(),
            min_launcher: "1.0.0".to_owned(),
            sequence: 1,
            repo: "test/pack".to_owned(),
        },
        mods: Vec::new(),
    }
}

/// Registers the GitHub release endpoints used by publish on the fake server.
pub fn fake_github(server: &FakeServer, repo: &str) -> launcraft_packctl::GitHubClient {
    let base = server.base().to_owned();
    server.route_status_json(
        "POST",
        &format!("/repos/{repo}/releases"),
        201,
        &json!({
            "id": 77,
            "upload_url": format!("{base}/uploads/repos/{repo}/releases/77/assets{{?name,label}}"),
            "html_url": "https://github.com/test/pack/releases/tag/v1.0.0"
        }),
    );
    server.route_status_json(
        "POST",
        &format!("/uploads/repos/{repo}/releases/77/assets"),
        201,
        &json!({}),
    );
    server.route_status_json(
        "PATCH",
        &format!("/repos/{repo}/releases/77"),
        200,
        &json!({"id": 77, "draft": false}),
    );
    server.route_status_json(
        "DELETE",
        &format!("/repos/{repo}/releases/77"),
        204,
        &json!({}),
    );
    launcraft_packctl::GitHubClient::with_api(repo, "test-token".to_owned(), base.as_str())
        .expect("github client")
}
