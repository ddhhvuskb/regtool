//! The only seam between core logic and the real registry.
//! Windows implementation lives in `backend_windows.rs`;
//! `MemoryBackend` serves tests and the non-Windows demo.
use super::model::*;
use std::collections::BTreeMap;

pub type RegResult<T> = Result<T, String>;

pub trait RegistryBackend: Send {
    fn list_subkeys(&self, path: &RegPath) -> RegResult<Vec<String>>;
    fn list_values(&self, path: &RegPath) -> RegResult<Vec<RegValue>>;
    fn get_value(&self, path: &RegPath, name: &str) -> RegResult<Option<ValueData>>;
    fn set_value(&mut self, path: &RegPath, name: &str, data: &ValueData) -> RegResult<()>;
    fn delete_value(&mut self, path: &RegPath, name: &str) -> RegResult<()>;
    fn create_key(&mut self, path: &RegPath) -> RegResult<()>;
    fn delete_key(&mut self, path: &RegPath) -> RegResult<()>;
    /// Rename a key in place (same parent). Target must not exist.
    fn rename_key(&mut self, from: &RegPath, to: &RegPath) -> RegResult<()>;
    fn key_exists(&self, path: &RegPath) -> bool;
    /// Key last-write time as epoch seconds (RegQueryInfoKey on Windows).
    /// This is the only timestamp the registry itself keeps; it says
    /// *when*, never *who*. None when unavailable.
    fn key_last_write(&self, _path: &RegPath) -> Option<i64> {
        None
    }
    /// 32/64-bit registry view (WOW64). Memory backend ignores it.
    fn set_wow64_32(&mut self, _on: bool) {}
    fn wow64_32(&self) -> bool {
        false
    }
}

/// Create the platform backend. Search threads build their own instance
/// so the UI thread never shares mutable registry state.
pub fn new_backend(wow64_32: bool) -> Box<dyn RegistryBackend> {
    #[cfg(windows)]
    {
        let mut b = super::backend_windows::WinBackend::new();
        b.set_wow64_32(wow64_32);
        Box::new(b)
    }
    #[cfg(not(windows))]
    {
        let _ = wow64_32;
        Box::new(MemoryBackend::demo())
    }
}

impl RegistryBackend for Box<dyn RegistryBackend> {
    fn list_subkeys(&self, p: &RegPath) -> RegResult<Vec<String>> {
        (**self).list_subkeys(p)
    }
    fn list_values(&self, p: &RegPath) -> RegResult<Vec<RegValue>> {
        (**self).list_values(p)
    }
    fn get_value(&self, p: &RegPath, n: &str) -> RegResult<Option<ValueData>> {
        (**self).get_value(p, n)
    }
    fn set_value(&mut self, p: &RegPath, n: &str, d: &ValueData) -> RegResult<()> {
        (**self).set_value(p, n, d)
    }
    fn delete_value(&mut self, p: &RegPath, n: &str) -> RegResult<()> {
        (**self).delete_value(p, n)
    }
    fn create_key(&mut self, p: &RegPath) -> RegResult<()> {
        (**self).create_key(p)
    }
    fn delete_key(&mut self, p: &RegPath) -> RegResult<()> {
        (**self).delete_key(p)
    }
    fn rename_key(&mut self, from: &RegPath, to: &RegPath) -> RegResult<()> {
        (**self).rename_key(from, to)
    }
    fn key_exists(&self, p: &RegPath) -> bool {
        (**self).key_exists(p)
    }
    fn key_last_write(&self, p: &RegPath) -> Option<i64> {
        (**self).key_last_write(p)
    }
    fn set_wow64_32(&mut self, on: bool) {
        (**self).set_wow64_32(on)
    }
    fn wow64_32(&self) -> bool {
        (**self).wow64_32()
    }
}

/// In-memory registry: full path -> values. Used by tests and demo mode;
/// on Windows the real backend is used, so this is test-only there.
#[derive(Default, Clone)]
#[cfg_attr(windows, allow(dead_code))]
pub struct MemoryBackend {
    pub keys: BTreeMap<String, BTreeMap<String, ValueData>>,
    /// Simulated last-write times (epoch secs) for tests/demo.
    pub last_write: BTreeMap<String, i64>,
}

