//! Exercise both terminal frontends through native PTYs, including ConPTY.
#[path = "support/terminal.rs"]
mod terminal;
use oven_client::wire::RUNTIME_DIR;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use terminal::{Terminal, wait_for_shutdown};

fn open(home: &Path) -> Terminal {
    let mut command = terminal::command(home);
    command.args(["--session", "handoff"]);
    command.env("OVEN_API_KEY", "fixture");
    command.env("OVEN_BASE_URL", "http://127.0.0.1:1");
    Terminal::spawn(command)
}

fn status(home: &Path) -> serde_json::Value {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_oven"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("OVEN_SESSION")
        .current_dir(home)
        .args(["server-status", "--json"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn server_status_does_not_create_a_runtime_or_assume_idle() {
    let home = tempdir::TempDir::new("oven-no-service").unwrap();
    let report = status(home.path());
    assert_eq!(report["running"], false);
    assert_eq!(report["expected_protocol"], oven_client::SESSION_PROTOCOL);
    assert!(report["protocol"].is_null() && report["idle"].is_null());
    assert!(!home.path().join(".oven").join(RUNTIME_DIR).exists());
}

fn wait_for(terminal: &mut Terminal, text: &str, type_probe: bool) {
    terminal
        .wait(text, type_probe.then_some(text), |screen| {
            screen.contains(text)
        })
        .unwrap();
}

fn exited_successfully(mut terminal: Terminal) -> bool {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = terminal.child.try_wait().unwrap() {
            return status.success();
        }
        assert!(Instant::now() < deadline, "terminal did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn losing_the_controller_promotes_the_waiting_terminal() {
    let home = tempdir::TempDir::new("oven-pty").unwrap();
    let sessions = home.path().join(".oven/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("handoff.jsonl"), "").unwrap();
    let mut first = open(home.path());
    first.choose_restricted().unwrap();
    wait_for(&mut first, "firstdraft", true);
    let report = status(home.path());
    assert_eq!(report["running"], true);
    assert_eq!(report["idle"], false);
    assert_eq!(report["protocol"], oven_client::SESSION_PROTOCOL);
    assert_eq!(report["management"], oven_client::MANAGEMENT_PROTOCOL);
    assert_eq!(report["sessions"], 1);
    assert_eq!(report["clients"], 1);
    let mut second = open(home.path());
    wait_for(&mut second, "Read-only", false);
    drop(first);
    wait_for(&mut second, "promoted", true);
    let mut returning = open(home.path());
    wait_for(&mut returning, "Read-only", false);
    drop(returning);
    drop(second);
    wait_for_shutdown(home.path());
}

#[test]
fn cancelling_a_first_open_does_not_start_the_session_server() {
    let home = tempdir::TempDir::new("oven-unknown").unwrap();
    let mut command = terminal::command(home.path());
    command.args(["tui", "--continue"]);
    let mut first = Terminal::spawn(command);
    wait_for(&mut first, "Choose project environment", false);
    let run = home
        .path()
        .join(".oven")
        .join(RUNTIME_DIR)
        .join("server.lock");
    assert!(!run.exists());
    first.write(b"3\r").unwrap();
    wait_for(&mut first, "Type trust", false);
    first.write(b"\r").unwrap();
    wait_for(&mut first, "Cancelled", false);
    assert!(exited_successfully(first));
    assert!(!run.exists());
    let mut retry = open(home.path());
    wait_for(&mut retry, "Choose project environment", false);
    retry.write(b"\r").unwrap();
    assert!(exited_successfully(retry));
    assert!(!run.exists());
}

#[test]
fn settings_can_change_and_revoke_a_choice_without_opening_a_session() {
    let home = tempdir::TempDir::new("oven-choice").unwrap();
    let manage = |action: &str| {
        let mut command = terminal::command(home.path());
        command.args(["environment", action]);
        Terminal::spawn(command)
    };
    let mut set = manage("set");
    wait_for(&mut set, "Choose project environment", false);
    set.write(b"2\r").unwrap();
    wait_for(&mut set, "Saved Read Only", false);
    assert!(exited_successfully(set));
    let query = std::process::Command::new(env!("CARGO_BIN_EXE_oven"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env_remove("OVEN_SESSION")
        .env_remove("OVEN_API_KEY")
        .env_remove("OVEN_BASE_URL")
        .env_remove("OVEN_MODEL")
        .args(["-Q", "/permissions"])
        .output()
        .unwrap();
    assert!(query.status.success());
    let report = String::from_utf8_lossy(&query.stdout);
    assert!(
        report.starts_with("Permissions ReadOnly") || report.starts_with("Permissions Read Only"),
        "{report}"
    );
    let mut forget = manage("forget");
    wait_for(&mut forget, "Forget the choice", false);
    forget.write(b"y\r").unwrap();
    wait_for(&mut forget, "Choice removed", false);
    assert!(exited_successfully(forget));
    let mut retry = open(home.path());
    wait_for(&mut retry, "Choose project environment", false);
    retry.write(b"\r").unwrap();
    assert!(exited_successfully(retry));
    assert!(
        !home
            .path()
            .join(".oven")
            .join(RUNTIME_DIR)
            .join("server.lock")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn insecure_user_storage_only_offers_temporary_read_only() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let home = tempdir::TempDir::new("oven-permissions").unwrap();
    let oven = home.path().join(".oven");
    fs::create_dir(&oven).unwrap();
    fs::set_permissions(&oven, fs::Permissions::from_mode(0o775)).unwrap();
    let mut first = open(home.path());
    wait_for(&mut first, "Open Read Only this time", false);
    first.write(b"\r").unwrap();
    assert!(exited_successfully(first));
    assert_eq!(
        fs::metadata(&oven).unwrap().permissions().mode() & 0o777,
        0o775
    );
    assert!(!oven.join("project-trust-v1").exists());
    assert!(!oven.join(RUNTIME_DIR).join("server.lock").exists());
    let mut retry = open(home.path());
    wait_for(&mut retry, "Open Read Only this time", false);
    retry.write(b"y\r").unwrap();
    retry
        .wait("restricted session", None, |screen| {
            screen.contains("enter send") && screen.contains("Read Only")
        })
        .unwrap();
    assert!(!oven.join("project-trust-v1").exists());
    drop(retry);
    wait_for_shutdown(home.path());
}

#[test]
fn an_old_ptc_prompt_cannot_reverse_another_terminals_revoke() {
    let home = tempdir::TempDir::new("oven-ptc-approval").unwrap();
    let choose = |value: &str| {
        let mut command = terminal::command(home.path());
        command.args(["ptc", value]);
        Terminal::spawn(command)
    };
    let mut old = choose("process");
    wait_for(&mut old, "ENABLE PTC PROCESS", false);
    let mut current = choose("process");
    wait_for(&mut current, "ENABLE PTC PROCESS", false);
    current.write(b"ENABLE PTC PROCESS\r").unwrap();
    wait_for(&mut current, "PTC preference = process", false);
    assert!(exited_successfully(current));
    // Even a non-prompting command needs the initial ConPTY cursor reply.
    let mut revoke = choose("auto");
    wait_for(&mut revoke, "PTC preference = auto", false);
    assert!(exited_successfully(revoke));
    old.write(b"ENABLE PTC PROCESS\r").unwrap();
    wait_for(&mut old, "configuration changed", false);
    assert!(!exited_successfully(old));
    let saved = std::fs::read_to_string(home.path().join(".oven/config.toml")).unwrap();
    assert!(saved.contains("isolation = \"auto\""));
}
