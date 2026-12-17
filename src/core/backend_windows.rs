//! Windows registry backend (winreg). Compiled only on Windows;
//! cross-checked with `cargo check --target x86_64-pc-windows-gnu`.
#![cfg(windows)]

use super::backend::{RegResult, RegistryBackend};
use super::model::*;

pub struct WinBackend {
    wow64_32: bool,
}

impl WinBackend {
    pub fn new() -> Self {
        Self { wow64_32: false }
    }

    fn split(path: &RegPath) -> RegResult<(winreg::HKEY, &str)> {
        use winreg::enums::*;
        let (root_name, rest) = match path.0.split_once('\\') {
            Some((r, rest)) => (r, rest),
            None => (path.0.as_str(), ""),
        };
        let root = match root_name {
            "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
            "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
            "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
            "HKEY_USERS" => HKEY_USERS,
            "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
            other => return Err(format!("unknown root {other}")),
        };
        Ok((root, rest))
    }

    fn flags(&self, write: bool) -> u32 {
        use winreg::enums::*;
        let mut flags = if write { KEY_ALL_ACCESS } else { KEY_READ };
        if self.wow64_32 {
            flags |= KEY_WOW64_32KEY;
        }
        flags
    }

    /// Open an existing key. Never creates anything.
    fn open(&self, path: &RegPath, write: bool) -> RegResult<winreg::RegKey> {
        let (root, rest) = Self::split(path)?;
        let hive = winreg::RegKey::predef(root);
        if rest.is_empty() {
            return Ok(hive);
        }
        hive.open_subkey_with_flags(rest, self.flags(write))
            .map_err(|e| e.to_string())
    }

    /// Open or create a key (write paths only).
    fn open_or_create(&self, path: &RegPath) -> RegResult<winreg::RegKey> {
        let (root, rest) = Self::split(path)?;
        let hive = winreg::RegKey::predef(root);
        if rest.is_empty() {
            return Ok(hive);
        }
        hive.create_subkey_with_flags(rest, self.flags(true))
            .map(|(k, _)| k)
            .map_err(|e| e.to_string())
    }
}

impl RegistryBackend for WinBackend {
    fn set_wow64_32(&mut self, on: bool) {
        self.wow64_32 = on;
    }
    fn wow64_32(&self) -> bool {
        self.wow64_32
    }

    fn list_subkeys(&self, path: &RegPath) -> RegResult<Vec<String>> {
        let k = self.open(path, false)?;
        Ok(k.enum_keys().filter_map(|r| r.ok()).collect())
    }

