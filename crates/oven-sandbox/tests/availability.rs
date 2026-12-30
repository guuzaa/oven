//! CI distinguishes a working backend from a known host restriction. The
//! actual isolation tests in real.rs always require a successful launch.
use oven_sandbox::{files::Root, probe, run};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const UNSUPPORTED_WINDOWS: &str = "This Windows version does not support MXC process isolation";

#[tokio::test]
#[ignore = "probes the native backend"]
async fn check_backend() {
    let Err(reason) = probe().await else {
        println!("MXC_READY");
        return;
    };

    let tmp = tempfile::tempdir().unwrap();
    let root = Root::new(tmp.path()).unwrap();
    let error = run(
        root,
        "echo unexpected > ran".into(),
        Duration::from_secs(5),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error, reason);
    assert!(!tmp.path().join("ran").try_exists().unwrap());

    // Keep this list narrow. An unknown error must fail the job, including
    // a script that launched but observed an isolation violation.
    let host = std::env::var("OVEN_MXC_CI_RUNNER").unwrap_or_default();
    let limitation = known_limitation(&host, &reason)
        .unwrap_or_else(|| panic!("unexpected MXC probe failure: {reason}"));
    println!("MXC_UNAVAILABLE: {limitation}. Execution refused before launch.");
}

fn known_limitation(host: &str, reason: &str) -> Option<&'static str> {
    match host {
        "ubuntu-24.04"
            if reason.contains("bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted") =>
        {
            Some("Bubblewrap loopback setup denied")
        }
        "windows-2025" if reason == UNSUPPORTED_WINDOWS => Some("Windows build unsupported"),
        "windows-2025"
            if reason.contains("Windows ProcessContainer is unavailable: PSEC is not enabled") =>
        {
            Some("PSEC unavailable")
        }
        "windows-11-arm"
            if reason
                .contains("PowerShell initialization failed (0xC0000142) with UI disabled") =>
        {
            Some("PowerShell requires container UI")
        }
        _ => None,
    }
}

#[test]
fn windows_build_precheck_only_excuses_the_expected_server_runner() {
    assert!(known_limitation("windows-2025", UNSUPPORTED_WINDOWS).is_some());
    assert!(known_limitation("windows-11-arm", UNSUPPORTED_WINDOWS).is_none());
    for host in ["windows-2025", "windows-11-arm"] {
        for reason in [
            "MXC is not supported by this build of Oven",
            "MXC isolation probe failed (exit 45, stdout matched: true, stderr matched: true)",
        ] {
            assert_eq!(known_limitation(host, reason), None);
        }
    }
}
