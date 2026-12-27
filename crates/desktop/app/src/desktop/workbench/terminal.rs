use super::*;
use crate::ui::{Theme, bar, column};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use tokio::sync::mpsc;

#[cfg(windows)]
mod windows_shell;

const ROW_HEIGHT: f32 = 18.;
const SCROLL_PIXELS_PER_ROW: f32 = 12.;

struct Shell {
    master: Box<dyn MasterPty + Send>,
    input: mpsc::Sender<Vec<u8>>,
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl Drop for Shell {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Reap once. Keep the process handle until shutdown to avoid signaling a reused PID.
            std::thread::spawn(move || {
                if matches!(child.try_wait(), Ok(None)) {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            });
        }
    }
}

fn spawn(root: &std::path::Path, output: mpsc::Sender<Vec<u8>>) -> anyhow::Result<Shell> {
    #[cfg(windows)]
    let mut command = windows_shell::command(root)?;
    #[cfg(not(windows))]
    let mut command = {
        let mut command = CommandBuilder::new_default_prog();
        command.cwd(root);
        command
    };
    command.env("TERM", "xterm-256color");
    run(command, output)
}
fn run(command: CommandBuilder, output: mpsc::Sender<Vec<u8>>) -> anyhow::Result<Shell> {
    let pair = portable_pty::native_pty_system().openpty(PtySize::default())?;
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let (input, mut rx) = mpsc::channel::<Vec<u8>>(128);
    std::thread::spawn(move || {
        while let Some(bytes) = rx.blocking_recv() {
            if writer.write_all(&bytes).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        let mut chunk = [0; 8192];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 || output.blocking_send(chunk[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    Ok(Shell {
        master: pair.master,
        input,
        child: Some(child),
    })
}

#[cfg(windows)]
struct CursorReport(Option<mpsc::WeakSender<Vec<u8>>>);

#[cfg(windows)]
impl vt100::Callbacks for CursorReport {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        i2: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        // ConPTY waits for a cursor position report before it displays the first prompt.
        if (i1, i2, command) == (None, None, 'n')
            && matches!(params, &[&[6]])
            && let Some(input) = self.0.as_ref().and_then(mpsc::WeakSender::upgrade)
        {
            let (row, col) = screen.cursor_position();
            let reply = format!("\x1b[{};{}R", row + 1, (col + 1).min(screen.size().1));
            let _ = input.try_send(reply.into_bytes());
        }
    }
}

#[cfg(not(windows))]
type CursorReport = ();

fn parser(_input: Option<&mpsc::Sender<Vec<u8>>>) -> vt100::Parser<CursorReport> {
    #[cfg(windows)]
    let callbacks = CursorReport(_input.map(mpsc::Sender::downgrade));
    #[cfg(not(windows))]
    let callbacks = ();
    vt100::Parser::new_with_callbacks(24, 80, 4096, callbacks)
}

pub(in crate::desktop) struct Terminal {
    pub focus: FocusHandle,
    owner: WeakEntity<Desktop>,
    root: PathBuf,
    parser: vt100::Parser<CursorReport>,
    shell: Option<Shell>,
    error: Option<Caption>,
    exited: bool,
    reader: Option<Task<()>>,
}

fn encode(k: &Keystroke, application: bool) -> Option<Vec<u8>> {
    let key = k.key.as_str();
    if k.modifiers.platform || (k.modifiers.control && key == "tab") {
        return None;
    }
    if k.modifiers.control && key.len() == 1 {
        return Some(vec![key.as_bytes()[0].to_ascii_uppercase() & 31]);
    }
    let control = match key {
        "enter" => "\r",
        "escape" => "\x1b",
        "tab" => "\t",
        "space" => " ",
        "backspace" => "\x7f",
        "delete" => "\x1b[3~",
        "home" => "\x1b[H",
        "end" => "\x1b[F",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "up" | "down" | "right" | "left" => {
            let dir = match key {
                "up" => b'A',
                "down" => b'B',
                "right" => b'C',
                _ => b'D',
            };
            return Some(vec![27, if application { b'O' } else { b'[' }, dir]);
        }
        _ => k
            .key_char
            .as_deref()
            .or_else(|| (key.chars().count() == 1).then_some(key))?,
    };
    Some(control.as_bytes().to_vec())
}

impl Terminal {
    pub(in crate::desktop) fn start(root: PathBuf, cx: &mut Context<Desktop>) -> Entity<Self> {
        let owner = cx.weak_entity();
        cx.new(|cx| {
            let mut terminal = Self {
                owner,
                focus: cx.focus_handle(),
                root,
                parser: parser(None),
                shell: None,
                error: None,
                exited: false,
                reader: None,
            };
            terminal.launch(cx);
            terminal
        })
    }
    fn launch(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.exited = false;
        let root = self.root.clone();
        let (tx, mut rx) = mpsc::channel(32);
        let start = cx.background_spawn(async move { spawn(&root, tx) });
        self.reader = Some(cx.spawn(async move |view, cx| {
            let shell = start.await;
            if view
                .update(cx, |s, cx| {
                    match shell {
                        Ok(shell) => {
                            s.parser = parser(Some(&shell.input));
                            s.shell = Some(shell);
                        }
                        Err(e) => {
                            s.error = Some(crate::i18n::error::describe(Key::TerminalFailed, e))
                        }
                    }
                    cx.notify()
                })
                .is_err()
            {
                return;
            }
            while let Some(bytes) = rx.recv().await {
                if view
                    .update(cx, |s, cx| {
                        s.receive(&bytes, &mut rx);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;
            }
            let _ = view.update(cx, |s, cx| {
                s.shell = None;
                s.exited = true;
                cx.notify()
            });
        }));
    }
    fn receive(&mut self, bytes: &[u8], rx: &mut mpsc::Receiver<Vec<u8>>) {
        self.parser.process(bytes);
        for _ in 0..15 {
            let Ok(bytes) = rx.try_recv() else { break };
            self.parser.process(&bytes);
        }
    }
    fn input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.parser.screen_mut().set_scrollback(0);
        if let Some(shell) = &self.shell {
            self.error = shell.input.try_send(bytes).err().map(|e| match e {
                mpsc::error::TrySendError::Full(_) => Key::TerminalBusy.into(),
                mpsc::error::TrySendError::Closed(_) => Key::TerminalClosed.into(),
            });
        }
        cx.notify()
    }
    fn resize(&mut self, size: Size<Pixels>, cx: &mut Context<Self>) {
        let rows = (f32::from(size.height) / ROW_HEIGHT).clamp(2., 180.) as u16;
        let cols = (f32::from(size.width) / 7.9).clamp(10., 400.) as u16;
        if let Some(shell) = &self.shell
            && self.parser.screen().size() != (rows, cols)
        {
            let _ = shell.master.resize(PtySize {
                rows,
                cols,
                ..Default::default()
            });
            self.parser.screen_mut().set_size(rows, cols);
            cx.notify();
        }
    }
}

fn terminal_row(
    screen: &vt100::Screen,
    r: u16,
    cols: u16,
    cursor: (u16, u16),
    show: bool,
    t: Theme,
) -> Div {
    let mut line = String::new();
    let mut spans = vec![];
    for col in 0..cols {
        let Some(cell) = screen.cell(r, col) else {
            continue;
        };
        if cell.is_wide_continuation() {
            continue;
        }
        let start = line.len();
        if cell.contents().is_empty() {
            line.push(' ')
        } else {
            line.push_str(cell.contents())
        }
        let inverse = cell.inverse() ^ (show && cursor == (r, col));
        let color = match cell.fgcolor() {
            vt100::Color::Idx(1 | 9) => Some(t.bad),
            vt100::Color::Idx(2 | 10) => Some(t.good),
            vt100::Color::Idx(4 | 6 | 12 | 14) => Some(t.accent),
            vt100::Color::Rgb(r, g, b) => Some(u32::from_be_bytes([0, r, g, b])),
            _ => None,
        };
        if inverse || cell.bold() || color.is_some() {
            spans.push((
                start..line.len(),
                HighlightStyle {
                    background_color: inverse.then(|| rgb(t.ink).into()),
                    color: if inverse {
                        Some(rgb(t.page).into())
                    } else {
                        color.map(|c| rgb(c).into())
                    },
                    font_weight: cell.bold().then_some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
    }
    div()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(StyledText::new(line).with_highlights(spans))
}
impl Render for Terminal {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::ui::current_theme(w, cx);
        let lang = *cx.global::<Locale>();
        let screen = self.parser.screen_mut();
        let back = screen.scrollback();
        // vt100 exposes the available history only by clamping a requested offset.
        screen.set_scrollback(usize::MAX);
        let history = screen.scrollback();
        screen.set_scrollback(back);
        let (rows, cols) = screen.size();
        let view = cx.weak_entity();
        let cursor = screen.cursor_position();
        let show = self.focus.is_focused(w) && !screen.hide_cursor() && screen.scrollback() == 0;
        let body = column()
            .id("shell-screen")
            .flex_1()
            .relative()
            .overflow_hidden()
            .font_family(if cfg!(windows) {
                "Consolas"
            } else if cfg!(target_os = "macos") {
                "Menlo"
            } else {
                "monospace"
            })
            .text_size(px(13.))
            .line_height(px(ROW_HEIGHT))
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.focus.focus(w, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if let Some(bytes) = encode(&e.keystroke, s.parser.screen().application_cursor()) {
                    s.input(bytes, cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|s, _: &commands::Paste, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    let bytes = if s.parser.screen().bracketed_paste() {
                        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
                    } else {
                        text
                    };
                    s.input(bytes.into_bytes(), cx);
                }
            }))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let delta = f32::from(e.delta.pixel_delta(px(ROW_HEIGHT)).y);
                let next = s
                    .parser
                    .screen()
                    .scrollback()
                    .saturating_add_signed((delta / SCROLL_PIXELS_PER_ROW).round() as isize);
                s.parser.screen_mut().set_scrollback(next);
                cx.notify();
                cx.stop_propagation();
            }))
            .children((0..rows).map(|r| terminal_row(screen, r, cols, cursor, show, t)))
            .child(
                canvas(
                    move |bounds, w, _| {
                        crate::ui::Scrollbar::new(
                            "terminal".into(),
                            bounds,
                            px(ROW_HEIGHT * history.saturating_sub(back) as f32),
                            px(ROW_HEIGHT * history as f32),
                            w,
                        )
                    },
                    move |bounds, scrollbar, w, cx| {
                        let terminal = view.clone();
                        let rows_per_line = ROW_HEIGHT / SCROLL_PIXELS_PER_ROW;
                        scrollbar.paint(
                            w,
                            cx,
                            px(ROW_HEIGHT * rows_per_line),
                            move |fraction, cx| {
                                let back = ((1. - fraction) * history as f32).round() as usize;
                                let _ = terminal
                                    .update(cx, |s, _| s.parser.screen_mut().set_scrollback(back));
                            },
                        );
                        w.defer(cx, move |_, cx| {
                            let _ = view.update(cx, |s, cx| s.resize(bounds.size, cx));
                        });
                    },
                )
                .absolute()
                .inset_0(),
            );
        column()
            .flex_1()
            .p_3()
            .child(body)
            .when_some(self.error.as_ref(), |b, e| {
                b.child(crate::desktop::view::inline_error(
                    t,
                    lang,
                    e,
                    self.owner.clone(),
                ))
            })
            .child(
                bar()
                    .when(self.exited, |b| {
                        b.when(self.error.is_none(), |b| {
                            b.child(t.muted(lang.get(Key::ShellExited)))
                        })
                        .child(
                            t.button("restart-shell", lang.get(Key::RestartShell), false)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.launch(cx);
                                    s.focus.focus(w, cx);
                                    cx.notify()
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        t.button("copy-screen", lang.get(Key::Copy), false)
                            .on_click(cx.listener(|s, _, _, cx| {
                                let text = s.parser.screen().contents();
                                let _ = s.owner.update(cx, |app, cx| app.copy_text(text, cx));
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Keystroke, encode};

    #[cfg(windows)]
    #[test]
    fn cursor_report_handles_split_queries_at_the_requested_position() {
        let (input, mut replies) = super::mpsc::channel(4);
        let mut parser = super::parser(Some(&input));
        parser.process(b"\x1b[5n\x1b[?6n\x1b[6");
        assert!(replies.try_recv().is_err());
        parser.process(b"n\x1b[3;12H\x1b[6nmore");
        assert_eq!(replies.try_recv().unwrap(), b"\x1b[1;1R");
        assert_eq!(replies.try_recv().unwrap(), b"\x1b[3;12R");
        assert!(replies.try_recv().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_shell_executes_commands_in_canonical_workspace() {
        let workspace = tempfile::Builder::new()
            .prefix("oven workspace ")
            .tempdir()
            .unwrap();
        std::fs::write(workspace.path().join("marker.txt"), "oven-ready 中文\r\n").unwrap();
        assert_shell_reply(
            workspace.path().canonicalize().unwrap(),
            b"type marker.txt\r",
            "oven-ready 中文",
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires WSL and OVEN_TEST_WSL_DISTRO naming an installed distribution"]
    fn wsl_shell_starts_in_linux_workspace() {
        let distro = std::env::var("OVEN_TEST_WSL_DISTRO").unwrap();
        let root = format!(r"\\?\UNC\wsl.localhost\{distro}\tmp");
        assert_shell_reply(root.into(), b"printf 'oven:%s\\n' \"$PWD\"\r", "oven:/tmp");
    }

    #[cfg(windows)]
    fn assert_shell_reply(root: std::path::PathBuf, input: &'static [u8], expected: &'static str) {
        // Keep the timeout independent of ConPTY cleanup, which can block on a missing reply.
        let (done, result) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let (tx, mut rx) = super::mpsc::channel(32);
            let shell = super::spawn(&root, tx).unwrap();
            let mut parser = super::parser(Some(&shell.input));
            let mut sent = false;
            while let Some(chunk) = rx.blocking_recv() {
                parser.process(&chunk);
                let contents = parser.screen().contents();
                if !sent && !contents.trim().is_empty() {
                    shell.input.try_send(input.to_vec()).unwrap();
                    sent = true;
                }
                if sent && contents.contains(expected) {
                    drop(shell);
                    done.send(()).unwrap();
                    return;
                }
            }
            panic!("shell exited before replying");
        });
        result
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("Windows shell did not respond");
        worker.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn interactive_shell_round_trip() {
        let mut cmd = super::CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "read value && printf 'got:%s' \"$value\""]);
        let (tx, mut rx) = super::mpsc::channel(8);
        let shell = super::run(cmd, tx).unwrap();
        shell.input.try_send(b"oven\r".to_vec()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        let mut bytes = vec![];
        while std::time::Instant::now() < deadline {
            if let Ok(chunk) = rx.try_recv() {
                bytes.extend(chunk);
                if String::from_utf8_lossy(&bytes).contains("got:oven") {
                    return;
                }
            } else {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        panic!("no PTY reply: {bytes:?}");
    }
    #[test]
    fn terminal_input_preserves_control_keys_and_unicode() {
        let mut k = Keystroke {
            key: "up".into(),
            ..Default::default()
        };
        assert_eq!(encode(&k, true).unwrap(), b"\x1bOA");
        k.key = "c".into();
        k.modifiers.control = true;
        assert_eq!(encode(&k, false).unwrap(), vec![3]);
        k.modifiers.control = false;
        k.key_char = Some("文".into());
        assert_eq!(encode(&k, false).unwrap(), "文".as_bytes());
    }
}
