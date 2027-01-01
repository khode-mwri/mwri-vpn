use super::{
    socks5_handshake, validate_loopback, EngineAdapter, EngineError, EngineHealth,
    LocalProxyEndpoint, ProxyProtocol,
};
use crate::process_supervisor::{resolve_core_path, SupervisedProcess};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

/// Tor method settings: bridge type/lines and exit country are its own.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct TorSettings {
    pub bind_addr: SocketAddr,
    /// "none", "obfs4", "webtunnel" or "snowflake".
    pub bridge_type: String,
    /// Full bridge lines as in torrc, one per entry.
    pub bridges: Vec<String>,
    pub exit_country: Option<String>,
}

impl Default for TorSettings {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:9050".parse().expect("static bind addr"),
            bridge_type: "none".into(),
            bridges: Vec::new(),
            exit_country: None,
        }
    }
}

impl TorSettings {
    fn torrc(&self, core_dir: &std::path::Path, data_dir: &std::path::Path) -> Result<String, EngineError> {
        let mut lines = vec![
            format!("SocksPort {}", self.bind_addr),
            format!("DataDirectory {}", data_dir.display()),
            "ClientOnly 1".into(),
            "AvoidDiskWrites 1".into(),
        ];
        let geoip = core_dir.join("geoip");
        if geoip.is_file() {
            lines.push(format!("GeoIPFile {}", geoip.display()));
        }
        let geoip6 = core_dir.join("geoip6");
        if geoip6.is_file() {
            lines.push(format!("GeoIPv6File {}", geoip6.display()));
        }
        match self.bridge_type.as_str() {
            "none" => {}
            "obfs4" | "webtunnel" | "snowflake" => {
                let transport = if cfg!(windows) { "lyrebird.exe" } else { "lyrebird" };
                let exe = core_dir.join(transport);
                if !exe.is_file() {
                    // Transports may sit in pluggable_transports/ in the bundle.
                    let alt = core_dir.join("pluggable_transports").join(transport);
                    if !alt.is_file() {
                        return Err(EngineError::CoreMissing(format!(
                            "{transport} not found beside tor.exe"
                        )));
                    }
                    lines.push(format!(
                        "ClientTransportPlugin {} exec {}",
                        self.bridge_type,
                        alt.display()
                    ));
                } else {
                    lines.push(format!(
                        "ClientTransportPlugin {} exec {}",
                        self.bridge_type,
                        exe.display()
                    ));
                }
                lines.push("UseBridges 1".into());
                if self.bridge_type == "snowflake" && self.bridges.iter().all(|b| b.trim().is_empty()) {
                    lines.push("Bridge snowflake 192.0.2.3:80 2B280B23E1107BB62ABFC40DDCC882463673A423 fingerprint=2B280B23E1107BB62ABFC40DDCC882463673A423 url=https://1098762253.rsc.cdn77.org/ fronts=www.phpmyadmin.net,cdn.zk.mk ice=stun:stun.l.google.com:19302,stun:stun.antisip.com:3478,stun:stun.bluesip.net:3478,stun:stun.dus.net:3478,stun:stun.epygi.com:3478,stun:stun.sonetel.com:3478,stun:stun.uls.co.za:3478,stun:stun.voipgate.com:3478,stun:stun.voys.nl:3478 utls-imitate=hellorandomizedalpn".into());
                }
                for bridge in &self.bridges {
                    let bridge = bridge.trim();
                    // Only bridges of the selected transport type.
                    if !bridge.is_empty() && bridge.split_whitespace().next() == Some(self.bridge_type.as_str()) {
                        lines.push(format!("Bridge {bridge}"));
                    }
                }
                if self.bridge_type != "snowflake" && self.bridges.iter().all(|b| b.trim().is_empty()) {
                    return Err(EngineError::InvalidSettings(
                        "bridge lines are required for this bridge type".into(),
                    ));
                }
            }
            other => {
                return Err(EngineError::InvalidSettings(format!(
                    "unknown tor bridge type: {other}"
                )))
            }
        }
        if let Some(country) = self.exit_country.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            if country.len() != 2 || !country.chars().all(|c| c.is_ascii_alphabetic()) {
                return Err(EngineError::InvalidSettings(
                    "exit country must be a 2-letter code".into(),
                ));
            }
            lines.push(format!("ExitNodes {{{}}}", country.to_ascii_lowercase()));
            lines.push("StrictNodes 1".into());
        }
        Ok(lines.join("\n") + "\n")
    }
}

pub struct TorAdapter {
    explicit_core_path: Option<PathBuf>,
    process: Option<SupervisedProcess>,
    endpoint: Option<LocalProxyEndpoint>,
}

impl TorAdapter {
    pub fn new(explicit_core_path: Option<PathBuf>) -> Self {
        Self { explicit_core_path, process: None, endpoint: None }
    }
}

impl EngineAdapter for TorAdapter {
    type Settings = TorSettings;
    fn method_id(&self) -> &'static str { "tor" }
    fn validate(&self, settings: &TorSettings) -> Result<(), EngineError> {
        validate_loopback(settings.bind_addr)?;
        settings.torrc(std::path::Path::new("."), std::path::Path::new("."))?;
        Ok(())
    }
    fn start(&mut self, settings: &TorSettings) -> Result<LocalProxyEndpoint, EngineError> {
        validate_loopback(settings.bind_addr)?;
        self.stop()?;
        let file = if cfg!(windows) { "tor/tor.exe" } else { "tor/tor" };
        let core_path = resolve_core_path(self.explicit_core_path.clone(), file).ok_or_else(|| {
            EngineError::CoreMissing(format!("{file} not found under cores/ or MWRI_VPN_CORES_DIR"))
        })?;
        super::preflight_bind(settings.bind_addr)?;
        let core_dir = core_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        let data_dir = std::env::temp_dir().join("mwri-vpn-tor");
        std::fs::create_dir_all(&data_dir)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let torrc_path = data_dir.join("torrc");
        std::fs::write(&torrc_path, settings.torrc(&core_dir, &data_dir)?)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let args: Vec<OsString> = vec!["-f".into(), torrc_path.into_os_string()];
        let process = SupervisedProcess::spawn(&core_path, &args, &core_dir)
            .map_err(|err| EngineError::StartFailed(err.to_string()))?;
        let endpoint = LocalProxyEndpoint { protocol: ProxyProtocol::Socks5, addr: settings.bind_addr };
        self.process = Some(process);
        self.endpoint = Some(endpoint.clone());
        Ok(endpoint)
    }
    fn health(&mut self) -> EngineHealth {
        // Tor opens its SOCKS port before bootstrap finishes; a handshake
        // means the port is up, bootstrap state needs the control port and
        // is reported separately by diagnostics.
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
    fn torrc_has_socks_and_exit_country() {
        let settings = TorSettings { exit_country: Some("DE".into()), ..Default::default() };
        let torrc = settings.torrc(std::path::Path::new("."), std::path::Path::new("data")).unwrap();
        assert!(torrc.contains("SocksPort 127.0.0.1:9050"));
        assert!(torrc.contains("ExitNodes {de}"));
    }

    #[test]
    fn obfs4_without_bridges_is_rejected() {
        let settings = TorSettings { bridge_type: "obfs4".into(), ..Default::default() };
        // Transport binary is absent in the test env, so either error is fine;
        // it must not silently produce a bridgeless config.
        assert!(settings.torrc(std::path::Path::new("."), std::path::Path::new("data")).is_err());
    }
}
