//! Measure the actual client handshake and server re-exec in an isolated home.
use anyhow::{Result, ensure};
use std::{
    env, fs,
    process::Command,
    time::{Duration, Instant},
};
use tokio::sync::watch;

const RUNS: usize = 21;
const CHILD: &str = "--sample";

fn main() -> Result<()> {
    oven_app::init_plugin_processes();
    oven_server::init();
    if env::args().nth(1).as_deref() == Some(CHILD) {
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(sample());
    }
    let cache = env::var_os("OVEN_BENCH_CACHE");
    let mut columns = [const { Vec::new() }; 4];
    for _ in 0..RUNS {
        let home = tempfile::tempdir()?;
        let root = home.path().join("project");
        fs::create_dir(&root)?;
        let config = home.path().join(".oven");
        fs::create_dir_all(config.join("cache"))?;
        fs::write(
            config.join("config.toml"),
            "active='openai'\n[providers.openai]\nmodel='gpt-4.1'\napi_key='fixture'\nbase_url='http://127.0.0.1:1/v1'\n",
        )?;
        if let Some(path) = &cache {
            fs::copy(path, config.join("cache/models-v1.json"))?;
        }
        let output = Command::new(env::current_exe()?)
            .arg(CHILD)
            .current_dir(root)
            .env_clear()
            .envs(env::vars_os().filter(|(key, _)| {
                matches!(
                    key.to_string_lossy().to_uppercase().as_str(),
                    "SYSTEMROOT" | "WINDIR" | "TMP" | "TEMP" | "PATH" | "COMSPEC"
                )
            }))
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .output()?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let values = String::from_utf8(output.stdout)?;
        for (column, value) in columns.iter_mut().zip(values.split_whitespace()) {
            column.push(value.parse::<u128>()?);
        }
    }
    for (name, mut column) in ["server directory", "new session", "attach", "cold open"]
        .into_iter()
        .zip(columns)
    {
        ensure!(column.len() == RUNS);
        column.sort_unstable();
        println!(
            "{name}: p50 {} µs, p95 {} µs",
            column[RUNS / 2],
            column[(RUNS * 95).div_ceil(100) - 1]
        );
    }
    Ok(())
}

async fn wait_for_exit() -> Result<()> {
    let pid = oven_client::wire::directory()?.join("pid");
    tokio::time::timeout(Duration::from_secs(5), async {
        while pid.exists() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await?;
    Ok(())
}

async fn sample() -> Result<()> {
    let root = env::current_dir()?;
    let (tx, mut rx) = watch::channel(Vec::new());
    let start = Instant::now();
    let directory = tokio::spawn(oven_client::directory(tx));
    if rx.changed().await.is_err() {
        directory.await??;
        anyhow::bail!("no directory snapshot");
    }
    let server = start.elapsed();
    let start = Instant::now();
    let app = oven_client::open(&root, None, false).await?;
    let new = start.elapsed();
    let id = app.session_id().unwrap();
    let start = Instant::now();
    let reader = oven_client::open(&root, Some(&id), false).await?;
    let attach = start.elapsed();
    ensure!(reader.is_read_only());
    reader.shutdown().await;
    app.shutdown().await;
    drop(rx);
    directory.await??;
    wait_for_exit().await?;
    let start = Instant::now();
    let cold = oven_client::open(&root, None, false).await?;
    let elapsed = start.elapsed();
    ensure!(!cold.is_read_only() && cold.session_id().is_some());
    cold.shutdown().await;
    wait_for_exit().await?;
    println!(
        "{} {} {} {}",
        server.as_micros(),
        new.as_micros(),
        attach.as_micros(),
        elapsed.as_micros()
    );
    Ok(())
}
