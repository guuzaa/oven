mod cache;
mod install;

use anyhow::{Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Duration};
use tokio::{io::AsyncWriteExt, sync::watch};

const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SITE: &str = "https://oven.paulden.site";

pub fn build_version() -> String {
    match env!("GIT_HASH") {
        "" => VERSION.to_owned(),
        hash => format!("{VERSION} ({hash})"),
    }
}

#[derive(Default)]
pub enum Update {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Package),
    Unsupported,
    Downloading(u8),
    DownloadFailed,
    Ready(Ready),
    Installing,
    InstallFailed,
    Failed,
}

#[derive(Clone, PartialEq)]
pub struct Package {
    pub version: Version,
    asset: Asset,
}

#[derive(Clone)]
pub struct Ready {
    pub package: Package,
    root: PathBuf,
    restored: bool,
}

impl Update {
    pub fn download_percent(&self) -> Option<u8> {
        match self {
            Self::Downloading(percent) => Some(*percent),
            _ => None,
        }
    }

    pub fn ready_version(&self) -> Option<&Version> {
        match self {
            Self::Ready(ready) => Some(&ready.package.version),
            _ => None,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(_) | Self::Installing
        )
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

impl Release {
    fn compare(self, installed: &str, os: &str, arch: &str) -> Result<Update> {
        let version = Version::parse(self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name))?;
        ensure!(version.pre.is_empty());
        if !version.cmp_precedence(&Version::parse(installed)?).is_gt() {
            return Ok(Update::Current);
        }
        let Some(name) = asset_name(os, arch) else {
            return Ok(Update::Unsupported);
        };
        ensure!(self.tag_name.starts_with('v') && version.build.is_empty());
        let Some(asset) = self.assets.into_iter().find(|a| a.name == name) else {
            return Ok(Update::Unsupported);
        };
        asset.validate()?;
        Ok(Update::Available(Package { version, asset }))
    }
}

fn asset_name(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("Oven-Windows-x64.exe"),
        ("windows", "aarch64") => Some("Oven-Windows-arm64.exe"),
        ("macos", "aarch64") => Some("Oven-macOS-arm64.zip"),
        _ => None,
    }
}

impl Asset {
    fn validate(&self) -> Result<()> {
        ensure!((1..=512 * 1024 * 1024).contains(&self.size));
        ensure!(
            self.digest
                .as_deref()
                .and_then(|s| s.strip_prefix("sha256:"))
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        );
        Ok(())
    }
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Oven/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?)
}

async fn release(route: &str) -> Result<Release> {
    Ok(client()?
        .get(format!("{SITE}/{route}"))
        .timeout(Duration::from_secs(15))
        .send()
        .await?
        .error_for_status()?
        .json::<Release>()
        .await?)
}

pub use cache::startup;

pub async fn check() -> Result<Update> {
    let result =
        release("latest")
            .await?
            .compare(VERSION, std::env::consts::OS, std::env::consts::ARCH)?;
    if let Update::Available(package) = result {
        return tokio::task::spawn_blocking(move || {
            let cache = cache::Cache::open(cache::root()?)?;
            Ok(match cache.reuse(&package)? {
                Some(ready) => Update::Ready(ready),
                None => Update::Available(package),
            })
        })
        .await?;
    }
    Ok(result)
}

impl Package {
    fn url(&self) -> String {
        format!("{SITE}/dl/v{}/{}", self.version, self.asset.name)
    }

    pub async fn download(self, progress: watch::Sender<u8>) -> Result<Ready> {
        self.download_in(cache::root()?, progress).await
    }

    async fn download_in(self, root: PathBuf, progress: watch::Sender<u8>) -> Result<Ready> {
        let cache = cache::Cache::open(root)?;
        let (cache, package, cached) = tokio::task::spawn_blocking(move || -> Result<_> {
            let cached = cache.reuse(&self)?;
            Ok((cache, self, cached))
        })
        .await??;
        if let Some(ready) = cached {
            progress.send(100)?;
            return Ok(ready);
        }
        let response = client()?.get(package.url()).send().await?;
        package.save(cache, response, progress).await
    }

    async fn save(
        self,
        cache: cache::Cache,
        mut response: reqwest::Response,
        progress: watch::Sender<u8>,
    ) -> Result<Ready> {
        ensure!(response.status() == reqwest::StatusCode::OK);
        let size = self.asset.size;
        ensure!(response.content_length().is_none_or(|n| n == size));
        let (file, partial) = cache.partial(&self.version)?.into_parts();
        let mut file = tokio::io::BufWriter::new(tokio::fs::File::from_std(file));
        let mut hash = Sha256::new();
        let mut received = 0;
        while let Some(chunk) = response.chunk().await? {
            received += chunk.len() as u64;
            ensure!(received <= size);
            file.write_all(&chunk).await?;
            hash.update(&chunk);
            let percent = (received * 100 / size).min(99) as u8;
            if *progress.borrow() != percent {
                progress.send(percent)?;
            }
        }
        file.flush().await?;
        file.get_ref().sync_all().await?;
        drop(file);
        ensure!(received == size);
        self.asset.verify(hash)?;
        let ready = cache.commit(self, partial)?;
        progress.send(100)?;
        Ok(ready)
    }
}

