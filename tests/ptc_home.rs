//! Run the two standalone PTC suites with private, initially absent user settings.
use std::{env, fs, path::PathBuf, process::Command};

pub fn enter() -> bool {
    const FLAG: &str = "--ptc-test-profile";
    let mut args = env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == FLAG) {
        let profile = PathBuf::from(args.next().unwrap());
        assert_eq!(env::home_dir().as_deref(), Some(profile.as_path()));
        fs::create_dir(&profile).unwrap();
        return true;
    }
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile");
    let status = Command::new(env::current_exe().unwrap())
        .arg(FLAG)
        .arg(&profile)
        .env("HOME", &profile)
        .env("USERPROFILE", &profile)
        .status()
        .unwrap();
    assert!(status.success(), "isolated PTC suite failed: {status}");
    false
}
