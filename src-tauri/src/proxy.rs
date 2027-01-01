use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// One raw registry value, preserving its type (REG_SZ, REG_EXPAND_SZ,
/// REG_DWORD, ...) so restore is byte-exact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawRegValue {
    pub vtype: u32,
    pub bytes: Vec<u8>,
}

impl RawRegValue {
    pub fn dword(value: u32) -> Self {
        Self { vtype: 4, bytes: value.to_le_bytes().to_vec() }
    }
    pub fn string(value: &str) -> Self {
        let mut bytes: Vec<u8> = value.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        bytes.extend_from_slice(&[0, 0]);
        Self { vtype: 1, bytes }
    }
    pub fn as_dword(&self) -> Option<u32> {
        if self.vtype != 4 {
            return None;
        }
        let bytes: [u8; 4] = self.bytes.clone().try_into().ok()?;
        Some(u32::from_le_bytes(bytes))
    }
    pub fn as_string(&self) -> Option<String> {
        if self.vtype != 1 && self.vtype != 2 { return None; }
        let units: Vec<u16> = self.bytes.chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        let text = String::from_utf16(&units).ok()?;
        Some(text.trim_end_matches('\0').to_string())
    }
}

/// Exact previous Windows Internet Settings values. `None` means the value
/// did not exist and must be deleted again on restore.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxySettings {
    pub proxy_enable: Option<RawRegValue>,
    pub proxy_server: Option<RawRegValue>,
    pub proxy_override: Option<RawRegValue>,
    pub auto_config_url: Option<RawRegValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProxyJournal {
    schema_version: u32,
    operation_id: u64,
    created_at_unix_ms: u64,
    previous: ProxySettings,
    applied: ProxySettings,
}

#[derive(Debug)]
pub enum ProxyError {
    Backend(String),
    Journal(String),
    ChangedByUser,
}

impl fmt::Display for ProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend(msg) => write!(f, "system proxy backend failed: {msg}"),
            Self::Journal(msg) => write!(f, "system proxy journal failed: {msg}"),
            Self::ChangedByUser => {
                write!(f, "system proxy was changed outside Mwri VPN; not overwriting it")
            }
        }
    }
}

impl std::error::Error for ProxyError {}

pub trait ProxyBackend {
    fn read(&self) -> Result<ProxySettings, ProxyError>;
    fn write(&self, settings: &ProxySettings) -> Result<(), ProxyError>;
}

pub struct ProxyManager<B: ProxyBackend> {
    backend: B,
    journal_path: PathBuf,
}

impl<B: ProxyBackend> ProxyManager<B> {
    pub fn new(backend: B, journal_path: PathBuf) -> Self {
        Self {
            backend,
            journal_path,
        }
    }

    /// Applies the Mwri VPN proxy transactionally: journal first, write second,
    /// read back and verify last.
    pub fn apply(&self, operation_id: u64, proxy_server: &str) -> Result<(), ProxyError> {
        if self.journal_path.exists() {
            return Err(ProxyError::Journal(
                "an earlier proxy journal still exists; restore it first".into(),
            ));
        }
        let previous = self.backend.read()?;
        let applied = ProxySettings {
            proxy_enable: Some(RawRegValue::dword(1)),
            proxy_server: Some(RawRegValue::string(proxy_server)),
            proxy_override: previous.proxy_override.clone(),
            auto_config_url: None,
        };
        let journal = ProxyJournal {
            schema_version: 1,
            operation_id,
            created_at_unix_ms: now_unix_ms(),
            previous: previous.clone(),
            applied: applied.clone(),
        };
        write_json_atomic(&self.journal_path, &journal)?;
        let outcome = self.backend.write(&applied).and_then(|()| {
            let read_back = self.backend.read()?;
            if read_back == applied {
                Ok(())
            } else {
                Err(ProxyError::Backend(
                    "proxy read-back did not match the applied value".into(),
                ))
            }
        });
        if let Err(err) = outcome {
            // Roll back before dropping the journal; only delete the journal
            // after a verified restore.
            if self.backend.write(&previous).is_ok()
                && self.backend.read().map(|now| now == previous).unwrap_or(false)
            {
                let _ = std::fs::remove_file(&self.journal_path);
            }
            return Err(err);
        }
        Ok(())
    }

