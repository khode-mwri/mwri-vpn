use super::{
    socks5_handshake, validate_loopback, EngineAdapter, EngineError, EngineHealth, HealthStatus,
    LocalProxyEndpoint, ProxyProtocol,
};
use crate::process_supervisor::{resolve_core_path, SupervisedProcess};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

/// Aether method settings (MASQUE / WireGuard WARP, gool, mim).
/// Dedicated to this method; nothing here is shared with other methods.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct AetherSettings {
    pub bind_addr: SocketAddr,
    /// "masque" (HTTP/3), "masque-http2", "wireguard", "gool",
    /// "gool-classic" or "mim".
    pub mode: String,
    pub masque_sni: Option<String>,
    pub exit_loc: Option<String>,
    pub fragment: bool,
}

impl Default for AetherSettings {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:1819".parse().expect("static bind addr"),
            mode: "masque".into(),
            masque_sni: None,
            exit_loc: None,
            fragment: false,
        }
    }
}

impl AetherSettings {
    fn args(&self) -> Result<Vec<OsString>, EngineError> {
        let mut args: Vec<OsString> = vec!["--bind".into(), self.bind_addr.to_string().into()];
        match self.mode.as_str() {
            "masque" => args.push("--masque".into()),
            "masque-http2" => {
                args.push("--masque".into());
                args.push("--masque-http2".into());
            }
            "wireguard" => args.push("--protocol".into()),
            "gool" => args.push("--gool".into()),
            "gool-classic" => args.push("--gool-classic".into()),
            "mim" => args.push("--mim".into()),
            other => {
                return Err(EngineError::InvalidSettings(format!(
                    "unknown aether mode: {other}"
                )))
            }
        }
        if self.mode == "wireguard" {
            args.push("warp".into());
        }
        if let Some(sni) = self.masque_sni.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            args.push("--masque-sni".into());
            args.push(sni.into());
        }
        if let Some(loc) = self.exit_loc.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            args.push("--exit-loc".into());
            args.push(loc.into());
        }
        if self.fragment {
            args.push("--fragment".into());
        }
        Ok(args)
    }
}

/// Psiphon method settings. In v1 the engine is the Psiphon client inside
/// Aether's pt/ folder, driven through Aether's --psiphon-only mode; the
/// method still has its own settings, process and port.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct PsiphonSettings {
    pub bind_addr: SocketAddr,
    pub region: Option<String>,
    /// "cdn" (fronted meek only) or "direct"; None = Aether default.
    pub mode: Option<String>,
}

impl Default for PsiphonSettings {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:18087".parse().expect("static bind addr"),
            region: None,
            mode: None,
        }
    }
}

impl PsiphonSettings {
    fn args(&self) -> Result<Vec<OsString>, EngineError> {
        let mut args: Vec<OsString> = vec![
            "--psiphon-only".into(),
            "--bind".into(),
            self.bind_addr.to_string().into(),
        ];
        if let Some(region) = self.region.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            if region.len() != 2 || !region.chars().all(|c| c.is_ascii_alphabetic()) {
                return Err(EngineError::InvalidSettings(
                    "psiphon region must be a 2-letter country code".into(),
                ));
            }
            args.push("--psiphon-region".into());
            args.push(region.to_ascii_uppercase().into());
        }
        if let Some(mode) = self.mode.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            if mode != "cdn" && mode != "direct" {
                return Err(EngineError::InvalidSettings(format!(
                    "unknown psiphon mode: {mode}"
                )));
            }
            args.push("--psiphon-mode".into());
            args.push(mode.into());
        }
        Ok(args)
    }
}

pub struct AetherAdapter {
    explicit_core_path: Option<PathBuf>,
    process: Option<SupervisedProcess>,
    endpoint: Option<LocalProxyEndpoint>,
    method: &'static str,
}

