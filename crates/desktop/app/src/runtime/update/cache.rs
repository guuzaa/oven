use super::{Asset, Package, Ready, VERSION, asset_name};
use anyhow::{Context, Result, ensure};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

const MANIFEST: &str = "update.json";
const MAX_PART_AGE: Duration = Duration::from_hours(24);

pub(super) fn root() -> Result<PathBuf> {
    Ok(oven_app::dirs::config_home()
        .context("missing Oven home")?
        .join("cache/updates"))
}

// Serialize downloads, cleanup and the final handoff across desktop instances.
// A deferred Ready holds no lock. We reopen and verify the file before launching it.
pub(super) struct Cache {
    root: PathBuf,
    lock: File,
}

impl Drop for Cache {
    fn drop(&mut self) {
        // A forked child can still hold a duplicate descriptor until exec.
        let _ = self.lock.unlock();
    }
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers directory junctions.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    let meta = path.symlink_metadata()?;
    ensure!(plain(&meta) && meta.is_dir());
    Ok(())
}

impl Cache {
    pub(super) fn open(root: PathBuf) -> Result<Self> {
        directory(root.parent().context("missing cache parent")?)?;
        directory(&root)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("update.lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        Ok(Self { root, lock })
    }

    pub(super) fn path(&self, package: &Package) -> PathBuf {
        self.root
            .join(package.version.to_string())
            .join(&package.asset.name)
    }

    pub(super) fn partial(&self, version: &Version) -> Result<tempfile::NamedTempFile> {
        let dir = self.root.join(version.to_string());
        directory(&dir)?;
        Ok(tempfile::Builder::new()
            .prefix("oven-")
            .suffix(".part")
            .tempfile_in(dir)?)
    }

    pub(super) fn commit(&self, package: Package, partial: tempfile::TempPath) -> Result<Ready> {
        let path = self.path(&package);
        let mut manifest = self.partial(&package.version)?;
        serde_json::to_writer(&mut manifest, &package.asset)?;
        manifest.as_file().sync_all()?;
        partial.persist(&path)?;
        if let Err(err) = manifest.persist(path.with_file_name(MANIFEST)) {
            let _ = fs::remove_file(path);
            return Err(err.into());
        }
        // Keep the previous usable package until the replacement has been verified.
        let _ = self.prune(&package.version, false, &package.asset.name);
        Ok(self.ready(package, false))
    }

    fn ready(&self, package: Package, restored: bool) -> Ready {
        Ready {
            package,
            root: self.root.clone(),
            restored,
        }
    }

    pub(super) fn reuse(&self, package: &Package) -> Result<Option<Ready>> {
        Ok(self
            .verified_file(package)?
            .map(|_| self.ready(package.clone(), false)))
    }

    pub(super) fn verified_file(&self, package: &Package) -> Result<Option<File>> {
        let path = self.path(package);
        let dir = path.parent().unwrap();
        if !dir.try_exists()? {
            return Ok(None);
        }
        ensure!(plain(&dir.symlink_metadata()?));
        if !path.try_exists()? {
            return Ok(None);
        }
        let meta = path.symlink_metadata()?;
        ensure!(plain(&meta) && meta.is_file());
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
        let mut file = options.open(&path)?;
        if file.metadata()?.len() == package.asset.size {
            let mut hash = Sha256::new();
            let mut buffer = [0; 16384];
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
            }
            if package.asset.verify(hash).is_ok() {
                return Ok(Some(file));
            }
        }
        drop(file);
        fs::remove_file(&path)?;
        let _ = fs::remove_file(dir.join(MANIFEST));
        Ok(None)
    }

    // Only touch known files in plain, stable-version directories. Never recursively
    // remove a cache directory or follow a symlink supplied by a manifest.
    fn prune(&self, threshold: &Version, installed: bool, name: &str) -> Result<Vec<Version>> {
        let mut candidates = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let Ok(version) = Version::parse(&entry.file_name().to_string_lossy()) else {
                continue;
            };
            let meta = entry.path().symlink_metadata()?;
            if !version.pre.is_empty()
                || !version.build.is_empty()
                || !meta.is_dir()
                || !plain(&meta)
            {
                continue;
            }
            let dir = entry.path();
            for child in fs::read_dir(&dir)? {
                let child = child?;
                let file = child.file_name();
                let file = file.to_string_lossy();
                if file.starts_with("oven-") && file.ends_with(".part") {
                    let meta = child.path().symlink_metadata()?;
                    if meta.is_file()
                        && plain(&meta)
                        && meta
                            .modified()?
                            .elapsed()
                            .is_ok_and(|age| age >= MAX_PART_AGE)
                    {
                        fs::remove_file(child.path())?;
                    }
                }
            }
            let order = version.cmp_precedence(threshold);
            if order.is_lt() || installed && order.is_eq() {
                for file in [name, MANIFEST] {
                    let path = dir.join(file);
                    if path.try_exists()? && path.symlink_metadata()?.is_file() {
                        fs::remove_file(path)?;
                    }
                }
            } else if dir.join(name).try_exists()? {
                candidates.push(version);
            }
            let _ = fs::remove_dir(dir);
        }
        candidates.sort_unstable();
        Ok(candidates)
    }

    fn recover(&self, installed: &Version, name: &str) -> Result<Option<Ready>> {
        for version in self.prune(installed, true, name)?.into_iter().rev() {
            let manifest = self.root.join(version.to_string()).join(MANIFEST);
            let Ok(meta) = manifest.symlink_metadata() else {
                continue;
            };
            if !plain(&meta) || !meta.is_file() || meta.len() > 4096 {
                continue;
            }
            let Ok(asset) = serde_json::from_slice::<Asset>(&fs::read(manifest)?) else {
                continue;
            };
            if asset.name != name || asset.validate().is_err() {
                continue;
            }
            let package = Package { version, asset };
            if self.verified_file(&package)?.is_some() {
                self.prune(&package.version, false, name)?;
                return Ok(Some(self.ready(package, true)));
            }
        }
        Ok(None)
    }
}