    /// Restores the exact previous settings. If the current proxy no longer
    /// matches what Mwri VPN applied, the user changed it and we do not touch it.
    pub fn restore(&self) -> Result<bool, ProxyError> {
        let Some(journal) = self.read_journal()? else {
            return Ok(false);
        };
        let current = self.backend.read()?;
        if current != journal.applied {
            return Err(ProxyError::ChangedByUser);
        }
        self.backend.write(&journal.previous)?;
        if self.backend.read()? != journal.previous {
            return Err(ProxyError::Backend(
                "proxy restore read-back did not match the previous value".into(),
            ));
        }
        std::fs::remove_file(&self.journal_path)
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
        Ok(true)
    }

    /// Explicit user resolution when restore() reported ChangedByUser:
    /// `force_restore` writes the journaled previous settings anyway;
    /// otherwise the current settings are kept and the journal dropped.
    pub fn resolve(&self, force_restore: bool) -> Result<bool, ProxyError> {
        let Some(journal) = self.read_journal()? else {
            return Ok(false);
        };
        if force_restore {
            self.backend.write(&journal.previous)?;
            if self.backend.read()? != journal.previous {
                return Err(ProxyError::Backend(
                    "proxy restore read-back did not match the previous value".into(),
                ));
            }
        }
        std::fs::remove_file(&self.journal_path)
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
        Ok(true)
    }

    pub fn has_journal(&self) -> bool {
        self.journal_path.exists()
    }

    fn read_journal(&self) -> Result<Option<ProxyJournal>, ProxyError> {
        if !self.journal_path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&self.journal_path)
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
        let journal: ProxyJournal = serde_json::from_str(&text)
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
        if journal.schema_version != 1 {
            return Err(ProxyError::Journal(format!(
                "unsupported proxy journal schema {}",
                journal.schema_version
            )));
        }
        Ok(Some(journal))
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), ProxyError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(value)
        .map_err(|err| ProxyError::Journal(err.to_string()))?;
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp_path)
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
        file.write_all(text.as_bytes())
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
        file.sync_all()
            .map_err(|err| ProxyError::Journal(err.to_string()))?;
    }
    std::fs::rename(&tmp_path, path).map_err(|err| ProxyError::Journal(err.to_string()))?;
    Ok(())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
pub struct WindowsProxyBackend;

#[cfg(windows)]
impl ProxyBackend for WindowsProxyBackend {
    fn read(&self) -> Result<ProxySettings, ProxyError> {
        let key = open_internet_settings()?;
        Ok(ProxySettings {
            proxy_enable: read_raw(&key, "ProxyEnable")?,
            proxy_server: read_raw(&key, "ProxyServer")?,
            proxy_override: read_raw(&key, "ProxyOverride")?,
            auto_config_url: read_raw(&key, "AutoConfigURL")?,
        })
    }

    fn write(&self, settings: &ProxySettings) -> Result<(), ProxyError> {
        let key = open_internet_settings()?;
        write_raw(&key, "ProxyEnable", settings.proxy_enable.as_ref())?;
        write_raw(&key, "ProxyServer", settings.proxy_server.as_ref())?;
        write_raw(&key, "ProxyOverride", settings.proxy_override.as_ref())?;
        write_raw(&key, "AutoConfigURL", settings.auto_config_url.as_ref())?;
        notify_internet_settings_changed();
        Ok(())
    }
}