impl AetherAdapter {
    pub fn new(explicit_core_path: Option<PathBuf>) -> Self {
        Self { explicit_core_path, process: None, endpoint: None, method: "aether" }
    }
    pub fn psiphon(explicit_core_path: Option<PathBuf>) -> Self {
        Self { explicit_core_path, process: None, endpoint: None, method: "psiphon" }
    }
    fn spawn(&mut self, bind: SocketAddr, args: Vec<OsString>) -> Result<LocalProxyEndpoint, EngineError> {
        self.stop()?;
        let file = if cfg!(windows) { "aether/aether.exe" } else { "aether/aether" };
        let core_path = resolve_core_path(self.explicit_core_path.clone(), file).ok_or_else(|| {
            EngineError::CoreMissing(format!("{file} not found under cores/ or MWRI_VPN_CORES_DIR"))
        })?;
        super::preflight_bind(bind)?;
        let working_dir = core_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        let process = SupervisedProcess::spawn(&core_path, &args, &working_dir)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let endpoint = LocalProxyEndpoint { protocol: ProxyProtocol::Socks5, addr: bind };
        self.process = Some(process);
        self.endpoint = Some(endpoint.clone());
        Ok(endpoint)
    }
    fn health_inner(&mut self) -> EngineHealth {
        super::process_health(&mut self.process, &self.endpoint, socks5_handshake)
    }
}

impl EngineAdapter for AetherAdapter {
    type Settings = AetherSettings;
    fn method_id(&self) -> &'static str { self.method }
    fn validate(&self, settings: &AetherSettings) -> Result<(), EngineError> {
        validate_loopback(settings.bind_addr)?;
        settings.args().map(|_| ())
    }
    fn start(&mut self, settings: &AetherSettings) -> Result<LocalProxyEndpoint, EngineError> {
        self.validate(settings)?;
        self.spawn(settings.bind_addr, settings.args()?)
    }
    fn health(&mut self) -> EngineHealth { self.health_inner() }
    fn stop(&mut self) -> Result<(), EngineError> {
        self.endpoint = None;
        if let Some(mut p) = self.process.take() {
            p.stop().map_err(|err| EngineError::StopFailed(err.to_string()))?;
        }
        Ok(())
    }
}

/// Psiphon runs the same binary with different settings, so it gets its own
/// adapter type and its own process/port; an Aether failure takes both
/// methods down and parallel testing must treat them as correlated.
pub struct PsiphonAdapter {
    inner: AetherAdapter,
}

impl PsiphonAdapter {
    pub fn new(explicit_core_path: Option<PathBuf>) -> Self {
        Self { inner: AetherAdapter::psiphon(explicit_core_path) }
    }
}

impl EngineAdapter for PsiphonAdapter {
    type Settings = PsiphonSettings;
    fn method_id(&self) -> &'static str { "psiphon" }
    fn validate(&self, settings: &PsiphonSettings) -> Result<(), EngineError> {
        validate_loopback(settings.bind_addr)?;
        settings.args().map(|_| ())
    }
    fn start(&mut self, settings: &PsiphonSettings) -> Result<LocalProxyEndpoint, EngineError> {
        self.validate(settings)?;
        self.inner.spawn(settings.bind_addr, settings.args()?)
    }
    fn health(&mut self) -> EngineHealth { self.inner.health_inner() }
    fn stop(&mut self) -> Result<(), EngineError> { self.inner.stop() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aether_default_args() {
        let args: Vec<String> = AetherSettings::default().args().unwrap()
            .into_iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.windows(2).any(|p| p == ["--bind", "127.0.0.1:1819"]));
        assert!(args.iter().any(|a| a == "--masque"));
    }

    #[test]
    fn psiphon_region_validated() {
        let bad = PsiphonSettings { region: Some("Germany".into()), ..Default::default() };
        assert!(bad.args().is_err());
        let good = PsiphonSettings { region: Some("de".into()), ..Default::default() };
        let args: Vec<String> = good.args().unwrap()
            .into_iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.windows(2).any(|p| p == ["--psiphon-region", "DE"]));
        assert!(args.iter().any(|a| a == "--psiphon-only"));
    }
}