pub async fn startup() -> Option<Ready> {
    let name = asset_name(std::env::consts::OS, std::env::consts::ARCH)?;
    let root = root().ok()?;
    if !root.exists() {
        return None;
    }
    recover_with_retry(root, Version::parse(VERSION).ok()?, name).await
}

async fn recover_with_retry(
    root: PathBuf,
    installed: Version,
    name: &'static str,
) -> Option<Ready> {
    // Inno Setup can still have the executable mapped when it launches Oven.
    for seconds in [0, 1, 2, 4, 8, 16] {
        if seconds != 0 {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
        }
        let root = root.clone();
        let installed = installed.clone();
        if let Ok(Ok(ready)) =
            tokio::task::spawn_blocking(move || Cache::open(root)?.recover(&installed, name)).await
        {
            return ready;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::tests::{package, sample};
    use super::*;
    const NAME: &str = "Oven-Windows-x64.exe";

    #[cfg(unix)]
    #[test]
    fn dropping_cache_releases_lock_even_with_a_duplicate_descriptor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("updates");
        let cache = Cache::open(root.clone())?;
        let inherited = cache.lock.try_clone()?;
        assert!(Cache::open(root.clone()).is_err());
        drop(cache);
        let reopened = Cache::open(root.clone())?;
        drop(inherited);
        assert!(Cache::open(root).is_err());
        drop(reopened);
        Ok(())
    }

    #[tokio::test]
    async fn about_cache_restores_reuses_and_cleans_after_install() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("updates");
        let installed = Version::new(0, 9, 0);
        let ready = sample(&root, "abc").await?;
        drop(ready);
        let cache = Cache::open(root.clone())?;
        assert!(Cache::open(root.clone()).is_err());
        let restored = cache.recover(&installed, NAME)?.unwrap();
        assert!(restored.restored);
        assert!(cache.verified_file(&restored.package)?.is_some());
        drop(cache);
        let (tx, rx) = tokio::sync::watch::channel(0);
        let reused = package().download_in(root.clone(), tx).await?;
        assert_eq!(*rx.borrow(), 100);
        assert!(!reused.restored);
        let cache = Cache::open(root.clone())?;
        assert!(cache.recover(&reused.package.version, NAME)?.is_none());
        assert!(!root.join("1.0.0").exists());
        Ok(())
    }

    #[tokio::test]
    async fn about_cache_prunes_only_obsolete_owned_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("updates");
        let old = root.join("0.9.0");
        fs::create_dir_all(&old)?;
        for file in [
            NAME,
            MANIFEST,
            "unrelated.txt",
            "oven-new.part",
            "other.part",
        ] {
            fs::write(old.join(file), "old")?;
        }
        let stale = old.join("oven-stale.part");
        File::create(&stale)?
            .set_modified(std::time::SystemTime::now() - Duration::from_hours(25))?;
        assert!(sample(&root, "bad").await.is_err());
        assert!(old.join(NAME).exists());
        sample(&root, "abc").await?;
        for file in [NAME, MANIFEST, "oven-stale.part"] {
            assert!(!old.join(file).exists());
        }
        for file in ["unrelated.txt", "oven-new.part", "other.part"] {
            assert!(old.join(file).exists());
        }
        let cache = Cache::open(root.clone())?;
        let manifest = root.join("1.0.0").join(MANIFEST);
        let mut asset = package().asset;
        asset.name = "../0.9.0/unrelated.txt".into();
        fs::write(&manifest, serde_json::to_vec(&asset)?)?;
        assert!(cache.recover(&Version::new(0, 9, 0), NAME)?.is_none());
        assert!(old.join("unrelated.txt").exists());
        Ok(())
    }

    #[tokio::test]
    async fn about_cache_retries_when_busy() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("updates");
        sample(&root, "abc").await?;
        let lock = Cache::open(root.clone())?;
        let cleanup = tokio::spawn(recover_with_retry(
            root.clone(),
            Version::new(1, 0, 0),
            NAME,
        ));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(root.join("1.0.0").join(NAME).exists());
        drop(lock);
        cleanup.await?;
        assert!(!root.join("1.0.0").exists());
        Ok(())
    }
}
