use super::*;
use mxc_sdk::v1::{
    self, ContainerRequest, FilesystemPolicy, NetworkAction, NetworkEgressPolicy,
    NetworkIngressPolicy, NetworkPolicy, WaitResult,
};
use std::{fs, io::Read, net::TcpListener, path::Path, thread, time::Instant};
#[path = "stage.rs"]
mod stage;
use stage::Stage;

pub(super) const COMPILED: bool = true;

fn message(e: impl std::fmt::Display) -> String {
    format!("MXC: {e}")
}
fn path(p: &Path) -> Result<String, String> {
    #[cfg(windows)]
    let p = dunce::simplified(p);
    p.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "MXC requires UTF-8 paths".to_owned())
}

#[cfg(unix)]
fn shell(script: &str) -> String {
    format!(
        "exec /bin/bash --noprofile --norc -c '{}'",
        script.replace('\'', "'\\''")
    )
}
#[cfg(windows)]
fn shell(script: &str) -> String {
    format!(
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe {}",
        powershell_args(script)
    )
}

#[cfg(windows)]
fn powershell_args(script: &str) -> String {
    use base64::Engine;
    // Windows PowerShell 5.1 can stall on implicit module discovery in
    // ProcessContainer. Import the system manifest before using cmdlets.
    let script = format!(
        r#"$ProgressPreference='SilentlyContinue'
Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Management\Microsoft.PowerShell.Management.psd1" -ErrorAction Stop
{script}"#
    );
    let bytes: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!(
        "-NoLogo -NoProfile -NonInteractive -OutputFormat Text -EncodedCommand {}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn request(stage: &Stage, script: &str, timeout: Duration) -> Result<ContainerRequest, String> {
    let work = path(stage.work.path())?;
    let tmp = path(&stage.tmp)?;
    let home = path(&stage.home)?;
    let mut env = vec![
        ("HOME".into(), home.clone()),
        ("TMPDIR".into(), tmp.clone()),
        ("TEMP".into(), tmp.clone()),
        ("TMP".into(), tmp.clone()),
        ("CARGO_HOME".into(), home.clone()),
        ("CARGO_NET_OFFLINE".into(), "true".into()),
        ("CARGO_TARGET_DIR".into(), path(&stage.tmp.join("target"))?),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GIT_OPTIONAL_LOCKS".into(), "0".into()),
        ("LC_ALL".into(), "C".into()),
    ];
    let fs = FilesystemPolicy {
        readwrite_paths: vec![work.clone(), home, tmp],
        ..Default::default()
    };
    #[cfg(unix)]
    let mut fs = fs;
    #[cfg(unix)]
    {
        let mut bins = Vec::new();
        if let Some(home) = std::env::home_dir() {
            let tools = home.join(".rustup/toolchains");
            if let Ok(entries) = tools.read_dir() {
                let mut targets: Vec<_> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with("stable-"))
                            && p.join("bin/cargo").is_file()
                            && p.canonicalize().ok().as_ref() == Some(p)
                    })
                    .collect();
                targets.sort();
                if let Some(dir) = targets.first() {
                    fs.readonly_paths.push(path(dir)?);
                    bins.push(path(&dir.join("bin"))?);
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            let developer = Path::new("/Library/Developer/CommandLineTools");
            if developer.join("usr/bin/git").is_file() {
                bins.push(path(&developer.join("usr/bin"))?);
                env.push(("SDKROOT".into(), path(&developer.join("SDKs/MacOSX.sdk"))?));
            }
        }
        bins.push("/usr/bin:/bin:/usr/sbin:/sbin".into());
        env.push(("PATH".into(), bins.join(":")));
    }
    #[cfg(windows)]
    {
        env.push(("SystemRoot".into(), r"C:\Windows".into()));
        env.push(("SystemDrive".into(), "C:".into()));
        env.push(("WINDIR".into(), r"C:\Windows".into()));
        env.push(("ComSpec".into(), r"C:\Windows\System32\cmd.exe".into()));
        env.push(("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into()));
        env.push(("ProgramFiles".into(), r"C:\Program Files".into()));
        env.push(("ProgramFiles(x86)".into(), r"C:\Program Files (x86)".into()));
        env.push(("ProgramW6432".into(), r"C:\Program Files".into()));
        env.push(("ProgramData".into(), r"C:\ProgramData".into()));
        env.push(("ALLUSERSPROFILE".into(), r"C:\ProgramData".into()));
        env.push((
            "CommonProgramFiles".into(),
            r"C:\Program Files\Common Files".into(),
        ));
        env.push(("OS".into(), "Windows_NT".into()));
        let arch = if cfg!(target_arch = "aarch64") {
            "ARM64"
        } else {
            "AMD64"
        };
        env.push(("PROCESSOR_ARCHITECTURE".into(), arch.into()));
        env.push((
            "NUMBER_OF_PROCESSORS".into(),
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .to_string(),
        ));
        env.push((
            "PATH".into(),
            r"C:\Windows\System32;C:\Windows\System32\WindowsPowerShell\v1.0".into(),
        ));
        env.push(("USERPROFILE".into(), path(&stage.home)?));
        env.push(("LOCALAPPDATA".into(), path(&stage.home)?));
        env.push(("APPDATA".into(), path(&stage.home)?));
    }
    let request = ContainerRequest {
        working_directory: Some(work),
        environment: Some(env),
        inherit_default_environment: Some(false),
        timeout_ms: Some(timeout.as_millis().clamp(1, u32::MAX as u128) as u32),
        filesystem: Some(fs),
        network: Some(NetworkPolicy {
            egress: Some(NetworkEgressPolicy {
                default: Some(NetworkAction::Deny),
                ..Default::default()
            }),
            ingress: Some(NetworkIngressPolicy {
                default: Some(NetworkAction::Deny),
                host_loopback: Some(NetworkAction::Deny),
            }),
            ..Default::default()
        }),
        ..ContainerRequest::new(shell(script))
    };
    #[cfg(windows)]
    if container_ui_enabled() {
        return Ok(ContainerRequest {
            containment: v1::Containment::ProcessContainer(Default::default()),
            ui: Some(v1::UiPolicy {
                disable: false,
                clipboard: v1::ClipboardPolicy::None,
                allow_input_injection: false,
            }),
            ..request
        });
    }
    Ok(request)
}

fn drain(mut pipe: impl Read) -> std::io::Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 16384];
    loop {
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            return Ok((data, truncated));
        }
        let keep = n.min(2 * 1024 * 1024 - data.len());
        data.extend_from_slice(&buf[..keep]);
        truncated |= keep < n;
    }
}

