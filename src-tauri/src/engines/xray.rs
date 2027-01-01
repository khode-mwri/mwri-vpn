use super::{
    socks5_handshake, validate_loopback, EngineAdapter, EngineError, EngineHealth,
    LocalProxyEndpoint, ProxyProtocol,
};
use crate::process_supervisor::{resolve_core_path, SupervisedProcess};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

/// Xray method settings: an imported config plus its local SOCKS bind.
/// The config may contain credentials, so it is never serialized back.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct XraySettings {
    pub bind_addr: SocketAddr,
    #[serde(skip_serializing)]
    pub config_json: String,
}

impl std::fmt::Debug for XraySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XraySettings")
            .field("bind_addr", &self.bind_addr)
            .field("config_json", &"<redacted>")
            .finish()
    }
}

impl Default for XraySettings {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:10808".parse().expect("static bind addr"),
            config_json: String::new(),
        }
    }
}

impl XraySettings {
    /// Parses the imported config and forces a loopback SOCKS inbound on
    /// bind_addr, so the app always knows where the local proxy is.
    fn effective_config(&self) -> Result<String, EngineError> {
        if self.config_json.trim().is_empty() {
            return Err(EngineError::InvalidSettings("xray config is empty".into()));
        }
        let mut config: serde_json::Value = serde_json::from_str(&self.config_json)
            .map_err(|err| EngineError::InvalidSettings(format!("xray config is not valid JSON: {err}")))?;
        let obj = config.as_object_mut().ok_or_else(|| {
            EngineError::InvalidSettings("xray config must be a JSON object".into())
        })?;
        if !obj.contains_key("outbounds") {
            return Err(EngineError::InvalidSettings(
                "xray config has no outbounds".into(),
            ));
        }
        obj.insert(
            "inbounds".into(),
            serde_json::json!([{
                "tag": "mwri-socks",
                "listen": self.bind_addr.ip().to_string(),
                "port": self.bind_addr.port(),
                "protocol": "socks",
                "settings": { "udp": true }
            }]),
        );
        serde_json::to_string(&config)
            .map_err(|err| EngineError::InvalidSettings(err.to_string()))
    }
}

pub struct XrayAdapter {
    explicit_core_path: Option<PathBuf>,
    process: Option<SupervisedProcess>,
    endpoint: Option<LocalProxyEndpoint>,
}

impl XrayAdapter {
    pub fn new(explicit_core_path: Option<PathBuf>) -> Self {
        Self { explicit_core_path, process: None, endpoint: None }
    }
}

impl EngineAdapter for XrayAdapter {
    type Settings = XraySettings;
    fn method_id(&self) -> &'static str { "xray" }
    fn validate(&self, settings: &XraySettings) -> Result<(), EngineError> {
        validate_loopback(settings.bind_addr)?;
        settings.effective_config().map(|_| ())
    }
    fn start(&mut self, settings: &XraySettings) -> Result<LocalProxyEndpoint, EngineError> {
        self.validate(settings)?;
        self.stop()?;
        let file = if cfg!(windows) { "xray/xray.exe" } else { "xray/xray" };
        let core_path = resolve_core_path(self.explicit_core_path.clone(), file).ok_or_else(|| {
            EngineError::CoreMissing(format!("{file} not found under cores/ or MWRI_VPN_CORES_DIR"))
        })?;
        super::preflight_bind(settings.bind_addr)?;
        let core_dir = core_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        let config_path = std::env::temp_dir().join("mwri-vpn-xray.json");
        std::fs::write(&config_path, settings.effective_config()?)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let args: Vec<OsString> = vec![
            "run".into(),
            "-config".into(),
            config_path.into_os_string(),
        ];
        let process = SupervisedProcess::spawn(&core_path, &args, &core_dir)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let endpoint = LocalProxyEndpoint { protocol: ProxyProtocol::Socks5, addr: settings.bind_addr };
        self.process = Some(process);
        self.endpoint = Some(endpoint.clone());
        Ok(endpoint)
    }
    fn health(&mut self) -> EngineHealth {
        super::process_health(&mut self.process, &self.endpoint, socks5_handshake)
    }
    fn stop(&mut self) -> Result<(), EngineError> {
        self.endpoint = None;
        if let Some(mut p) = self.process.take() {
            p.stop().map_err(|err| EngineError::StopFailed(err.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_gets_loopback_socks_inbound() {
        let settings = XraySettings {
            config_json: r#"{"outbounds":[{"protocol":"freedom"}]}"#.into(),
            ..Default::default()
        };
        let effective = settings.effective_config().unwrap();
        assert!(effective.contains("\"mwri-socks\""));
        assert!(effective.contains("10808"));
    }

    #[test]
    fn empty_or_outboundless_config_is_rejected() {
        assert!(XraySettings::default().effective_config().is_err());
        let settings = XraySettings { config_json: "{}".into(), ..Default::default() };
        assert!(settings.effective_config().is_err());
    }
}
