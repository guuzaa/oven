//! Measure App readiness with an isolated HOME. No model request.
use oven_app::AppBuilder;
use std::time::Instant;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    // Cargo passes --bench. The profiling driver supplies a numeric count
    // and its own isolated home, and measures this process directly.
    let count = std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with('-'))
        .map_or(1, |arg| arg.parse::<usize>().unwrap());
    assert!(count > 0);
    if std::env::var_os("OVEN_PROFILE_HOLD").is_none() {
        let home = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("OVEN_PROFILE_HOLD", "1")
            .stdin(std::process::Stdio::null())
            .arg(count.to_string())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let mut sessions = Vec::with_capacity(count);
    let started = Instant::now();
    for _ in 0..count {
        let mut builder = AppBuilder::new(std::env::current_dir().unwrap());
        builder.load_config().await.unwrap();
        builder.load_memory().await;
        sessions.push(builder.open_interactive().await.unwrap());
    }
    let ready = started.elapsed().as_micros();
    let commands = sessions[0].slash_commands();
    for session in sessions.iter().skip(1) {
        assert_eq!(session.slash_commands(), commands);
    }
    let reviews = commands
        .iter()
        .filter(|(name, _)| name.starts_with("review"))
        .count();
    println!("{ready} {reviews}");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    for app in sessions {
        app.shutdown().await;
    }
}