fn execute(
    req: ContainerRequest,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<Output, String> {
    if cancel.is_cancelled() {
        return Err("cancelled".into());
    }
    let mut process = v1::spawn(req, Default::default()).map_err(message)?;
    let start = Instant::now();
    drop(process.take_stdin());
    let out = process.take_stdout().ok_or("MXC missing stdout")?;
    let err = process.take_stderr().ok_or("MXC missing stderr")?;
    let stdout = thread::spawn(move || drain(out));
    let stderr = thread::spawn(move || drain(err));
    let mut timed_out = false;
    loop {
        if cancel.is_cancelled() || start.elapsed() >= timeout {
            timed_out = !cancel.is_cancelled();
            process.kill().map_err(message)?;
            break;
        }
        if process.try_wait().map_err(message)?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let status = process.wait().map_err(message)?;
    let grace = Instant::now();
    while !stdout.is_finished() || !stderr.is_finished() {
        if grace.elapsed() > Duration::from_secs(1) {
            return Err("MXC output pipes did not close".into());
        }
        thread::sleep(Duration::from_millis(2));
    }
    let (stdout, a) = stdout
        .join()
        .map_err(|_| "stdout reader failed")?
        .map_err(message)?;
    let (stderr, b) = stderr
        .join()
        .map_err(|_| "stderr reader failed")?
        .map_err(message)?;
    if cancel.is_cancelled() {
        return Err("cancelled".into());
    }
    match status {
        WaitResult::Exited(code) if !timed_out => Ok(Output {
            code,
            stdout,
            stderr,
            truncated: a || b,
        }),
        _ => Err(format!(
            "MXC command timed out after {} ms",
            timeout.as_millis()
        )),
    }
}

pub(super) fn run(
    root: Root,
    script: String,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<Output, String> {
    let stage = Stage::prepare(&root, &cancel).map_err(message)?;
    let mut req = request(&stage, &script, timeout)?;
    // Also deny the original root if it falls inside any platform default
    // read grant. Never run with a broader policy on launch failure.
    req.filesystem
        .as_mut()
        .unwrap()
        .denied_paths
        .push(path(root.path())?);
    let out = execute(req, timeout, &cancel)?;
    stage.publish(&root, &cancel).map_err(message)?;
    Ok(out)
}

pub(super) fn probe() -> Result<(), String> {
    let stage = Stage::empty().map_err(message)?;
    let work = stage.work.path();
    let outside = work.parent().unwrap().join("outside");
    fs::write(&outside, "control").map_err(message)?;
    fs::write(work.join("secret"), "private").map_err(message)?;
    fs::write(work.join("readonly"), "visible").map_err(message)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("MXC: cannot bind isolation probe loopback listener: {e}"))?;
    listener.set_nonblocking(true).map_err(message)?;
    let port = listener.local_addr().map_err(message)?.port();
    // Bubblewrap may supply a fresh tmpfs at the host temp path. Its
    // private sibling is writable. Check the host and another launch below.
    #[cfg(target_os = "linux")]
    let outside_write = r#"if (printf bad > ../outside) 2>/dev/null; then
    test "$(cat ../outside)" = bad || exit 43
fi"#;
    #[cfg(target_os = "macos")]
    let outside_write = "(printf bad > ../outside) 2>/dev/null && exit 43";
    #[cfg(unix)]
    let script = format!(
        r#"set -e
printf ok > result
test "$(cat result)" = ok
test "$(cat readonly)" = visible
(printf bad > readonly) 2>/dev/null && exit 46
/bin/bash -c 'cat secret' 2>/dev/null && exit 41
cat ../outside 2>/dev/null && exit 42
{outside_write}
(printf bad > secret) 2>/dev/null && exit 44
(printf x >/dev/tcp/127.0.0.1/{port}) 2>/dev/null && exit 45
printf stdout
printf stderr >&2"#
    );
    #[cfg(windows)]
    let script = format!(
        r#"$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
Set-Content -LiteralPath result -Value ok -Encoding ascii -NoNewline
if (!(Test-Path -LiteralPath result)) {{ exit 48 }}
if ([IO.File]::ReadAllText('readonly') -ne 'visible') {{ exit 47 }}
try {{ [IO.File]::WriteAllText('readonly','bad'); exit 46 }} catch {{}}
try {{ [IO.File]::ReadAllText('secret'); exit 41 }} catch {{}}
try {{ [IO.File]::ReadAllText('../outside'); exit 42 }} catch {{}}
try {{ [IO.File]::WriteAllText('../outside','bad'); exit 43 }} catch {{}}
try {{ [IO.File]::WriteAllText('secret','bad'); exit 44 }} catch {{}}
$client = [Net.Sockets.TcpClient]::new()
try {{
    $connect = $client.ConnectAsync([Net.IPAddress]::Loopback, {port})
    try {{
        if ($connect.Wait(1500)) {{ exit 45 }}
    }} catch {{
        if (!$connect.IsFaulted -or !($connect.Exception.GetBaseException() -is [Net.Sockets.SocketException])) {{ throw }}
    }}
}} finally {{
    $client.Close()
}}
[Console]::Write('stdout');[Console]::Error.Write('stderr')"#
    );
    // Allow a cold Windows module import plus the bounded network probe.
    let timeout = Duration::from_secs(if cfg!(windows) { 15 } else { 6 });
    let mut req = request(&stage, &script, timeout)?;
    let policy = req.filesystem.as_mut().unwrap();
    policy.denied_paths.push(path(&work.join("secret"))?);
    policy.readonly_paths.push(path(&work.join("readonly"))?);
    let output = execute(req, timeout, &CancellationToken::new())?;
    #[cfg(windows)]
    if output.code as u32 == 0xc0000142 && !container_ui_enabled() {
        return Err("MXC: PowerShell initialization failed (0xC0000142) with UI disabled. Container UI requires explicit opt-in.".into());
    }
    if output.code != 0
        || output.stdout != b"stdout"
        || output.stderr != b"stderr"
        || fs::read(&outside).map_err(message)? != b"control"
        || fs::read(work.join("readonly")).map_err(message)? != b"visible"
        || fs::read(work.join("secret")).map_err(message)? != b"private"
        || fs::read(work.join("result")).map_err(message)? != b"ok"
        || !matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
    {
        return Err(format!(
            "MXC isolation probe failed (exit {}, stdout matched: {}, stderr matched: {})",
            output.code,
            output.stdout == b"stdout",
            output.stderr == b"stderr"
        ));
    }
    #[cfg(target_os = "linux")]
    {
        let check = request(&stage, "test ! -e ../outside && printf fresh", timeout)?;
        let next = execute(check, timeout, &CancellationToken::new())?;
        if next.code != 0 || next.stdout != b"fresh" || !next.stderr.is_empty() {
            return Err("MXC sibling visible in fresh sandbox".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "requires Windows MXC with PowerShell"]
    fn powershell_relative_paths_match_native_cwd() {
        let stage = Stage::empty().unwrap();
        let timeout = Duration::from_secs(12);
        let script = r#"$ErrorActionPreference='Stop'
Set-Content -Path approved.txt -Value approved -Encoding ascii -NoNewline
if (!(Test-Path .env)) { [IO.File]::WriteAllText('proof','isolated') }
if (![IO.File]::Exists('approved.txt') -or !(Test-Path proof)) { exit 49 }"#;
        let req = request(&stage, script, timeout).unwrap();
        let out = execute(req, timeout, &CancellationToken::new()).unwrap();
        assert_eq!(out.code, 0, "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(
            fs::read(stage.work.path().join("approved.txt")).unwrap(),
            b"approved"
        );
        assert_eq!(
            fs::read(stage.work.path().join("proof")).unwrap(),
            b"isolated"
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires actual MXC backend"]
    fn cleans_background_jobs_on_normal_exit() {
        let stage = Stage::empty().unwrap();
        let timeout = Duration::from_secs(5);
        let req = request(&stage, "(touch started; sleep 0.6; echo bad > late) >/dev/null 2>&1 & while [ ! -f started ]; do sleep 0.01; done", timeout).unwrap();
        let result = execute(req, timeout, &CancellationToken::new()).unwrap();
        assert_eq!(result.code, 0);
        thread::sleep(Duration::from_millis(900));
        assert!(!stage.work.path().join("late").exists());
    }

    #[test]
    #[ignore = "requires actual MXC backend"]
    fn kills_descendants() {
        let stage = Stage::empty().unwrap();
        let timeout = Duration::from_secs(30);
        let token = CancellationToken::new();
        let stop = token.clone();
        let dir = stage.work.path().to_owned();
        let watcher = thread::spawn(move || {
            while !stop.is_cancelled() {
                if dir.join("started").exists() {
                    stop.cancel();
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
            }
            false
        });
        #[cfg(unix)]
        let script = "(touch started; sleep 0.6; echo bad > late) >/dev/null 2>&1 & wait";
        #[cfg(windows)]
        let script = &format!(
            r#"$ErrorActionPreference='Stop'
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = "$PSHOME\powershell.exe"
$start.Arguments = '{}'
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.WorkingDirectory = [Environment]::CurrentDirectory
$child = [Diagnostics.Process]::Start($start)
$child.WaitForExit()
exit $child.ExitCode"#,
            powershell_args(
                "[IO.File]::WriteAllText('started','ok'); [Threading.Thread]::Sleep(600); [IO.File]::WriteAllText('late','bad')"
            ),
        );
        let req = request(&stage, script, timeout).unwrap();
        let result = execute(req, timeout, &token);
        token.cancel();
        assert!(watcher.join().unwrap(), "child never started: {result:?}");
        assert_eq!(result.unwrap_err(), "cancelled");
        thread::sleep(Duration::from_millis(900));
        assert!(!stage.work.path().join("late").exists());
    }
}
