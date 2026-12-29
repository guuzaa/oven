use std::path::Path;
use std::process::{Command, Output};
use tempdir::TempDir;

const CLI: &str = env!("CARGO_BIN_EXE_oven");

fn oven(home: &Path) -> Command {
    let mut cmd = Command::new(CLI);
    cmd.current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("OVEN_SESSION")
        .env_remove("GPUI_HEADLESS")
        .env("DISPLAY", ":99")
        .env("OVEN_DESKTOP", home.join("missing-desktop"));
    cmd
}

fn expect(output: Output, status: i32, error: &str) {
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(error),
        "{output:?}"
    );
}

#[test]
fn model_add_rejects_conflicting_key_sources_without_writing_config() {
    let home = TempDir::new("oven").unwrap();
    let result = oven(home.path())
        .args([
            "model",
            "add",
            "openai",
            "--api-key",
            "dummy-secret",
            "--api-key-env",
            "--model",
            "gpt-4",
            "--no-verify",
            "--yes",
        ])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&result.stderr).contains("dummy-secret"));
    expect(result, 2, "--api-key-env");
    assert!(!home.path().join(".oven/config.toml").exists());
}

#[test]
fn project_choices_require_a_terminal_and_queries_cannot_create_one() {
    let home = TempDir::new("oven-project-choice").unwrap();
    for action in ["set", "forget"] {
        let result = oven(home.path())
            .args(["environment", action])
            .output()
            .unwrap();
        expect(result, 1, "interactive terminal");
    }
    let result = oven(home.path())
        .args(["-Q", "/permissions"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(!String::from_utf8_lossy(&result.stdout).contains("Choose project environment"));
    let show = oven(home.path()).arg("environment").output().unwrap();
    assert!(show.status.success(), "{show:?}");
    assert!(String::from_utf8_lossy(&show.stdout).contains("Saved choice: none"));
    assert!(!home.path().join(".oven/project-trust-v1").exists());
}

#[test]
fn query_without_credentials_points_to_cli_setup() {
    let home = TempDir::new("oven").unwrap();
    let result = oven(home.path())
        .env_remove("OVEN_API_KEY")
        .env_remove("OVEN_MODEL")
        .env_remove("OVEN_BASE_URL")
        .args(["-Q", "hello"])
        .output()
        .unwrap();
    expect(result, 1, "oven model add --activate");
}

#[test]
fn terminal_modes_do_not_attempt_desktop_discovery() {
    let home = TempDir::new("oven").unwrap();
    for args in [
        &[][..],
        &["-C", "."],
        &["tui"],
        &["tui", "-C", "."],
        &["--tui", "-c"],
        &["--session", "saved"],
        &["--amnesia"],
    ] {
        expect(
            oven(home.path()).args(args).output().unwrap(),
            2,
            "requires a terminal",
        );
    }
    let query = oven(home.path())
        .args(["-C", ".", "-Q", "/permissions"])
        .output()
        .unwrap();
    assert!(query.status.success(), "{query:?}");
    assert!(String::from_utf8_lossy(&query.stdout).contains("Workspace"));
}

#[test]
fn explicit_launch_errors_do_not_silently_change_modes() {
    let home = TempDir::new("oven").unwrap();
    for args in [&["desktop"][..], &["--desktop", "-C", "."]] {
        expect(
            oven(home.path()).args(args).output().unwrap(),
            1,
            "missing-desktop",
        );
    }
    for args in [
        &["-Q", "text", "desktop"][..],
        &["--amnesia", "desktop"],
        &["desktop", "-w"],
        &["desktop", "--wait"],
        &["tui", "--desktop"],
        &["-c", "tui", "-s", "saved"],
        &["desktop", "-C", "missing-project"],
        &["tui", "-C", "missing-project"],
    ] {
        expect(oven(home.path()).args(args).output().unwrap(), 2, "error:");
    }
}

#[cfg(unix)]
#[test]
fn desktop_reports_spawn_success_independently_of_the_child_exit_status() {
    let home = TempDir::new("oven").unwrap();
    let output = oven(home.path())
        .env("OVEN_DESKTOP", "/usr/bin/false")
        .arg("desktop")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_without_a_display_uses_the_terminal_even_with_desktop_installed() {
    let home = TempDir::new("oven").unwrap();
    let mut cmd = oven(home.path());
    cmd.env_remove("DISPLAY").env("WAYLAND_DISPLAY", "");
    expect(cmd.output().unwrap(), 2, "requires a terminal");
    let mut desktop = oven(home.path());
    desktop.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    expect(
        desktop.arg("desktop").output().unwrap(),
        1,
        "graphical session",
    );
}

#[test]
fn query_uses_restricted_startup_before_project_mcp_and_provider_overrides() {
    let home = TempDir::new("oven-query").unwrap();
    let root = home.path();
    std::fs::create_dir(root.join(".oven")).unwrap();
    std::fs::write(
        root.join(".oven/config.toml"),
        "[permissions]\nprofile='read_only'\napproval='never'",
    )
    .unwrap();
    std::fs::write(
        root.join(".oven.toml"),
        "[mcps.bad]\ncommand='must-not-exist'\n[providers.bad]\nbase_url='http://127.0.0.1:1'",
    )
    .unwrap();
    let query = oven(root).args(["-Q", "/permissions"]).output().unwrap();
    assert!(query.status.success(), "{query:?}");
    let summary = String::from_utf8_lossy(&query.stdout);
    assert!(
        summary.contains("ReadOnly") && summary.contains("Never"),
        "{query:?}"
    );
    std::fs::write(
        root.join(".oven.toml"),
        "[permissions]\nprofile='workspace'",
    )
    .unwrap();
    let failed = oven(root).args(["-Q", "/permissions"]).output().unwrap();
    assert!(!failed.status.success());
}