#[cfg_attr(windows, allow(dead_code))]
impl MemoryBackend {
    pub fn demo() -> Self {
        let mut b = Self::default();
        for r in ROOTS {
            b.keys.insert(r.into(), BTreeMap::new());
        }
        let mut add = |p: &str, vals: Vec<(&str, ValueData)>| {
            b.keys.insert(
                p.into(),
                vals.into_iter().map(|(n, d)| (n.into(), d)).collect(),
            );
        };
        add("HKEY_CURRENT_USER\\Software", vec![]);
        add(
            "HKEY_CURRENT_USER\\Software\\RegToolDemo",
            vec![
                ("", ValueData::Sz("demo default".into())),
                ("Version", ValueData::Sz("0.2.0".into())),
                ("LaunchCount", ValueData::Dword(42)),
                ("BigNumber", ValueData::Qword(1234567890123)),
                (
                    "PathList",
                    ValueData::MultiSz(vec!["C:\\Tools".into(), "D:\\Data".into()]),
                ),
                ("Blob", ValueData::Binary(vec![0xde, 0xad, 0xbe, 0xef])),
            ],
        );
        add("HKEY_CURRENT_USER\\Software\\RegToolDemo\\Nested", vec![]);
        add("HKEY_LOCAL_MACHINE\\SOFTWARE", vec![]);
        add("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft", vec![]);
        add("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows", vec![]);
        add(
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion",
            vec![(
                "ProgramFilesDir",
                ValueData::ExpandSz("%ProgramFiles%".into()),
            )],
        );
        add("HKEY_LOCAL_MACHINE\\SYSTEM", vec![]);
        // Demo installed apps so trace/uninstall UI works off-Windows.
        add(
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            vec![],
        );
        add(
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DemoChat",
            vec![
                ("DisplayName", ValueData::Sz("DemoChat".into())),
                ("Publisher", ValueData::Sz("DemoSoft".into())),
                ("DisplayVersion", ValueData::Sz("3.2.1".into())),
                ("InstallDate", ValueData::Sz("20261210".into())),
                (
                    "InstallLocation",
                    ValueData::Sz("C:\\Program Files\\DemoChat".into()),
                ),
                (
                    "UninstallString",
                    ValueData::Sz("\"C:\\Program Files\\DemoChat\\uninstall.exe\"".into()),
                ),
            ],
        );
        add("HKEY_CURRENT_USER\\Software\\DemoSoft", vec![]);
        add(
            "HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat",
            vec![("Theme", ValueData::Sz("dark".into()))],
        );
        add(
            "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
            vec![(
                "DemoChat",
                ValueData::Sz("C:\\Program Files\\DemoChat\\DemoChat.exe".into()),
            )],
        );
        b.last_write.insert(
            "HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat".into(),
            1_766_000_000,
        );
        b.last_write.insert(
            "HKEY_CURRENT_USER\\Software\\RegToolDemo".into(),
            1_765_000_000,
        );
        b
    }
}

impl RegistryBackend for MemoryBackend {
    fn list_subkeys(&self, path: &RegPath) -> RegResult<Vec<String>> {
        if !self.key_exists(path) {
            return Err(format!("key not found: {path}"));
        }
        let prefix = format!("{}\\", path.0);
        let mut out: Vec<String> = Vec::new();
        for k in self.keys.keys() {
            if let Some(rest) = k.strip_prefix(&prefix) {
                let first = rest.split('\\').next().unwrap_or("");
                if !first.is_empty() && !out.iter().any(|x| x == first) {
                    out.push(first.into());
                }
            }
        }
        Ok(out)
    }

    fn list_values(&self, path: &RegPath) -> RegResult<Vec<RegValue>> {
        match self.keys.get(&path.0) {
            Some(m) => Ok(m
                .iter()
                .map(|(n, d)| RegValue {
                    name: n.clone(),
                    data: d.clone(),
                })
                .collect()),
            None => Err(format!("key not found: {path}")),
        }
    }

    fn get_value(&self, path: &RegPath, name: &str) -> RegResult<Option<ValueData>> {
        Ok(self.keys.get(&path.0).and_then(|m| m.get(name)).cloned())
    }

    fn set_value(&mut self, path: &RegPath, name: &str, data: &ValueData) -> RegResult<()> {
        self.keys
            .entry(path.0.clone())
            .or_default()
            .insert(name.into(), data.clone());
        Ok(())
    }

    fn delete_value(&mut self, path: &RegPath, name: &str) -> RegResult<()> {
        match self.keys.get_mut(&path.0) {
            Some(m) => {
                m.remove(name);
                Ok(())
            }
            None => Err(format!("key not found: {path}")),
        }
    }

    fn create_key(&mut self, path: &RegPath) -> RegResult<()> {
        // Create intermediate keys too, like RegCreateKeyEx.
        let mut cur = String::new();
        for seg in path.segments() {
            if !cur.is_empty() {
                cur.push('\\');
            }
            cur.push_str(seg);
            self.keys.entry(cur.clone()).or_default();
        }
        Ok(())
    }

    fn delete_key(&mut self, path: &RegPath) -> RegResult<()> {
        if path.is_root() {
            return Err("cannot delete root".into());
        }
        let prefix = format!("{}\\", path.0);
        self.keys
            .retain(|k, _| k != &path.0 && !k.starts_with(&prefix));
        Ok(())
    }

    fn rename_key(&mut self, from: &RegPath, to: &RegPath) -> RegResult<()> {
        if !self.key_exists(from) {
            return Err(format!("key not found: {from}"));
        }
        if self.key_exists(to) {
            return Err(format!("target exists: {to}"));
        }
        let prefix = format!("{}\\", from.0);
        let moved: Vec<String> = self
            .keys
            .keys()
            .filter(|k| *k == &from.0 || k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in moved {
            if let Some(vals) = self.keys.remove(&k) {
                let new_key = format!("{}{}", to.0, &k[from.0.len()..]);
                self.keys.insert(new_key, vals);
            }
        }
        Ok(())
    }

    fn key_exists(&self, path: &RegPath) -> bool {
        self.keys.contains_key(&path.0)
    }

    fn key_last_write(&self, path: &RegPath) -> Option<i64> {
        self.last_write.get(&path.0).copied()
    }
}
