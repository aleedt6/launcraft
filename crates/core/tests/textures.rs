mod support;

use launcraft_core::{SkinImage, SkinModel, TextureEndpoints, TextureError, TexturesClient};
use serde_json::json;
use support::FakeServer;

fn endpoints(server: &FakeServer) -> TextureEndpoints {
    TextureEndpoints {
        profile: server.url("/minecraft/profile"),
        skin_upload: server.url("/minecraft/profile/skins"),
        capes_active: server.url("/minecraft/profile/capes/active"),
    }
}

fn profile_json(server: &FakeServer) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "id": "069a79f444e94726a5befca90e38aaf5",
        "name": "Alex",
        "skins": [
            {"id": "s1", "state": "INACTIVE", "url": server.url("/tex/old.png"), "variant": "classic"},
            {"id": "s2", "state": "ACTIVE", "url": server.url("/tex/new.png"), "variant": "slim"}
        ],
        "capes": [
            {"id": "c1", "state": "ACTIVE", "url": "https://textures.minecraft.net/cape/c1", "alias": "Migrator"},
            {"id": "c2", "state": "INACTIVE", "url": "https://textures.minecraft.net/cape/c2"}
        ]
    }))
    .expect("json")
}

#[tokio::test]
async fn reads_the_active_skin_and_only_the_accounts_capes() {
    let server = FakeServer::start().await;
    let skin_png = SkinImage::default_skin(SkinModel::Classic)
        .to_png()
        .expect("png");
    server.route_status("/minecraft/profile", 200, profile_json(&server));
    server.route("/tex/new.png", skin_png.clone());
    let client = TexturesClient::new(endpoints(&server)).expect("client");

    let textures = client.textures("mc-access").await.expect("textures");
    assert_eq!(textures.variant, SkinModel::Slim);
    assert_eq!(
        textures.skin_url.as_deref(),
        Some(server.url("/tex/new.png").as_str())
    );
    assert_eq!(textures.capes.len(), 2);
    assert!(textures.capes[0].active);
    assert_eq!(textures.capes[0].label(), "Migrator");
    assert!(!textures.capes[1].active);
    assert_eq!(textures.capes[1].label(), "Capa");

    let bytes = client
        .download_skin(textures.skin_url.as_deref().expect("url"))
        .await
        .expect("download");
    assert_eq!(bytes, skin_png);
    assert!(SkinImage::from_png(&bytes).is_ok());
}

#[tokio::test]
async fn unauthorized_profile_reports_an_expired_session() {
    let server = FakeServer::start().await;
    server.route_status(
        "/minecraft/profile",
        401,
        b"{\"error\":\"Unauthorized\"}".to_vec(),
    );
    let client = TexturesClient::new(endpoints(&server)).expect("client");
    assert!(matches!(
        client.textures("expired").await,
        Err(TextureError::Unauthorized)
    ));
}

#[tokio::test]
async fn uploads_a_normalized_skin_and_switches_capes() {
    let server = FakeServer::start().await;
    server.route_status("/minecraft/profile", 200, profile_json(&server));
    server.route_status("/minecraft/profile/skins", 200, b"{\"id\":\"p\"}".to_vec());
    server.route_status("/minecraft/profile/capes/active", 200, b"{}".to_vec());
    let client = TexturesClient::new(endpoints(&server)).expect("client");
    let skin = SkinImage::default_skin(SkinModel::Classic);

    client
        .upload_skin("mc-access", &skin, SkinModel::Slim)
        .await
        .expect("upload");
    let body = server.body_for("/minecraft/profile/skins").expect("body");
    assert!(body.contains("name=\"variant\""), "{body}");
    assert!(body.contains("slim"), "{body}");
    assert!(body.contains("filename=\"skin.png\""), "{body}");
    assert!(body.contains("PNG"), "the file part must be a PNG");

    client
        .set_cape("mc-access", Some("c1"))
        .await
        .expect("equip");
    let body = server
        .body_for("/minecraft/profile/capes/active")
        .expect("cape body");
    assert!(body.contains("capeId") && body.contains("c1"), "{body}");
    client.set_cape("mc-access", None).await.expect("unequip");
}

#[tokio::test]
async fn skin_upload_errors_are_reported_with_the_service_message() {
    let server = FakeServer::start().await;
    server.route_status(
        "/minecraft/profile/skins",
        400,
        b"{\"errorMessage\":\"Invalid skin file\"}".to_vec(),
    );
    let client = TexturesClient::new(endpoints(&server)).expect("client");
    let skin = SkinImage::default_skin(SkinModel::Classic);
    let error = client
        .upload_skin("mc-access", &skin, SkinModel::Classic)
        .await
        .expect_err("must fail");
    let text = error.to_string();
    assert!(text.contains("400"), "{text}");
    assert!(text.contains("Invalid skin file"), "{text}");
    assert!(!text.contains("mc-access"), "error leaks the token: {text}");
}

#[tokio::test]
async fn skin_downloads_reject_foreign_hosts() {
    let server = FakeServer::start().await;
    let client = TexturesClient::new(endpoints(&server)).expect("client");
    assert!(matches!(
        client.download_skin("http://example.com/skin.png").await,
        Err(TextureError::ForbiddenUrl)
    ));
    assert!(matches!(
        client.download_skin("file:///etc/passwd").await,
        Err(TextureError::ForbiddenUrl)
    ));
}
