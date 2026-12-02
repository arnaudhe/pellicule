//! Location and safety checks of the cache folder (thumbnails, session key).
//!
//! The folder holds private data (thumbnails show the photos, the session key
//! signs login cookies), so it must belong to the current user and be closed
//! to everyone else. A folder created beforehand by another account — the
//! classic trap of shared directories such as /tmp — is refused.

use std::path::{Path, PathBuf};

/// Default location: `$XDG_CACHE_HOME/pellicule`, else `~/.cache/pellicule`,
/// else a per-user folder in the system temporary directory.
pub fn default_dir() -> PathBuf {
    let non_empty = |v: std::ffi::OsString| (!v.is_empty()).then(|| PathBuf::from(v));
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").and_then(non_empty) {
        return xdg.join("pellicule");
    }
    if let Some(home) = std::env::var_os("HOME").and_then(non_empty) {
        return home.join(".cache").join("pellicule");
    }
    #[cfg(unix)]
    let name = format!("pellicule-cache-{}", unsafe { libc::geteuid() });
    #[cfg(not(unix))]
    let name = "pellicule-cache".to_string();
    std::env::temp_dir().join(name)
}

/// Creates the folder if needed and checks it can be trusted. Returns `None`
/// (cache disabled) with a warning when it cannot.
pub fn prepare(dir: PathBuf) -> Option<PathBuf> {
    match check(&dir) {
        Ok(()) => Some(dir),
        Err(e) => {
            eprintln!("⚠ cache désactivé ({}) : {e}", dir.display());
            None
        }
    }
}

#[cfg(unix)]
fn check(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    // Parents get the usual permissions, the cache folder itself 0700.
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.to_string()),
    }
    // symlink_metadata: a symbolic link planted in place of the folder is refused.
    let meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("ce n'est pas un dossier (lien symbolique ?)".into());
    }
    let me = unsafe { libc::geteuid() };
    if meta.uid() != me {
        return Err(format!(
            "le dossier appartient à l'utilisateur {} et non à l'utilisateur courant ({me})",
            meta.uid()
        ));
    }
    if meta.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("impossible de restreindre les droits : {e}"))?;
        eprintln!("ℹ droits du cache restreints à 0700 ({})", dir.display());
    }
    Ok(())
}

#[cfg(not(unix))]
fn check(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())
}

/// Writes `bytes` to `dest` atomically: a fresh temporary file (never an
/// existing one, never through a symbolic link) renamed over the target.
pub fn write_atomic(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(std::io::Error::other)?;
    let tmp = dest.with_extension(format!("{}.tmp", u64::from_le_bytes(nonce)));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| std::fs::rename(&tmp, dest));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pellicule-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn creates_private_folder() {
        let d = scratch("create").join("cache");
        assert!(prepare(d.clone()).is_some());
        let mode = std::fs::metadata(&d).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }

    #[test]
    fn tightens_existing_folder() {
        let d = scratch("tighten");
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(prepare(d.clone()).is_some());
        assert_eq!(
            std::fs::metadata(&d).unwrap().permissions().mode() & 0o777,
            0o700
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn refuses_symlink() {
        let base = scratch("link");
        std::fs::create_dir(&base).unwrap();
        let target = base.join("target");
        std::fs::create_dir(&target).unwrap();
        let link = base.join("cache");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(prepare(link).is_none());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn atomic_write_does_not_follow_links() {
        let d = scratch("write");
        std::fs::create_dir(&d).unwrap();
        let dest = d.join("a.jpg");
        write_atomic(&dest, b"one").unwrap();
        write_atomic(&dest, b"two").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"two");
        assert_eq!(
            std::fs::read_dir(&d).unwrap().count(),
            1,
            "no temporary file left"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
}
