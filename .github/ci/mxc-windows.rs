
#[cfg(all(test, windows))]
#[test]
fn powershell_controls() {
    use base64::Engine;
    thread::scope(|scope| {
        for label in ["original", "module", "system", "system-module", "import", "location", "ps7"] {
            scope.spawn(move || {
                let stage = Stage::empty().unwrap();
                let timeout = Duration::from_secs(16);
                let mut req = request(&stage, "", timeout).unwrap();
                let env = req.environment.as_mut().unwrap();
                env.retain(|(k,_)| k != "PSModulePath" || label.contains("module"));
                if !matches!(label,"original"|"module") {
                    for (k,v) in [
                        ("ProgramFiles",r"C:\Program Files"),
                        ("ProgramFiles(x86)",r"C:\Program Files (x86)"),
                        ("ProgramW6432",r"C:\Program Files"),
                        ("ProgramData",r"C:\ProgramData"),
                        ("ALLUSERSPROFILE",r"C:\ProgramData"),
                        ("CommonProgramFiles",r"C:\Program Files\Common Files"),
                        ("OS","Windows_NT"),("PROCESSOR_ARCHITECTURE","ARM64"),
                        ("NUMBER_OF_PROCESSORS","2"),
                    ] {env.push((k.to_string(),v.to_string()));}
                }
                let pre = match label {
                    "import"=>r#"Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Management\Microsoft.PowerShell.Management.psd1" -ErrorAction Stop"#,
                    "location"=>"Set-Location -LiteralPath ([Environment]::CurrentDirectory) -ErrorAction Stop",
                    _=>""
                };
                let code = format!(r#"$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$p=[IO.Path]::Combine([Environment]::CurrentDirectory,'progress')
try {{
  [IO.File]::WriteAllText($p, "start v=$($PSVersionTable.PSVersion) pwd=$pwd cwd=$([Environment]::CurrentDirectory)")
  {pre}
  [IO.File]::AppendAllText($p, ' pre-ok')
  Set-Content -Path approved.txt -Value approved -Encoding ascii -NoNewline
  [IO.File]::AppendAllText($p, ' set-ok')
  if (Test-Path approved.txt) {{ [IO.File]::AppendAllText($p, ' test-ok') }}
  if ((cmd.exe /d /c 'type approved.txt') -eq 'approved') {{ [IO.File]::AppendAllText($p,' cmd-ok') }}
}} catch {{ [IO.File]::AppendAllText($p, " error $($_.Exception.ToString())"); exit 3 }}"#);
                let exe = if label == "ps7" {
                    let p=r"C:\Program Files\PowerShell\7";
                    req.filesystem.as_mut().unwrap().readonly_paths.push(p.to_owned());
                    format!("\"{p}\\pwsh.exe\"")
                } else {r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".to_owned()};
                let bytes: Vec<_> = code.encode_utf16().flat_map(u16::to_le_bytes).collect();
                req.command=format!("{exe} -NoLogo -NoProfile -NonInteractive -OutputFormat Text -EncodedCommand {}",base64::engine::general_purpose::STANDARD.encode(bytes));
                let out=execute(req,timeout,&CancellationToken::new()).map(|o| (o.code,String::from_utf8_lossy(&o.stderr).chars().take(280).collect::<String>()));
                let info=fs::read_to_string(stage.work.path().join("progress")).unwrap_or_default();
                println!("CONTROL {label} {out:?} {} {:?}",stage.work.path().join("approved.txt").exists(),info.chars().take(750).collect::<String>());
            });
        }
    });
}
