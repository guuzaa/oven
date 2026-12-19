//! Exercise both terminal frontends through native PTYs, including ConPTY.
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{Read, Write},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

enum Output {
    CursorQuery,
    Screen(String),
}

struct Terminal {
    child: Box<dyn Child + Send + Sync>,
    input: Box<dyn Write + Send>,
    screens: mpsc::Receiver<Output>,
    _master: Box<dyn MasterPty + Send>,
}

impl Terminal {
    fn open(home: &Path) -> Self {
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_oven"));
        command.args(["--session", "handoff"]);
        command.cwd(home);
        command.env("HOME", home);
        command.env("USERPROFILE", home);
        command.env("TERM", "xterm-256color");
        command.env("OVEN_API_KEY", "fixture");
        command.env("OVEN_BASE_URL", "http://127.0.0.1:1");
        command.env_remove("OVEN_SESSION");
        let size = PtySize {
            rows: 32,
            cols: 100,
            ..Default::default()
        };
        let pair = portable_pty::native_pty_system().openpty(size).unwrap();
        let reader = pair.master.try_clone_reader().unwrap();
        let input = pair.master.take_writer().unwrap();
        let child = pair.slave.spawn_command(command).unwrap();
        let (tx, screens) = mpsc::channel();
        std::thread::spawn(move || read_terminal(reader, size, tx));
        Self {
            child,
            input,
            screens,
            _master: pair.master,
        }
    }

    fn wait_for(&mut self, text: &str, type_probe: bool) {
        let end = Instant::now() + Duration::from_secs(15);
        let mut last = String::new();
        while Instant::now() < end {
            match self.screens.recv_timeout(Duration::from_millis(100)) {
                Ok(Output::CursorQuery) => {
                    self.input.write_all(b"\x1b[1;1R").unwrap();
                    self.input.flush().unwrap();
                }
                Ok(Output::Screen(screen)) if screen.contains(text) => return,
                Ok(Output::Screen(screen)) => last = screen,
                Err(mpsc::RecvTimeoutError::Timeout) if type_probe && !last.is_empty() => {
                    self.input.write_all(text.as_bytes()).unwrap();
                    self.input.flush().unwrap();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
        panic!(
            "missing {text}, process state {:?}, last screen {last}",
            self.child.try_wait()
        );
    }
}

fn read_terminal(mut reader: impl Read, size: PtySize, tx: mpsc::Sender<Output>) {
    let mut parser = vt100::Parser::new(size.rows, size.cols, 0);
    let mut bytes = [0; 8192];
    // ConPTY requests the initial position before it paints anything.
    // A query may be split across two pipe reads.
    let mut query = [0u8; 4];
    while let Ok(n) = reader.read(&mut bytes) {
        if n == 0 {
            break;
        }
        for byte in &bytes[..n] {
            query.rotate_left(1);
            query[3] = *byte;
            if query == *b"\x1b[6n" && tx.send(Output::CursorQuery).is_err() {
                return;
            }
        }
        parser.process(&bytes[..n]);
        if tx.send(Output::Screen(parser.screen().contents())).is_err() {
            break;
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn losing_the_controller_promotes_the_waiting_terminal() {
    let home = tempdir::TempDir::new("oven-pty").unwrap();
    let sessions = home.path().join(".oven/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("handoff.jsonl"), "").unwrap();
    let mut first = Terminal::open(home.path());
    first.wait_for("firstdraft", true);
    let mut second = Terminal::open(home.path());
    second.wait_for("Read-only", false);
    drop(first);
    second.wait_for("promoted", true);
    let mut returning = Terminal::open(home.path());
    returning.wait_for("Read-only", false);
    drop(returning);
    drop(second);
    let until = Instant::now() + Duration::from_secs(5);
    while home.path().join(".oven/run/pid").exists() {
        assert!(Instant::now() < until, "idle server still present");
        std::thread::sleep(Duration::from_millis(10));
    }
}
