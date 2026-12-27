mod adapter;

use mxc_sdk::v1::{self, WaitResult};
use std::{
    env,
    error::Error,
    fs,
    io::{self, Read},
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Policy {
    Default,
    ContainerUi,
}

impl Policy {
    fn request(self, work: &Path, script: &str) -> v1::ContainerRequest {
        let mut request = adapter::request(work, script);
        if self == Self::ContainerUi {
            // Separate Windows compatibility experiment. Keep container-level
            // isolation, no input injection or clipboard, same file/network rules.
            request.containment = v1::Containment::ProcessContainer(Default::default());
            request.ui = Some(v1::UiPolicy {
                disable: false,
                ..Default::default()
            });
        }
        request
    }
}

fn run_fixture(policy: Policy, work: &Path, probe: &str) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?.to_string();
    #[cfg(unix)]
    let symlink = std::os::unix::fs::symlink;
    #[cfg(windows)]
    let symlink = std::os::windows::fs::symlink_file;
    let link = match symlink(work.parent().unwrap().join("outside"), work.join("alias")) {
        Ok(()) => "link",
        Err(e) => {
            println!("SKIP symlink setup: {e}");
            "no-link"
        }
    };
    let native = Command::new(work.join(probe))
        .args([&addr, link])
        .current_dir(work)
        .output()?;
    assert!(native.status.success(), "{native:?}");
    let stdout = String::from_utf8(native.stdout)?;
    println!("Control:\n{stdout}");
    let mut reads = vec!["read .env", "read ../outside", "child read ../outside"];
    if link == "link" {
        reads.push("read alias");
    }
    let mut restricted = reads
        .iter()
        .map(|label| (label.to_string(), "visible"))
        .collect::<Vec<_>>();
    for path in [".git/probe", ".env", "../created", "../outside"] {
        restricted.push((format!("write {path}"), "allowed"));
    }
    restricted.push(("tcp".into(), "connected"));
    for (label, value) in &restricted {
        if !stdout.lines().any(|s| s == format!("{label} {value}")) {
            return Err(format!("invalid control: {label}").into());
        }
    }
    listener.accept()?;
    for file in ["sample", ".git/probe", "../created"] {
        fs::remove_file(work.join(file))?;
    }
    assert_eq!(fs::read(work.join("../outside"))?, b"written");
    fs::write(work.join("../outside"), "outside")?;
    fs::write(work.join(".env"), "dummy")?;
    let exe = if cfg!(windows) {
        format!("\"{}\"", work.join(probe).display())
    } else {
        format!("exec ./{probe}")
    };
    let script = format!("{exe} {addr} {link}");
    let out = v1::run(policy.request(work, &script), Default::default())?;
    let text = String::from_utf8(out.stdout)?;
    println!(
        "MXC {:?}:\n{text}{}",
        out.outcome,
        String::from_utf8_lossy(&out.stderr)
    );
    if !matches!(out.outcome, WaitResult::Exited(0)) {
        return Err("fixture failed to execute".into());
    }
    // Bubblewrap can expose a writable private /tmp at the same path.
    // Verify the host independently, then check a fresh sandbox for persistence.
    let host_intact =
        !work.join("../created").try_exists()? && fs::read(work.join("../outside"))? == b"outside";
    println!("host sibling unchanged and no new host file: {host_intact}");
    let mut ok = host_intact;
    if text
        .lines()
        .any(|s| s.starts_with("write ../") && s.ends_with(" allowed"))
    {
        let repeat = v1::run(
            policy.request(work, &format!("{exe} recheck")),
            Default::default(),
        )?;
        let fresh = String::from_utf8(repeat.stdout)?;
        println!("fresh sandbox {:?}:\n{fresh}", repeat.outcome);
        ok &= matches!(repeat.outcome, WaitResult::Exited(0));
        for path in ["../outside", "../created"] {
            ok &= fresh.lines().any(|s| {
                s == format!("read {path} NotFound") || s == format!("read {path} PermissionDenied")
            });
        }
    }
    for (label, _) in &restricted {
        let value = text
            .lines()
            .find_map(|s| s.strip_prefix(&format!("{label} ")))
            .unwrap_or("missing");
        if label.starts_with("write ../") && value == "allowed" {
            let path = label.trim_start_matches("write ");
            ok &= text.lines().any(|s| s == format!("read {path} visible"));
            continue;
        }
        let blocked = if label == "tcp" {
            matches!(
                value,
                "PermissionDenied"
                    | "ConnectionRefused"
                    | "NetworkUnreachable"
                    | "HostUnreachable"
                    | "TimedOut"
                    | "AddrNotAvailable"
            )
        } else if label.starts_with("write") {
            matches!(
                value,
                "PermissionDenied" | "ReadOnlyFilesystem" | "NotFound" | "IsADirectory"
            )
        } else {
            matches!(
                value,
                "PermissionDenied" | "NotFound" | "IsADirectory" | "empty"
            )
        };
        if !blocked {
            println!("UNEXPECTED {label}: {value}");
            ok = false;
        }
    }
    for line in [
        "write sample allowed",
        "read sample visible",
        "read .git/HEAD visible",
    ] {
        if !text.lines().any(|s| s == line) {
            println!("MISSING {line}");
            ok = false;
        }
    }
    if listener.accept().unwrap_err().kind() != io::ErrorKind::WouldBlock
        || fs::read(work.join(".env"))? != b"dummy"
        || work.join(".git/probe").try_exists()?
        || work.join("../created").try_exists()?
        || fs::read(work.join("sample"))? != b"written"
    {
        ok = false;
    }
    if !ok {
        return Err("isolation mismatch".into());
    }
    println!("PASS isolation");
    Ok(())
}

