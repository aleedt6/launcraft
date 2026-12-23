use super::*;

use crate::sync_plan::{PlanOp, build_plan};
use crate::sync_state::{CrashPoint, apply_with_simulated_crash, recover_interrupted};

fn stage_downloads(h: &Harness, ops: &[PlanOp], files: &[(&str, &[u8], FilePolicy)]) {
    for op in ops {
        let Some(staging) = &op.staging else {
            continue;
        };
        let content = files
            .iter()
            .find(|(path, _, _)| *path == staging)
            .map(|(_, content, _)| *content)
            .expect("staged content");
        let dest = h.paths.staging_dir().join(staging);
        std::fs::create_dir_all(dest.parent().expect("parent")).expect("dirs");
        std::fs::write(dest, content).expect("stage");
    }
}

fn assert_rolled_back(h: &Harness, old_state: &InstalledState, crash: CrashPoint) {
    assert_eq!(h.state().as_ref(), Some(old_state), "state after {crash:?}");
    assert_eq!(
        h.read("mods/alpha.jar").as_deref(),
        Some(&b"alpha-v1"[..]),
        "{crash:?}"
    );
    assert_eq!(
        h.read("mods/beta.jar").as_deref(),
        Some(&b"beta"[..]),
        "{crash:?}"
    );
    assert_eq!(
        h.read("mods/gamma.jar").as_deref(),
        Some(&b"gamma"[..]),
        "{crash:?}"
    );
    assert_eq!(h.read("mods/delta.jar"), None, "{crash:?}");
    assert_eq!(
        h.read("mods/epsilon.jar").as_deref(),
        Some(&b"player-epsilon"[..]),
        "{crash:?}"
    );
    assert_eq!(
        h.read("mods/mine.jar").as_deref(),
        Some(&b"player-mod"[..]),
        "{crash:?}"
    );
    assert_eq!(h.read("respaldo/mods/epsilon.jar"), None, "{crash:?}");
    assert!(!h.paths.sync_journal().exists(), "{crash:?}");
    assert!(!h.paths.staging_dir().exists(), "{crash:?}");
    assert!(!h.paths.rollback_dir().exists(), "{crash:?}");
}

#[tokio::test]
async fn recovers_from_a_crash_at_every_step_and_then_updates() {
    let seq1: &[(&str, &[u8], FilePolicy)] = &[
        ("mods/alpha.jar", b"alpha-v1", FilePolicy::Enforce),
        ("mods/beta.jar", b"beta", FilePolicy::Enforce),
        ("mods/gamma.jar", b"gamma", FilePolicy::Enforce),
    ];
    let seq2: &[(&str, &[u8], FilePolicy)] = &[
        ("mods/alpha.jar", b"alpha-v2", FilePolicy::Enforce),
        ("mods/gamma.jar", b"gamma", FilePolicy::Enforce),
        ("mods/delta.jar", b"delta", FilePolicy::Enforce),
        ("mods/epsilon.jar", b"pack-epsilon", FilePolicy::Enforce),
    ];
    let crash_points = [
        CrashPoint::AfterOps(0),
        CrashPoint::AfterOps(1),
        CrashPoint::AfterOps(2),
        CrashPoint::AfterOps(3),
        CrashPoint::AfterOps(4),
        CrashPoint::AfterStateWrite,
    ];
    for crash in crash_points {
        run_crash_case(seq1, seq2, crash).await;
    }
}

async fn run_crash_case(
    seq1: &[(&str, &[u8], FilePolicy)],
    seq2: &[(&str, &[u8], FilePolicy)],
    crash: CrashPoint,
) {
    let h = Harness::new();
    h.publish(1, "1.0.0", "1.0.0", seq1);
    h.sync().await.expect("sync seq1");
    h.write("mods/mine.jar", b"player-mod");
    h.write("mods/epsilon.jar", b"player-epsilon");
    h.publish(2, "2.0.0", "1.0.0", seq2);
    let old_state = h.state().expect("installed");
    let manifest = build_test_manifest(2, "2.0.0", "1.0.0", seq2);
    let instance = h.instance();
    let plan = build_plan(&manifest, Some(&old_state), &instance).expect("plan");
    assert_eq!(
        plan.ops.len(),
        4,
        "replace, install, backup+install, remove"
    );
    stage_downloads(&h, &plan.ops, seq2);

    apply_with_simulated_crash(
        &h.paths,
        Some(&old_state),
        &plan.new_state,
        &plan.ops,
        crash,
    )
    .expect("simulated crash leaves the journal");
    assert!(h.paths.sync_journal().exists(), "journal after {crash:?}");

    recover_interrupted(&h.paths).expect("recovery");
    assert_rolled_back(&h, &old_state, crash);
    recover_interrupted(&h.paths).expect("second recovery is a no-op");
    assert_rolled_back(&h, &old_state, crash);

    let report = h.sync().await.expect("sync after recovery");
    assert_eq!(
        report.status,
        SyncStatus::Updated {
            from: Some(1),
            to: 2,
            added: 2,
            updated: 1,
            removed: 1
        },
        "{crash:?}"
    );
    assert_eq!(h.read("mods/alpha.jar").as_deref(), Some(&b"alpha-v2"[..]));
    assert_eq!(h.read("mods/beta.jar"), None);
    assert_eq!(h.read("mods/delta.jar").as_deref(), Some(&b"delta"[..]));
    assert_eq!(
        h.read("mods/epsilon.jar").as_deref(),
        Some(&b"pack-epsilon"[..])
    );
    assert_eq!(
        h.read("respaldo/mods/epsilon.jar").as_deref(),
        Some(&b"player-epsilon"[..])
    );
    assert_eq!(h.read("mods/mine.jar").as_deref(), Some(&b"player-mod"[..]));
    assert_eq!(h.state().expect("installed").sequence, 2);
}
