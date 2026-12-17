//! Shared file helpers: atomic 0600 writes, Windows-safe replace, symlink guards.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
fn is_transient_windows_err(err: &io::Error) -> bool {
    // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
    matches!(err.raw_os_error(), Some(5) | Some(32) | Some(33))
}

/// Atomically moves `src` over `dst`. On Windows, retries briefly on transient
/// NTFS sharing/locking violations (antivirus, indexers, an editor holding the
/// file) and clears a stray read-only bit once.
pub fn replace_file(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        const MAX_ATTEMPTS: u32 = 25;
        let mut cleared_ro = false;
        let mut last_err: Option<io::Error> = None;
        for attempt in 0..MAX_ATTEMPTS {
            match fs::rename(src, dst) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if !is_transient_windows_err(&err) {
                        return Err(err);
                    }
                    if let Ok(meta) = fs::metadata(dst) {
                        if meta.is_dir() {
                            return Err(err);
                        }
                        let mut perms = meta.permissions();
                        if !cleared_ro && perms.readonly() {
                            cleared_ro = true;
                            #[allow(clippy::permissions_set_readonly_false)]
                            perms.set_readonly(false);
                            if fs::set_permissions(dst, perms).is_ok() {
                                last_err = Some(err);
                                continue;
                            }
                        }
                    }
                    last_err = Some(err);
                    let base = Duration::from_millis(((attempt as u64 + 1) * 2).min(20));
                    let jitter = Duration::from_micros(rand::random::<u64>() % (base.as_micros() as u64).max(1));
                    std::thread::sleep(base + jitter);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::other("replace failed")))
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst)
    }
}

/// Refuses to operate on a path that is a symlink (prevents redirecting a
/// credential write to an attacker-chosen location).
pub fn reject_symlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("refusing symlink file for security: {}", path.display()))),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Ensures `dir` exists as a real (non-symlink) directory, creating it 0700.
pub fn ensure_safe_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("refusing symlink config directory: {}", dir.display())));
            }
            if !meta.is_dir() {
                return Err(io::Error::other(format!("config path is not a directory: {}", dir.display())));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(dir)?;
            set_mode(dir, 0o700);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[allow(unused_variables)]
pub fn set_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
}

fn temp_path(dir: &Path, prefix: &str) -> PathBuf {
    let suffix: u64 = rand::random();
    dir.join(format!(".{prefix}-{suffix:016x}.tmp"))
}

/// Writes `data` to `path` atomically (temp file + fsync + replace) with 0600
/// permissions on Unix. The parent directory is created 0700 when missing.
pub fn write_atomic(path: &Path, data: &[u8], prefix: &str) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    ensure_safe_dir(dir)?;
    reject_symlink(path)?;
    let tmp = temp_path(dir, prefix);
    let result = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        replace_file(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Like [`write_atomic`] but preserves the existing file's permissions when it
/// already exists (used for user-owned settings files that are not secrets).
pub fn write_atomic_preserve(path: &Path, data: &[u8], prefix: &str, default_mode: u32) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    reject_symlink(path)?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or(default_mode)
    };
    #[cfg(not(unix))]
    let _ = default_mode;
    let tmp = temp_path(dir, prefix);
    let result = (|| {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        set_mode(&tmp, mode);
        replace_file(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Home directory, honoring $HOME / %USERPROFILE% the way Go's os.UserHomeDir does.
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(p) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(p));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(p) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(p));
        }
    }
    dirs::home_dir()
}

/// Per-user config directory, matching Go's os.UserConfigDir:
/// %AppData% on Windows, ~/Library/Application Support on macOS,
/// $XDG_CONFIG_HOME or ~/.config elsewhere.
pub fn user_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        home_dir().map(|h| h.join("Library").join("Application Support"))
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(x));
        }
        home_dir().map(|h| h.join(".config"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("f.json");
        write_atomic(&p, b"one", "t").unwrap();
        write_atomic(&p, b"two", "t").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        let leftovers: Vec<_> = fs::read_dir(p.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1);
    }
}
