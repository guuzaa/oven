use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn main() {
    for name in ["HEAD", "refs", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name])
            && std::path::Path::new(&path).exists()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let hash = git(&["rev-parse", "--verify", "HEAD"]).unwrap_or_default();
    println!(
        "cargo:rustc-env=GIT_HASH={}",
        hash.get(..9).unwrap_or_default()
    );

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=package/Oven.ico");
        println!("cargo:rerun-if-changed=package/windows.rc");
        embed_resource::compile(
            "package/windows.rc",
            embed_resource::ParamsIncludeDirs(["package"]),
        )
        .manifest_required()
        .expect("failed to embed the Oven icon");
    }
}
