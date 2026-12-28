//! CI distinguishes a working backend from a known host restriction. The
//! actual isolation tests in real.rs always require a successful launch.
use oven_sandbox::{files::Root, probe, run};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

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
    let limitation = match host.as_str() {
        "ubuntu-24.04"
            if reason.contains("bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted") =>
        {
            "Bubblewrap loopback setup denied"
        }
        "windows-2025"
            if reason.contains("Windows ProcessContainer is unavailable: PSEC is not enabled") =>
        {
            "PSEC unavailable"
        }
        "windows-11-arm"
            if reason
                .contains("PowerShell initialization failed (0xC0000142) with UI disabled") =>
        {
            "PowerShell requires container UI"
        }
        _ => panic!("unexpected MXC probe failure: {reason}"),
    };
    println!("MXC_UNAVAILABLE: {limitation}. Execution refused before launch.");
}
