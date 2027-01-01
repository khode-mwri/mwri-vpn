use super::{
    EngineAdapter, EngineError, EngineHealth, HealthStatus, LocalProxyEndpoint, ProxyProtocol,
};
use crate::process_supervisor::{resolve_core_path, SupervisedProcess};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

/// Dedicated WARP method settings. The licence is a secret: it is never
/// serialized back to the UI and must never be written to logs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct WarpSettings {
    pub bind_addr: SocketAddr,
    /// `None` means warp-plus picks a random endpoint.
    pub endpoint: Option<SocketAddr>,
    pub dns: IpAddr,
    pub ipv6: bool,
    pub gool: bool,
    #[serde(skip_serializing)]
    pub warp_plus_license: Option<String>,
}

impl std::fmt::Debug for WarpSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WarpSettings")
            .field("bind_addr", &self.bind_addr)
            .field("endpoint", &self.endpoint)
            .field("dns", &self.dns)
            .field("ipv6", &self.ipv6)
            .field("gool", &self.gool)
            .field(
                "warp_plus_license",
                &self.warp_plus_license.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl Default for WarpSettings {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:8086".parse().expect("static bind addr"),
            endpoint: None,
            dns: "1.1.1.1".parse().expect("static dns"),
            ipv6: false,
            gool: false,
            warp_plus_license: None,
        }
    }
}

impl WarpSettings {
    fn args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            "--bind".into(),
            self.bind_addr.to_string().into(),
            "--dns".into(),
            self.dns.to_string().into(),
        ];
        if let Some(endpoint) = self.endpoint {
            args.push("--endpoint".into());
            args.push(endpoint.to_string().into());
        }
        if self.ipv6 {
            args.push("-6".into());
        } else {
            args.push("-4".into());
        }
        if self.gool {
            args.push("--gool".into());
        }
        if let Some(license) = self
            .warp_plus_license
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            args.push("--key".into());
            args.push(license.into());
        }
        args
    }
}

pub struct WarpPlusAdapter {
    explicit_core_path: Option<PathBuf>,
    process: Option<SupervisedProcess>,
    endpoint: Option<LocalProxyEndpoint>,
}

impl WarpPlusAdapter {
    pub fn new(explicit_core_path: Option<PathBuf>) -> Self {
        Self {
            explicit_core_path,
            process: None,
            endpoint: None,
        }
    }

    fn core_file_name() -> &'static str {
        if cfg!(windows) {
            "warp-plus/warp-plus.exe"
        } else {
            "warp-plus/warp-plus"
        }
    }
}

impl EngineAdapter for WarpPlusAdapter {
    type Settings = WarpSettings;

    fn method_id(&self) -> &'static str {
        "warp"
    }

    fn validate(&self, settings: &WarpSettings) -> Result<(), EngineError> {
        if !settings.bind_addr.ip().is_loopback() {
            return Err(EngineError::InvalidSettings(
                "bind address must be loopback".into(),
            ));
        }
        if settings.bind_addr.port() == 0 {
            return Err(EngineError::InvalidSettings(
                "bind port must not be 0".into(),
            ));
        }
        if let Some(endpoint) = settings.endpoint {
            if endpoint.port() == 0 {
                return Err(EngineError::InvalidSettings(
                    "endpoint port must not be 0".into(),
                ));
            }
        }
        if settings.dns.is_unspecified() {
            return Err(EngineError::InvalidSettings(
                "dns must not be unspecified".into(),
            ));
        }
        Ok(())
    }

    fn start(&mut self, settings: &WarpSettings) -> Result<LocalProxyEndpoint, EngineError> {
        self.validate(settings)?;
        self.stop()?;
        let core_path = resolve_core_path(
            self.explicit_core_path.clone(),
            Self::core_file_name(),
        )
        .ok_or_else(|| {
            EngineError::CoreMissing(format!(
                "{} not found beside the app or in MWRI_VPN_CORES_DIR",
                Self::core_file_name()
            ))
        })?;
        // Preflight: a foreign listener on the bind port must not be
        // mistaken for our core later.
        match TcpListener::bind(settings.bind_addr) {
            Ok(listener) => drop(listener),
            Err(err) => {
                return Err(EngineError::StartFailed(format!(
                    "local bind {} is unavailable: {err}",
                    settings.bind_addr
                )));
            }
        }
        let working_dir = core_path
            .parent()
            .map(|path| path.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let process = SupervisedProcess::spawn(&core_path, &settings.args(), &working_dir)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let endpoint = LocalProxyEndpoint {
            protocol: ProxyProtocol::Socks5,
            addr: settings.bind_addr,
        };
        self.process = Some(process);
        self.endpoint = Some(endpoint.clone());
        Ok(endpoint)
    }

    fn health(&mut self) -> EngineHealth {
        let Some(process) = self.process.as_mut() else {
            return EngineHealth {
                status: HealthStatus::Stopped,
                endpoint: None,
                detail: None,
            };
        };
        if let Some(detail) = process.exit_detail() {
            return EngineHealth {
                status: HealthStatus::Unhealthy,
                endpoint: self.endpoint.clone(),
                detail: Some(detail),
            };
        }
        let Some(endpoint) = self.endpoint.clone() else {
            return EngineHealth {
                status: HealthStatus::Starting,
                endpoint: None,
                detail: None,
            };
        };
        if socks5_handshake(endpoint.addr) {
            EngineHealth {
                status: HealthStatus::Ready,
                endpoint: Some(endpoint),
                detail: None,
            }
        } else {
            EngineHealth {
                status: HealthStatus::Starting,
                endpoint: Some(endpoint),
                detail: Some("local SOCKS5 handshake not ready yet".into()),
            }
        }
    }

    fn stop(&mut self) -> Result<(), EngineError> {
        self.endpoint = None;
        if let Some(mut process) = self.process.take() {
            process
                .stop()
                .map_err(|err| EngineError::StopFailed(err.to_string()))?;
        }
        Ok(())
    }
}

fn socks5_handshake(addr: SocketAddr) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    if stream.write_all(&[0x05, 0x01, 0x00]).is_err() {
        return false;
    }
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).is_ok() && reply == [0x05, 0x00]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_args_use_loopback_socks_and_ipv4() {
        let args: Vec<String> = WarpSettings::default()
            .args()
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|pair| pair == ["--bind", "127.0.0.1:8086"]));
        assert!(args.iter().any(|arg| arg == "-4"));
        assert!(!args.iter().any(|arg| arg == "--key"));
    }

    #[test]
    fn non_loopback_bind_is_rejected() {
        let adapter = WarpPlusAdapter::new(None);
        let settings = WarpSettings {
            bind_addr: "0.0.0.0:8086".parse().unwrap(),
            ..WarpSettings::default()
        };
        assert!(adapter.validate(&settings).is_err());
    }

    #[test]
    fn licence_is_not_serialized() {
        let settings = WarpSettings {
            warp_plus_license: Some("secret-value".into()),
            ..WarpSettings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(!json.contains("secret-value"));
    }
}
