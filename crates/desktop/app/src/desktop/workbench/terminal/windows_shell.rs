use portable_pty::CommandBuilder;
use std::path::{Component, Path, PathBuf, Prefix};

fn drive_shell(default: CommandBuilder) -> CommandBuilder {
    let shell = Path::new(
        default
            .get_env("ComSpec")
            .unwrap_or_else(|| "cmd.exe".as_ref()),
    );
    if !shell
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe"))
    {
        return default;
    }
    // ConPTY carries UTF-8, but cmd otherwise decodes Git's UTF-8 output
    // using the machine's legacy console code page. Only change this PTY.
    let mut cmd = CommandBuilder::new(shell);
    cmd.args(["/K", r"%SystemRoot%\System32\chcp.com 65001 >nul"]);
    cmd
}

pub(super) fn command(root: &Path) -> anyhow::Result<CommandBuilder> {
    let root = oven_host::shell_path(root);
    let mut components = root.components();
    let prefix = match components.next() {
        Some(Component::Prefix(prefix)) => Some(prefix.kind()),
        _ => None,
    };
    let (server, share) = match prefix {
        Some(Prefix::UNC(server, share)) => (server, share),
        _ => {
            // cmd.exe mistakes verbatim drive paths for network shares.
            let mut cmd = drive_shell(CommandBuilder::new_default_prog());
            cmd.cwd(root.as_ref());
            return Ok(cmd);
        }
    };

    let system32 = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32");
    let tail = components.as_path();
    if server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$") {
        anyhow::ensure!(!share.is_empty(), "Missing WSL distribution");
        let path = tail
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Invalid WSL path"))?;
        let linux = format!(
            "/{}",
            path.trim_start_matches(['\\', '/']).replace('\\', "/")
        );
        let mut cmd = CommandBuilder::new(system32.join("wsl.exe"));
        // Pass the Linux directory as one argument, never as shell source or a Win32 cwd.
        cmd.arg("-d");
        cmd.arg(share);
        cmd.arg("--cd");
        cmd.arg(linux);
        return Ok(cmd);
    }

    // Windows PowerShell accepts ordinary UNC working directories, unlike cmd.exe.
    let mut cmd = CommandBuilder::new(system32.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    cmd.args(["-NoLogo", "-NoProfile"]);
    cmd.cwd(root.as_ref());
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_paths_select_distribution_and_preserve_literal_directory() {
        for (root, expected) in [
            (
                r"\\?\UNC\wsl.localhost\Ubuntu-20.04\home\guza\code\llm\mini-sglang",
                "/home/guza/code/llm/mini-sglang",
            ),
            (
                r"\\WSL.LOCALHOST\Ubuntu-20.04\home\项目 & test",
                "/home/项目 & test",
            ),
            (r"\\?\UNC\wsl$\Ubuntu-20.04\home\user", "/home/user"),
            (r"\\wsl$\Ubuntu-20.04", "/"),
        ] {
            let cmd = command(Path::new(root)).unwrap();
            let args = cmd.get_argv();
            assert!(Path::new(&args[0]).ends_with("System32/wsl.exe"));
            assert_eq!(args[1..], ["-d", "Ubuntu-20.04", "--cd", expected]);
            assert!(cmd.get_cwd().is_none());
        }
    }

    #[test]
    fn network_shares_use_powershell_with_an_ordinary_unc_directory() {
        for root in [
            r"\\?\UNC\wsl.localhost.example\data\my files",
            r"\\wsl.localhost.example\data\my files",
        ] {
            let cmd = command(Path::new(root)).unwrap();
            assert!(Path::new(&cmd.get_argv()[0]).ends_with("powershell.exe"));
            assert_eq!(
                cmd.get_cwd().unwrap(),
                r"\\wsl.localhost.example\data\my files"
            );
        }
    }

    #[test]
    fn drive_paths_keep_the_workspace_and_custom_shells() {
        for root in [r"E:\code\rust\oven", r"\\?\E:\code\rust\oven"] {
            let cmd = command(Path::new(root)).unwrap();
            assert_eq!(cmd.get_cwd().unwrap(), r"E:\code\rust\oven");
        }
        let mut custom = CommandBuilder::new_default_prog();
        custom.env("ComSpec", r"C:\tools\custom.exe");
        assert!(drive_shell(custom).is_default_prog());
    }
}