#[cfg(windows)]
fn open_internet_settings() -> Result<winreg::RegKey, ProxyError> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_READ | KEY_WRITE,
        )
        .map_err(|err| ProxyError::Backend(err.to_string()))
}

#[cfg(windows)]
fn read_raw(key: &winreg::RegKey, name: &str) -> Result<Option<RawRegValue>, ProxyError> {
    match key.get_raw_value(name) {
        Ok(value) => Ok(Some(RawRegValue {
            vtype: value.vtype as u32,
            bytes: value.bytes,
        })),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ProxyError::Backend(err.to_string())),
    }
}

#[cfg(windows)]
fn write_raw(
    key: &winreg::RegKey,
    name: &str,
    value: Option<&RawRegValue>,
) -> Result<(), ProxyError> {
    match value {
        Some(value) => {
            let raw = winreg::RegValue {
                bytes: value.bytes.clone(),
                vtype: reg_type_from_u32(value.vtype),
            };
            key.set_raw_value(name, &raw)
                .map_err(|err| ProxyError::Backend(err.to_string()))
        }
        None => match key.delete_value(name) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(ProxyError::Backend(err.to_string())),
        },
    }
}

#[cfg(windows)]
fn reg_type_from_u32(vtype: u32) -> winreg::enums::RegType {
    use winreg::enums::RegType::*;
    match vtype {
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        7 => REG_MULTI_SZ,
        11 => REG_QWORD,
        _ => REG_NONE,
    }
}

#[cfg(windows)]
fn notify_internet_settings_changed() {
    use windows_sys::Win32::Networking::WinInet::{
        InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    };
    unsafe {
        InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            std::ptr::null_mut(),
            0,
        );
        InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_REFRESH,
            std::ptr::null_mut(),
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct MemoryBackend {
        settings: RefCell<ProxySettings>,
    }

    impl ProxyBackend for MemoryBackend {
        fn read(&self) -> Result<ProxySettings, ProxyError> {
            Ok(self.settings.borrow().clone())
        }

        fn write(&self, settings: &ProxySettings) -> Result<(), ProxyError> {
            *self.settings.borrow_mut() = settings.clone();
            Ok(())
        }
    }

    fn temp_journal(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("mwri-vpn-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn apply_then_restore_returns_exact_previous_settings() {
        let previous = ProxySettings {
            proxy_enable: Some(RawRegValue::dword(1)),
            proxy_server: Some(RawRegValue::string("127.0.0.1:9999")),
            proxy_override: Some(RawRegValue::string("<local>")),
            auto_config_url: Some(RawRegValue::string("https://example.invalid/proxy.pac")),
        };
        let manager = ProxyManager::new(
            MemoryBackend {
                settings: RefCell::new(previous.clone()),
            },
            temp_journal("restore"),
        );
        manager.apply(7, "socks=127.0.0.1:8086").unwrap();
        assert_eq!(
            manager.backend.read().unwrap().proxy_server
                .as_ref().and_then(|value| value.as_string()).as_deref(),
            Some("socks=127.0.0.1:8086")
        );
        assert!(manager.restore().unwrap());
        assert_eq!(manager.backend.read().unwrap(), previous);
        assert!(!manager.has_journal());
    }

    #[test]
    fn manual_user_change_is_not_overwritten() {
        let manager = ProxyManager::new(
            MemoryBackend {
                settings: RefCell::new(ProxySettings::default()),
            },
            temp_journal("manual"),
        );
        manager.apply(8, "socks=127.0.0.1:8086").unwrap();
        manager
            .backend
            .write(&ProxySettings {
                proxy_enable: Some(RawRegValue::dword(1)),
                proxy_server: Some(RawRegValue::string("127.0.0.1:1234")),
                ..ProxySettings::default()
            })
            .unwrap();
        assert!(matches!(manager.restore(), Err(ProxyError::ChangedByUser)));
        assert!(manager.has_journal());
        let _ = std::fs::remove_file(&manager.journal_path);
    }
}
