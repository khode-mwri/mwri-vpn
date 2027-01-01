pub mod aether;
pub mod tor;
pub mod warp_plus;
pub mod xray;

use serde::Serialize;
use std::fmt;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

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

/// Shared validation: every method binds its local proxy on loopback only.
pub fn validate_loopback(bind: SocketAddr) -> Result<(), EngineError> {
    if !bind.ip().is_loopback() {
        return Err(EngineError::InvalidSettings("bind address must be loopback".into()));
    }
    if bind.port() == 0 {
        return Err(EngineError::InvalidSettings("bind port must not be 0".into()));
    }
    Ok(())
}

/// A foreign listener on the bind port must not be mistaken for our core.
pub fn preflight_bind(bind: SocketAddr) -> Result<(), EngineError> {
    match TcpListener::bind(bind) {
        Ok(listener) => { drop(listener); Ok(()) }
        Err(err) => Err(EngineError::StartFailed(format!(
            "local bind {bind} is unavailable: {err}"
        ))),
    }
}

pub fn socks5_handshake(addr: SocketAddr) -> bool {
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

/// Health from process liveness plus a real SOCKS5 handshake on the bind.
pub fn process_health(
    process: &mut Option<crate::process_supervisor::SupervisedProcess>,
    endpoint: &Option<LocalProxyEndpoint>,
    probe: fn(SocketAddr) -> bool,
) -> EngineHealth {
    let Some(process) = process.as_mut() else {
        return EngineHealth { status: HealthStatus::Stopped, endpoint: None, detail: None };
    };
    if let Some(detail) = process.exit_detail() {
        return EngineHealth { status: HealthStatus::Unhealthy, endpoint: endpoint.clone(), detail: Some(detail) };
    }
    let Some(endpoint) = endpoint.clone() else {
        return EngineHealth { status: HealthStatus::Starting, endpoint: None, detail: None };
    };
    if probe(endpoint.addr) {
        EngineHealth { status: HealthStatus::Ready, endpoint: Some(endpoint), detail: None }
    } else {
        EngineHealth {
            status: HealthStatus::Starting,
            endpoint: Some(endpoint),
            detail: Some("local SOCKS5 handshake not ready yet".into()),
        }
    }
}