    fn list_values(&self, path: &RegPath) -> RegResult<Vec<RegValue>> {
        let k = self.open(path, false)?;
        let mut out = Vec::new();
        for (name, v) in k.enum_values().flatten() {
            out.push(RegValue {
                name,
                data: from_win(&v),
            });
        }
        // Default value first, then alphabetical — stable grid order.
        out.sort_by(|a, b| {
            a.name
                .is_empty()
                .cmp(&b.name.is_empty())
                .reverse()
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    fn get_value(&self, path: &RegPath, name: &str) -> RegResult<Option<ValueData>> {
        let k = self.open(path, false)?;
        Ok(k.get_raw_value(name).ok().map(|v| from_win(&v)))
    }

    fn set_value(&mut self, path: &RegPath, name: &str, data: &ValueData) -> RegResult<()> {
        let k = self.open_or_create(path)?;
        k.set_raw_value(name, &to_win(data))
            .map_err(|e| e.to_string())
    }

    fn delete_value(&mut self, path: &RegPath, name: &str) -> RegResult<()> {
        self.open(path, true)?
            .delete_value(name)
            .map_err(|e| e.to_string())
    }

    fn create_key(&mut self, path: &RegPath) -> RegResult<()> {
        self.open_or_create(path).map(|_| ())
    }

    fn delete_key(&mut self, path: &RegPath) -> RegResult<()> {
        let parent = path.parent().ok_or("cannot delete root")?;
        self.open(&parent, true)?
            .delete_subkey_all(path.name())
            .map_err(|e| e.to_string())
    }

    fn rename_key(&mut self, from: &RegPath, to: &RegPath) -> RegResult<()> {
        // RegRenameKey renames a subkey of an open key, same parent only.
        let parent = from.parent().ok_or("cannot rename root")?;
        if to.parent().as_ref() != Some(&parent) {
            return Err("rename must stay under the same parent".into());
        }
        if self.key_exists(to) {
            return Err(format!("target exists: {to}"));
        }
        let parent_key = self.open(&parent, true)?;
        use std::os::windows::ffi::OsStrExt;
        let wide =
            |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain([0]).collect() };
        let old = wide(from.name());
        let new = wide(to.name());
        let status = unsafe {
            windows_sys::Win32::System::Registry::RegRenameKey(
                parent_key.raw_handle() as windows_sys::Win32::Foundation::HANDLE,
                old.as_ptr(),
                new.as_ptr(),
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("RegRenameKey failed (error {status})"))
        }
    }

    fn key_exists(&self, path: &RegPath) -> bool {
        self.open(path, false).is_ok()
    }

    fn key_last_write(&self, path: &RegPath) -> Option<i64> {
        let key = self.open(path, false).ok()?;
        let mut ft = windows_sys::Win32::Foundation::FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        // RegQueryInfoKeyW: only the last-write FILETIME is wanted.
        let status = unsafe {
            windows_sys::Win32::System::Registry::RegQueryInfoKeyW(
                key.raw_handle() as windows_sys::Win32::Foundation::HANDLE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut ft,
            )
        };
        if status != 0 {
            return None;
        }
        // FILETIME: 100ns ticks since 1601-01-01 -> Unix epoch seconds.
        let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        let secs = ticks / 10_000_000;
        secs.checked_sub(11_644_473_600).map(|s| s as i64)
    }
}

fn from_win(v: &winreg::RegValue) -> ValueData {
    use winreg::enums::*;
    match v.vtype {
        REG_SZ => ValueData::Sz(decode_utf16(&v.bytes)),
        REG_EXPAND_SZ => ValueData::ExpandSz(decode_utf16(&v.bytes)),
        REG_MULTI_SZ => ValueData::MultiSz(
            decode_utf16(&v.bytes)
                .split('\0')
                .filter(|s| !s.is_empty())
                .map(|s| s.into())
                .collect(),
        ),
        REG_DWORD => {
            let mut b = [0u8; 4];
            let n = v.bytes.len().min(4);
            b[..n].copy_from_slice(&v.bytes[..n]);
            ValueData::Dword(u32::from_le_bytes(b))
        }
        REG_QWORD => {
            let mut b = [0u8; 8];
            let n = v.bytes.len().min(8);
            b[..n].copy_from_slice(&v.bytes[..n]);
            ValueData::Qword(u64::from_le_bytes(b))
        }
        REG_NONE => ValueData::None,
        // REG_BINARY and anything exotic: preserve raw bytes.
        _ => ValueData::Binary(v.bytes.clone()),
    }
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_string()
}

fn encode_utf16(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(|u| u.to_le_bytes())
        .collect()
}

fn to_win(d: &ValueData) -> winreg::RegValue {
    use winreg::enums::*;
    let (vtype, bytes) = match d {
        ValueData::Sz(s) => (REG_SZ, encode_utf16(s)),
        ValueData::ExpandSz(s) => (REG_EXPAND_SZ, encode_utf16(s)),
        ValueData::MultiSz(v) => (REG_MULTI_SZ, encode_utf16(&v.join("\0"))),
        ValueData::Dword(n) => (REG_DWORD, n.to_le_bytes().to_vec()),
        ValueData::Qword(n) => (REG_QWORD, n.to_le_bytes().to_vec()),
        ValueData::Binary(b) => (REG_BINARY, b.clone()),
        ValueData::None => (REG_NONE, Vec::new()),
    };
    winreg::RegValue { bytes, vtype }
}
