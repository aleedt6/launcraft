use super::*;

fn progress(stage: Stage, completed: u64, total: u64) -> InstallProgress {
    InstallProgress {
        stage,
        completed_files: 1,
        total_files: 2,
        completed_bytes: completed,
        total_bytes: total,
    }
}

#[test]
fn percent_covers_all_five_stages() {
    let empty = InstallProgress {
        stage: Stage::Java,
        completed_files: 0,
        total_files: 0,
        completed_bytes: 0,
        total_bytes: 0,
    };
    assert_eq!(overall_percent(Stage::Java, &empty), 0);
    assert_eq!(
        overall_percent(Stage::Java, &progress(Stage::Java, 100, 100)),
        20
    );
    assert_eq!(
        overall_percent(Stage::Assets, &progress(Stage::Assets, 50, 100)),
        50
    );
    assert_eq!(
        overall_percent(Stage::Logging, &progress(Stage::Logging, 100, 100)),
        100
    );
    assert_eq!(
        overall_percent(Stage::Client, &progress(Stage::Client, 3, 10)),
        66
    );
}

#[test]
fn auth_errors_are_described_in_spanish_without_details_that_matter() {
    assert!(describe_auth_error(&AuthError::NoMinecraftLicense).contains("Minecraft"));
    assert!(describe_auth_error(&AuthError::Timeout).contains("tiempo"));
    assert!(
        describe_auth_error(&AuthError::Denied("access_denied".to_owned())).contains("cancelado")
    );
}
