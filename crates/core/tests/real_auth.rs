//! Real Microsoft sign-in. Needs an Azure application approved for the Minecraft API.
//!
//! Run with: `LAUNCRAFT_MICROSOFT_CLIENT_ID=<app-id> cargo test -p launcraft-core --test real_auth -- --ignored --nocapture`

use launcraft_core::{MicrosoftAuth, SystemBrowser, SystemTokenStore, TokenStore};

#[tokio::test]
#[ignore = "opens the real Microsoft login in the browser; needs an approved Azure client ID"]
async fn signs_in_with_a_real_microsoft_account_and_restores_the_session() {
    let client_id = std::env::var("LAUNCRAFT_MICROSOFT_CLIENT_ID")
        .expect("set LAUNCRAFT_MICROSOFT_CLIENT_ID to your Azure application client ID");
    let auth = MicrosoftAuth::new(client_id).expect("auth");
    let store = SystemTokenStore;

    let session = match auth.login(&SystemBrowser, &store).await {
        Ok(session) => session,
        Err(launcraft_core::AuthError::AppNotApproved) => {
            println!(
                "pending approval: Microsoft, Xbox Live and XSTS succeeded, but the Minecraft API rejected the app (Invalid app registration) until Mojang approves it"
            );
            return;
        }
        Err(error) => panic!("interactive Microsoft login: {error}"),
    };
    println!("signed in as {} ({})", session.username, session.uuid);

    let restored = auth
        .restore(&store)
        .await
        .expect("restore session")
        .expect("stored refresh token");
    assert_eq!(restored.username, session.username);
    assert_eq!(restored.uuid, session.uuid);
    store.clear_refresh_token().expect("clear stored token");
}
