//! Explicit opt-in because nested sandboxing is unavailable on many CI workers.
use oven_sandbox::{files::Root, probe, run};
use std::{fs, time::Duration};
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires actual MXC backend"]
async fn offline_workspace() {
    probe().await.unwrap();
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("demo 目录");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("data"), "hello").unwrap();
    fs::write(project.join(".env"), "dummy").unwrap();
    fs::create_dir(project.join(".git")).unwrap();
    fs::write(project.join(".git/HEAD"), "dummy").unwrap();
    fs::write(base.path().join("outside"), "secret").unwrap();
    std::os::unix::fs::symlink("../outside", project.join("alias")).unwrap();
    fs::hard_link(project.join(".env"), project.join("hard")).unwrap();
    let root = Root::new(&project).unwrap();
    let token = CancellationToken::new();
    let script = format!(
        r#"set -eu
test -z "${{SSH_AUTH_SOCK-}}${{OPENAI_API_KEY-}}${{HTTP_PROXY-}}"
for path in .env .git/HEAD alias hard '{}' '{}'; do
  if /bin/bash -c 'cat "$1"' _ "$path" 2>/dev/null; then exit 35; fi
done
printf '汉字 %s' "$(cat data)" > data
mkdir -p sub
printf '%s' "a'b" > sub/new
printf ok; printf err >&2; exit 7"#,
        project.join(".env").display(),
        base.path().join("outside").display()
    );
    let output = run(root.clone(), script, Duration::from_secs(8), &token)
        .await
        .unwrap();
    assert_eq!(
        (output.code, output.stdout, output.stderr),
        (7, b"ok".to_vec(), b"err".to_vec())
    );
    assert_eq!(
        fs::read(project.join("data")).unwrap(),
        "汉字 hello".as_bytes()
    );
    assert_eq!(fs::read(project.join("sub/new")).unwrap(), b"a'b");
    assert_eq!(fs::read(project.join(".env")).unwrap(), b"dummy");
    assert_eq!(fs::read(base.path().join("outside")).unwrap(), b"secret");
    let err = run(
        root.clone(),
        "echo new > .env; echo new > data".into(),
        Duration::from_secs(5),
        &token,
    )
    .await
    .unwrap_err();
    assert!(err.contains("protected"), "{err}");
    assert_eq!(fs::read(project.join(".env")).unwrap(), b"dummy");
    assert_eq!(
        fs::read(project.join("data")).unwrap(),
        "汉字 hello".as_bytes()
    );
    let noisy = run(
        root.clone(),
        "(head -c 3000000 /dev/zero >&2) & head -c 3000000 /dev/zero; wait".into(),
        Duration::from_secs(8),
        &token,
    )
    .await
    .unwrap();
    assert!(noisy.truncated);
    assert_eq!((noisy.stdout.len(), noisy.stderr.len()), (2 << 20, 2 << 20));
    let fixture = r#"set -e
printf '[package]\nname="demo"\nversion="0.1.0"\nedition="2021"\n' > Cargo.toml
mkdir src
echo '#[test] fn ok(){}' > src/lib.rs
cargo test --lib --offline"#;
    let build = run(
        root.clone(),
        fixture.into(),
        Duration::from_secs(45),
        &token,
    )
    .await
    .unwrap();
    assert_eq!(build.code, 0, "{}", String::from_utf8_lossy(&build.stderr));
    let timed = run(
        root.clone(),
        "printf changed > data; sleep 5".into(),
        Duration::from_millis(120),
        &token,
    )
    .await
    .unwrap_err();
    assert!(timed.contains("timed out"), "{timed}");
    assert_eq!(
        fs::read(project.join("data")).unwrap(),
        "汉字 hello".as_bytes()
    );
    let copy = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        copy.cancel();
    });
    let cancelled = run(
        root,
        "(sleep 2; echo bad > late) & wait".into(),
        Duration::from_secs(6),
        &token,
    )
    .await
    .unwrap_err();
    assert_eq!(cancelled, "cancelled");
    assert!(!project.join("late").exists());
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires Windows MXC with PowerShell, without UI"]
async fn offline_powershell() {
    probe().await.unwrap();
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("demo 目录");
    fs::create_dir(&project).unwrap();
    fs::write(project.join(".env"), "dummy").unwrap();
    let root = Root::new(&project).unwrap();
    let token = CancellationToken::new();
    let script = r#"$ErrorActionPreference='Stop'
if ($env:OPENAI_API_KEY -or $env:SSH_AUTH_SOCK -or (Test-Path .env)) { exit 41 }
[IO.File]::WriteAllText('created','汉字')
[Console]::Write('out')
[Console]::Error.Write('err')
exit 7"#;
    let output = run(root.clone(), script.into(), Duration::from_secs(12), &token)
        .await
        .unwrap();
    assert_eq!(
        (output.code, output.stdout, output.stderr),
        (7, b"out".to_vec(), b"err".to_vec())
    );
    assert_eq!(fs::read_to_string(project.join("created")).unwrap(), "汉字");
    let result = run(
        root.clone(),
        "[IO.File]::WriteAllText('.ENV','bad')".into(),
        Duration::from_secs(12),
        &token,
    )
    .await;
    assert!(result.unwrap_err().contains("protected"));
    assert_eq!(fs::read(project.join(".env")).unwrap(), b"dummy");
    let stop = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        stop.cancel();
    });
    let err = run(
        root,
        "Start-Sleep 6".into(),
        Duration::from_secs(12),
        &token,
    )
    .await
    .unwrap_err();
    assert_eq!(err, "cancelled");
}
