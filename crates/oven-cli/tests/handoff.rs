//! Exercise both terminal frontends through native PTYs, including ConPTY.
#[path = "support/terminal.rs"]
mod terminal;
use std::path::Path;
use terminal::{Terminal, wait_for_shutdown};

fn open(home: &Path) -> Terminal {
    let mut command = terminal::command(home);
    command.args(["--session", "handoff"]);
    command.env("OVEN_API_KEY", "fixture");
    command.env("OVEN_BASE_URL", "http://127.0.0.1:1");
    Terminal::spawn(command)
}

fn wait_for(terminal: &mut Terminal, text: &str, type_probe: bool) {
    terminal
        .wait(text, type_probe.then_some(text), |screen| {
            screen.contains(text)
        })
        .unwrap();
}

#[test]
fn losing_the_controller_promotes_the_waiting_terminal() {
    let home = tempdir::TempDir::new("oven-pty").unwrap();
    let sessions = home.path().join(".oven/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("handoff.jsonl"), "").unwrap();
    let mut first = open(home.path());
    wait_for(&mut first, "firstdraft", true);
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
