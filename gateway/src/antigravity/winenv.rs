//! The per-user environment (HKCU\Environment) through the Win32 registry
//! API, without spawning PowerShell. After a change, WM_SETTINGCHANGE is
//! broadcast so Explorer hands the new values to programs it starts.

use anyhow::{Result, bail};

type Hkey = isize;

// (HKEY)(ULONG_PTR)(LONG)0x80000001, sign-extended like the Windows headers.
const HKEY_CURRENT_USER: Hkey = 0x8000_0001_u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_MORE_DATA: i32 = 234;
const HWND_BROADCAST: isize = 0xffff;
const WM_SETTINGCHANGE: u32 = 0x001A;
const SMTO_ABORTIFHUNG: u32 = 0x0002;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(key: Hkey, sub_key: *const u16, options: u32, sam: u32, result: *mut Hkey) -> i32;
    fn RegQueryValueExW(key: Hkey, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, len: *mut u32) -> i32;
    fn RegSetValueExW(key: Hkey, name: *const u16, reserved: u32, kind: u32, data: *const u8, len: u32) -> i32;
    fn RegDeleteValueW(key: Hkey, name: *const u16) -> i32;
    fn RegCloseKey(key: Hkey) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SendMessageTimeoutW(hwnd: isize, msg: u32, wparam: usize, lparam: isize, flags: u32, timeout: u32, result: *mut usize) -> isize;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// An open HKCU\Environment key, closed on drop.
struct EnvKey(Hkey);

impl EnvKey {
    fn open(access: u32) -> Result<Self> {
        let sub = wide("Environment");
        let mut key: Hkey = 0;
        // SAFETY: `sub` is NUL-terminated and outlives the call; `key` is a valid out pointer.
        let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, access, &mut key) };
        if rc != ERROR_SUCCESS {
            bail!("open HKCU\\Environment: Windows error {rc}");
        }
        Ok(Self(key))
    }
}

impl Drop for EnvKey {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful RegOpenKeyExW and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// Reads a string value; `None` when it does not exist.
pub(crate) fn get(name: &str) -> Result<Option<String>> {
    let key = EnvKey::open(KEY_QUERY_VALUE)?;
    let wname = wide(name);
    let mut buf: Vec<u16> = vec![0; 256];
    loop {
        let mut kind = 0u32;
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `len` bytes; all pointers are valid for the call.
        let rc = unsafe { RegQueryValueExW(key.0, wname.as_ptr(), std::ptr::null_mut(), &mut kind, buf.as_mut_ptr().cast(), &mut len) };
        match rc {
            ERROR_SUCCESS => {
                if kind != REG_SZ && kind != REG_EXPAND_SZ {
                    return Ok(None);
                }
                let mut chars = &buf[..(len as usize / 2).min(buf.len())];
                while let [rest @ .., 0] = chars {
                    chars = rest;
                }
                return Ok(Some(String::from_utf16_lossy(chars)));
            }
            ERROR_FILE_NOT_FOUND => return Ok(None),
            ERROR_MORE_DATA => buf.resize((len as usize).div_ceil(2) + 1, 0),
            rc => bail!("read {name} from HKCU\\Environment: Windows error {rc}"),
        }
    }
}

/// Sets (`Some`) or deletes (`None`) values, then tells running programs.
pub(crate) fn set_all(changes: &[(String, Option<String>)]) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let key = EnvKey::open(KEY_SET_VALUE)?;
    for (name, value) in changes {
        let wname = wide(name);
        let rc = match value {
            Some(v) => {
                let data = wide(v);
                // SAFETY: `data` is a NUL-terminated UTF-16 buffer of the stated byte length.
                unsafe { RegSetValueExW(key.0, wname.as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) }
            }
            // SAFETY: `wname` is NUL-terminated and outlives the call.
            None => match unsafe { RegDeleteValueW(key.0, wname.as_ptr()) } {
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                rc => rc,
            },
        };
        if rc != ERROR_SUCCESS {
            bail!("write {name} to HKCU\\Environment: Windows error {rc}");
        }
    }
    drop(key);
    broadcast_change();
    Ok(())
}

fn broadcast_change() {
    let area = wide("Environment");
    let mut result = 0usize;
    // SAFETY: `area` is NUL-terminated and outlives the call; the timeout keeps
    // a hung window from blocking us for more than a few seconds.
    unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, area.as_ptr() as isize, SMTO_ABORTIFHUNG, 3000, &mut result) };
}