impl Asset {
    fn verify(&self, hash: Sha256) -> Result<()> {
        use std::fmt::Write;
        let mut digest = String::from("sha256:");
        for byte in hash.finalize() {
            write!(digest, "{byte:02x}")?;
        }
        ensure!(
            self.digest.as_deref() == Some(&digest),
            "update checksum mismatch"
        );
        Ok(())
    }
}

impl Ready {
    pub async fn prepare(self) -> Result<impl FnOnce() -> Result<()> + Send> {
        // A manifest loaded from disk is not authoritative for executable content.
        if self.restored {
            let source = release(&format!("tags/v{}", self.package.version)).await?;
            let update = source.compare(VERSION, std::env::consts::OS, std::env::consts::ARCH)?;
            ensure!(matches!(update,Update::Available(p) if p == self.package));
        }
        tokio::task::spawn_blocking(move || self.prepare_local()).await?
    }

    fn prepare_local(self) -> Result<impl FnOnce() -> Result<()> + Send> {
        let cache = cache::Cache::open(self.root)?;
        let file = cache
            .verified_file(&self.package)?
            .ok_or_else(|| anyhow::anyhow!("missing or invalid package"))?;
        let installer = install::prepare(&cache.path(&self.package), &self.package.version)?;
        Ok(move || {
            // Keep the verified file locked on Windows until setup has launched.
            installer.start()?;
            drop(file);
            drop(cache);
            Ok(())
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        serde_json::from_value(serde_json::json!({
            "tag_name": tag,
            "assets": [{"name":"Oven-Windows-x64.exe", "size":3,
            "digest":"sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]
        }))
        .unwrap()
    }

    #[test]
    fn about_compares_stable_versions_and_pins_downloads() {
        let check = |tag| release(tag).compare("0.9.0", "windows", "x86_64");
        let Update::Available(package) = check("v0.10.0").unwrap() else {
            panic!()
        };
        assert_eq!(
            package.url(),
            "https://oven.paulden.site/dl/v0.10.0/Oven-Windows-x64.exe"
        );
        for tag in ["0.10.0", "v0.10.0+build"] {
            assert!(check(tag).is_err());
        }
        for tag in ["v0.9.0", "v0.8.9", "v0.9.0+build"] {
            assert!(matches!(check(tag), Ok(Update::Current)));
        }
        assert!(check("v0.10.0-beta.1").is_err());
        assert!(check("../latest").is_err());
    }

    #[test]
    fn about_never_offers_an_incompatible_package() {
        for (os, arch) in [
            ("windows", "aarch64"),
            ("linux", "x86_64"),
            ("macos", "x86_64"),
        ] {
            assert!(matches!(
                release("v1.0.0").compare("0.9.0", os, arch),
                Ok(Update::Unsupported)
            ));
        }
    }

    pub(crate) fn package() -> Package {
        let Update::Available(package) = release("v1.0.0")
            .compare("0.9.0", "windows", "x86_64")
            .unwrap()
        else {
            panic!()
        };
        package
    }

    pub(crate) async fn sample(root: &std::path::Path, bytes: &'static str) -> Result<Ready> {
        let (tx, rx) = watch::channel(0);
        let result = package()
            .save(
                cache::Cache::open(root.to_owned())?,
                axum::http::Response::new(bytes).into(),
                tx,
            )
            .await;
        assert_eq!(*rx.borrow() == 100, result.is_ok());
        result
    }

    #[tokio::test]
    #[ignore = "downloads the current Windows package from the public mirror"]
    async fn live_update_download_only() -> Result<()> {
        let Update::Available(package) = super::release("latest")
            .await?
            .compare("0.0.0", "windows", "x86_64")?
        else {
            anyhow::bail!("missing Windows package");
        };
        let (tx, mut rx) = watch::channel(0);
        let dir = tempfile::tempdir()?;
        let download = tokio::spawn(package.download_in(dir.path().join("updates"), tx));
        let mut last = 0;
        let mut intermediate = false;
        while rx.changed().await.is_ok() {
            let percent = *rx.borrow_and_update();
            assert!(percent > last);
            intermediate |= percent < 100;
            last = percent;
        }
        let ready = download.await??;
        assert!(intermediate && last == 100);
        assert_eq!(
            cache::Cache::open(ready.root)?
                .path(&ready.package)
                .metadata()?
                .len(),
            ready.package.asset.size
        );
        Ok(())
    }

    #[tokio::test]
    async fn about_download_checks_length_and_digest_before_restart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("updates");
        for data in ["ab", "abcd", "bad"] {
            assert!(sample(&root, data).await.is_err());
        }
        let ready = sample(&root, "abc").await.unwrap();
        let path = cache::Cache::open(root).unwrap().path(&ready.package);
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        std::fs::write(&path, "bad").unwrap();
        assert!(ready.prepare().await.is_err());
        assert!(!path.exists());
    }
}