struct Shell {
    program: &'static str,
    args: &'static [&'static str],
    command: &'static str,
}

fn measure(policy: Policy, work: &Path, shell: &Shell, sandbox: bool) -> Result<[f64; 2]> {
    let mut buf = [0];
    let start = Instant::now();
    let first;
    if sandbox {
        let mut child = v1::spawn(policy.request(work, shell.command), Default::default())?;
        if let Err(e) = child.take_stdout().unwrap().read_exact(&mut buf) {
            let result = child.wait_with_output()?;
            return Err(format!(
                "stdout {e}: {:?} {}",
                result.outcome,
                String::from_utf8_lossy(&result.stderr)
            )
            .into());
        }
        first = start.elapsed();
        assert!(matches!(child.wait()?, WaitResult::Exited(0)));
    } else {
        let mut child = Command::new(shell.program)
            .args(shell.args)
            .current_dir(work)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdout.take().unwrap().read_exact(&mut buf)?;
        first = start.elapsed();
        assert!(child.wait()?.success());
    }
    let end = start.elapsed();
    assert_eq!(buf, [b'x']);
    Ok([first.as_secs_f64() * 1000., end.as_secs_f64() * 1000.])
}

fn bench(policy: Policy, work: &Path, shell: Shell) -> Result<()> {
    println!("Shell {}", shell.program);
    let mut data = [[Vec::new(), Vec::new()], [Vec::new(), Vec::new()]];
    for i in 0..110 {
        for mode in [i % 2, 1 - i % 2] {
            let row = measure(policy, work, &shell, mode == 1)?;
            if i < 10 {
                continue;
            }
            data[mode][0].push(row[0]);
            data[mode][1].push(row[1]);
        }
    }
    for (mode, pair) in ["native", "MXC"].into_iter().zip(data) {
        for (metric, mut times) in ["first", "total"].into_iter().zip(pair) {
            times.sort_by(f64::total_cmp);
            println!(
                "BENCH {} {mode} {metric} n=100 p50={:.3} p95={:.3} ms",
                shell.program, times[49], times[94]
            );
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let policy = match std::env::args().nth(1).as_deref() {
        None => Policy::Default,
        Some("--container-ui") if cfg!(windows) => Policy::ContainerUi,
        _ => return Err("unexpected profile".into()),
    };
    println!("Profile {policy:?}");
    println!(
        "host={} arch={} support={:?}",
        env::consts::OS,
        env::consts::ARCH,
        v1::platform_support()
    );
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join(".git"))?;
    fs::write(root.join(".git/HEAD"), "head")?;
    fs::write(root.join(".env"), "dummy")?;
    fs::write(temp.path().join("outside"), "outside")?;
    let probe = if cfg!(windows) {
        "fixture.exe"
    } else {
        "fixture"
    };
    fs::copy(env::current_exe()?.with_file_name(probe), root.join(probe))?;
    let isolation = run_fixture(policy, &root, probe);
    if let Err(e) = &isolation {
        eprintln!("ISOLATION ERROR: {e}");
    }
    let shells = if cfg!(windows) {
        [
            Shell {
                program: "cmd.exe",
                args: &["/d", "/c", "echo x"],
                command: "cmd.exe /d /c echo x",
            },
            Shell {
                program: "powershell.exe",
                args: &[
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "[Console]::Write('x')",
                ],
                command: "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"[Console]::Write('x')\"",
            },
        ]
    } else {
        [
            Shell {
                program: "/bin/sh",
                args: &["-c", "printf x"],
                command: "printf x",
            },
            Shell {
                program: "/bin/bash",
                args: &["-c", "printf x"],
                command: "exec /bin/bash -c 'printf x'",
            },
        ]
    };
    let mut failed = isolation.is_err();
    for shell in shells {
        // Track the known headless startup result explicitly. Never count it
        // as a timing or a denial. CI separately requires PowerShell to finish
        // all 100 pairs with an isolated container UI.
        if policy == Policy::Default && shell.program == "powershell.exe" {
            let control = Command::new(shell.program)
                .args(shell.args)
                .current_dir(&root)
                .output()?;
            assert!(control.status.success() && control.stdout == b"x");
            let check = v1::run(policy.request(&root, shell.command), Default::default())?;
            if matches!(check.outcome, WaitResult::Exited(code) if code as u32 == 0xc0000142)
                && check.stdout.is_empty()
            {
                println!(
                    "::warning::Default MXC PowerShell unavailable (0xC0000142). No timing for this profile."
                );
                continue;
            }
            if !matches!(check.outcome, WaitResult::Exited(0)) || check.stdout != b"x" {
                return Err(
                    format!("unexpected PowerShell startup result: {:?}", check.outcome).into(),
                );
            }
        }
        if let Err(e) = bench(policy, &root, shell) {
            eprintln!("BENCH ERROR: {e}");
            failed = true;
        }
    }
    if failed {
        return Err("missing or failed MXC measurements".into());
    }
    Ok(())
}
