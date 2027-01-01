pub mod warp_plus;

use serde::Serialize;
use std::fmt;
use std::net::SocketAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyProtocol {
    Socks5,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalProxyEndpoint {
    pub protocol: ProxyProtocol,
    pub addr: SocketAddr,
}

impl LocalProxyEndpoint {
    /// Value written to the Windows system-proxy settings.
    pub fn windows_proxy_server(&self) -> String {
        match self.protocol {
            ProxyProtocol::Socks5 => format!("socks={}", self.addr),
            ProxyProtocol::Http => self.addr.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    Stopped,
    Starting,
    Ready,
    Unhealthy,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineHealth {
    pub status: HealthStatus,
    pub endpoint: Option<LocalProxyEndpoint>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    InvalidSettings(String),
    CoreMissing(String),
    StartFailed(String),
    NotReady(String),
    StopFailed(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSettings(msg) => write!(f, "invalid engine settings: {msg}"),
            Self::CoreMissing(msg) => write!(f, "core missing: {msg}"),
            Self::StartFailed(msg) => write!(f, "engine start failed: {msg}"),
            Self::NotReady(msg) => write!(f, "engine not ready: {msg}"),
            Self::StopFailed(msg) => write!(f, "engine stop failed: {msg}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Contract every connection method implements. Each adapter owns validation
/// of its own settings type; there is no shared settings bag.
pub trait EngineAdapter {
    type Settings;

    fn method_id(&self) -> &'static str;
    fn validate(&self, settings: &Self::Settings) -> Result<(), EngineError>;
    fn start(&mut self, settings: &Self::Settings) -> Result<LocalProxyEndpoint, EngineError>;
    fn health(&mut self) -> EngineHealth;
    fn stop(&mut self) -> Result<(), EngineError>;
}
