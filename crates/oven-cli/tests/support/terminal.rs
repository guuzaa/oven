//! Exercise both terminal frontends through native PTYs, including ConPTY.
use oven_client::wire::RUNTIME_DIR;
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

pub struct Terminal {
    last: String,
    pub child: Box<dyn Child + Send + Sync>,
    input: Box<dyn Write + Send>,
    screens: mpsc::Receiver<Output>,
    _master: Box<dyn MasterPty + Send>,
}

pub fn command(home: &Path) -> CommandBuilder {
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_oven"));
    command.cwd(home);
    command.env("HOME", home);
    command.env("USERPROFILE", home);
    command.env("TERM", "xterm-256color");
    command.env("NO_PROXY", "127.0.0.1");
    command.env("no_proxy", "127.0.0.1");
    for name in [
        "OVEN_API_KEY",
        "OVEN_BASE_URL",
        "OVEN_MODEL",
        "OVEN_SESSION",
        "OVEN_NO_PLUGINS",
    ] {
        command.env_remove(name);
    }
    command
}

impl Terminal {
    pub fn spawn(command: CommandBuilder) -> Self {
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
            last: String::new(),
            child,
            input,
            screens,
            _master: pair.master,
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> anyhow::Result<()> {
        self.input.write_all(bytes)?;
        self.input.flush()?;
        Ok(())
    }

    pub fn choose_restricted(&mut self) -> anyhow::Result<()> {
        self.wait("project environment", None, |screen| {
            screen.contains("Choose project environment")
                && (screen.contains("1  Sandbox") || screen.contains("1  Limited"))
        })?;
        self.write(b"1\r")
    }

    pub fn wait(
        &mut self,
        label: &str,
        probe: Option<&str>,
        ready: impl Fn(&str) -> bool,
    ) -> anyhow::Result<()> {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if ready(&self.last) {
                return Ok(());
            }
            match self.screens.recv_timeout(Duration::from_millis(100)) {
                Ok(Output::CursorQuery) => self.write(b"\x1b[1;1R")?,
                Ok(Output::Screen(screen)) => self.last = screen,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(text) = probe
                        && !self.last.is_empty()
                    {
                        self.write(text.as_bytes())?;
                    }
                }
                Err(_) => break,
            }
        }
        anyhow::bail!(
            "waiting for {label:?}, process state {:?}, last screen:\n{}",
            self.child.try_wait(),
            self.last
        )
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
        // ConPTY can mark full-width borders as wrapped. Keep physical rows
        // separate so the composer can be read independently of its borders.
        let screen = parser
            .screen()
            .rows(0, size.cols)
            .collect::<Vec<_>>()
            .join("\n");
        if tx.send(Output::Screen(screen)).is_err() {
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

pub fn wait_for_shutdown(home: &Path) {
    let until = Instant::now() + Duration::from_secs(5);
    while home.join(".oven").join(RUNTIME_DIR).join("pid").exists() {
        assert!(Instant::now() < until, "idle server still present");
        std::thread::sleep(Duration::from_millis(10));
    }
}
