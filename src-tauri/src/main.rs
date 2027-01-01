#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod engines;
mod process_supervisor;
mod proxy;

use app_state::{AppPhase, AppState, StateSnapshot};
use engines::aether::{AetherAdapter, AetherSettings, PsiphonAdapter, PsiphonSettings};
use engines::tor::{TorAdapter, TorSettings};
use engines::warp_plus::{WarpPlusAdapter, WarpSettings};
use engines::xray::{XrayAdapter, XraySettings};
use engines::{EngineAdapter, HealthStatus};
use proxy::ProxyManager;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, State};

#[cfg(windows)]
type PlatformProxyManager = ProxyManager<proxy::WindowsProxyBackend>;
#[cfg(not(windows))]
type PlatformProxyManager = ProxyManager<UnsupportedProxyBackend>;

#[cfg(not(windows))]
struct UnsupportedProxyBackend;

#[cfg(not(windows))]
impl proxy::ProxyBackend for UnsupportedProxyBackend {
    fn read(&self) -> Result<proxy::ProxySettings, proxy::ProxyError> {
        Err(proxy::ProxyError::Backend(
            "system proxy control is Windows-only".into(),
        ))
    }

    fn write(&self, _settings: &proxy::ProxySettings) -> Result<(), proxy::ProxyError> {
        Err(proxy::ProxyError::Backend(
            "system proxy control is Windows-only".into(),
        ))
    }
}

struct MwriVpnCore {
    state: AppState,
    warp: WarpPlusAdapter,
    aether: AetherAdapter,
    psiphon: PsiphonAdapter,
    tor: TorAdapter,
    xray: XrayAdapter,
    active_method: Option<&'static str>,
    proxy: PlatformProxyManager,
}

impl MwriVpnCore {
    fn new(journal_path: PathBuf, resource_dir: Option<PathBuf>) -> Self {
        #[cfg(windows)]
        let backend = proxy::WindowsProxyBackend;
        #[cfg(not(windows))]
        let backend = UnsupportedProxyBackend;
        Self {
            state: AppState::new(),
            warp: WarpPlusAdapter::new(resource_dir.as_ref().map(|d| d.join("cores/warp-plus").join(if cfg!(windows) { "warp-plus.exe" } else { "warp-plus" }))),
            aether: AetherAdapter::new(resource_dir.as_ref().map(|d| d.join("cores/aether").join(if cfg!(windows) { "aether.exe" } else { "aether" }))),
            psiphon: PsiphonAdapter::new(resource_dir.as_ref().map(|d| d.join("cores/aether").join(if cfg!(windows) { "aether.exe" } else { "aether" }))),
            tor: TorAdapter::new(resource_dir.as_ref().map(|d| d.join("cores/tor").join(if cfg!(windows) { "tor.exe" } else { "tor" }))),
            xray: XrayAdapter::new(resource_dir.as_ref().map(|d| d.join("cores/xray").join(if cfg!(windows) { "xray.exe" } else { "xray" }))),
            active_method: None,
            proxy: ProxyManager::new(backend, journal_path),
        }
    }

    fn recover_proxy_journal(&mut self) -> Result<(), String> {
        if self.proxy.has_journal() {
            self.proxy.restore().map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn begin_connect(&mut self, method: &'static str) -> Result<StateSnapshot, String> {
        if self.proxy.has_journal() {
            return Err(
                "a previous system-proxy journal is unresolved; resolve it before connecting"
                    .into(),
            );
        }
        self.state
            .begin_operation(AppPhase::Connecting, Some(method.into()))
            .map_err(|err| err.to_string())
    }

    fn execute_connect(
        &mut self,
        operation_id: u64,
        method: &'static str,
        start: impl FnOnce(&mut Self) -> Result<engines::LocalProxyEndpoint, String>,
        cancel: &AtomicBool,
    ) -> Result<StateSnapshot, String> {
        let result = (|| -> Result<(), String> {
            let endpoint = start(self)?;
            self.active_method = Some(method);
            self.wait_until_ready(Duration::from_secs(25), cancel)?;
            if !self.state.is_current_operation(operation_id) {
                return Err("operation superseded".into());
            }
            // Real data probe through the tunnel before claiming Connected.
            probe_socks(&endpoint.windows_proxy_server())?;
            self.proxy
                .apply(operation_id, &endpoint.windows_proxy_server())
                .map_err(|err| err.to_string())?;
            self.state.set_local_proxy(Some(endpoint.windows_proxy_server()));
            Ok(())
        })();
        match result {
            Ok(()) => self
                .state
                .transition(AppPhase::Connected, None)
                .map_err(|err| err.to_string()),
            Err(message) => {
                self.state.set_local_proxy(None);
                let _ = self.proxy.restore();
                let _ = self.stop_active();
                let _ = self
                    .state
                    .transition(AppPhase::Error, Some(message.clone()));
                Err(message)
            }
        }
    }

    fn wait_until_ready(
        &mut self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("connection cancelled".into());
            }
            let health = self.active_health();
            match health.status {
                HealthStatus::Ready => return Ok(()),
                HealthStatus::Unhealthy => {
                    return Err(health
                        .detail
                        .unwrap_or_else(|| "engine became unhealthy".into()));
                }
                HealthStatus::Stopped => return Err("engine stopped during startup".into()),
                HealthStatus::Starting => {}
            }
            if Instant::now() >= deadline {
                return Err("engine did not open its local SOCKS port in time".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }


    fn active_health(&mut self) -> engines::EngineHealth {
        match self.active_method {
            Some("aether") => self.aether.health(),
            Some("psiphon") => self.psiphon.health(),
            Some("tor") => self.tor.health(),
            Some("xray") => self.xray.health(),
            _ => self.warp.health(),
        }
    }

    fn stop_active(&mut self) -> Result<(), String> {
        let result = match self.active_method {
            Some("aether") => self.aether.stop(),
            Some("psiphon") => self.psiphon.stop(),
            Some("tor") => self.tor.stop(),
            Some("xray") => self.xray.stop(),
            _ => self.warp.stop(),
        };
        self.active_method = None;
        result.map_err(|err| err.to_string())
    }

    fn resolve_proxy_journal(&mut self, force_restore: bool) -> Result<StateSnapshot, String> {
        if !matches!(self.state.phase(), AppPhase::Idle | AppPhase::Error) {
            return Err(
                "proxy journal can only be resolved while idle or in error state".into(),
            );
        }
        self.proxy
            .resolve(force_restore)
            .map_err(|err| err.to_string())?;
        if self.state.phase() == AppPhase::Error {
            self.state
                .transition(AppPhase::Idle, None)
                .map_err(|err| err.to_string())?;
        }
        Ok(self.state.snapshot())
    }

    /// Starts one method without touching the system proxy, probes real
    /// data transfer through its SOCKS endpoint, then stops it. Used by
    /// the per-method optimizer and the parallel test ranking.
    fn test_method(
        &mut self,
        method: &str,
        settings: serde_json::Value,
        cancel: &AtomicBool,
    ) -> Result<u128, String> {
        if self.proxy.has_journal() {
            return Err("a previous system-proxy journal is unresolved".into());
        }
        let method_static: &'static str = match method {
            "warp" => "warp",
            "aether" => "aether",
            "psiphon" => "psiphon",
            "tor" => "tor",
            "xray" => "xray",
            _ => return Err(format!("unknown method {method}")),
        };
        self.state
            .begin_operation(AppPhase::Racing, Some(method_static.into()))
            .map_err(|err| err.to_string())?;
        let result = (|| -> Result<u128, String> {
            let endpoint = match method_static {
                "warp" => self.warp.start(&serde_json::from_value::<WarpSettings>(settings).map_err(|e| e.to_string())?),
                "aether" => self.aether.start(&serde_json::from_value::<AetherSettings>(settings).map_err(|e| e.to_string())?),
                "psiphon" => self.psiphon.start(&serde_json::from_value::<PsiphonSettings>(settings).map_err(|e| e.to_string())?),
                "tor" => self.tor.start(&serde_json::from_value::<TorSettings>(settings).map_err(|e| e.to_string())?),
                _ => self.xray.start(&serde_json::from_value::<XraySettings>(settings).map_err(|e| e.to_string())?),
            }
            .map_err(|err| err.to_string())?;
            self.active_method = Some(method_static);
            self.wait_until_ready(Duration::from_secs(40), cancel)?;
            probe_socks(&endpoint.windows_proxy_server())
        })();
        let _ = self.stop_active();
        match result {
            Ok(ms) => {
                let _ = self.state.transition(AppPhase::Idle, None);
                Ok(ms)
            }
            Err(message) => {
                let _ = self.state.transition(AppPhase::Idle, Some(message.clone()));
                Err(message)
            }
        }
    }

    fn disconnect(&mut self) -> Result<StateSnapshot, String> {
        if self.state.phase() == AppPhase::Idle {
            return Ok(self.state.snapshot());
        }
        self.state
            .transition(AppPhase::Disconnecting, None)
            .map_err(|err| err.to_string())?;
        let proxy_result = self.proxy.restore();
        let engine_result = self.stop_active();
        if let Err(err) = proxy_result {
            let message = err.to_string();
            let _ = self
                .state
                .transition(AppPhase::Error, Some(message.clone()));
            return Err(message);
        }
        if let Err(err) = engine_result {
            let message = err.to_string();
            let _ = self
                .state
                .transition(AppPhase::Error, Some(message.clone()));
            return Err(message);
        }
        self.state
            .transition(AppPhase::Idle, None)
            .map_err(|err| err.to_string())
    }
}

struct SharedCore {
    core: Mutex<MwriVpnCore>,
    cancel_connect: AtomicBool,
}

fn emit_state(app: &tauri::AppHandle, snapshot: &StateSnapshot) {
    let _ = app.emit("mwri-vpn://state", snapshot);
}

#[tauri::command]
fn get_state(core: State<'_, Arc<SharedCore>>) -> Result<StateSnapshot, String> {
    let core = core.core.lock().map_err(|_| "core lock poisoned".to_string())?;
    Ok(core.state.snapshot())
}

#[tauri::command]
async fn connect_warp(
    app: tauri::AppHandle,
    core: State<'_, Arc<SharedCore>>,
    settings: WarpSettings,
) -> Result<StateSnapshot, String> {
    let shared = core.inner().clone();
    shared.cancel_connect.store(false, Ordering::SeqCst);
    let operation = {
        let mut core = shared
            .core
            .lock()
            .map_err(|_| "core lock poisoned".to_string())?;
        let operation = core.begin_connect("warp")?;
        emit_state(&app, &operation);
        operation
    };
    let operation_id = operation.operation_id;
    let app_for_task = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut core = shared
            .core
            .lock()
            .map_err(|_| "core lock poisoned".to_string())?;
        let result = core.execute_connect(operation_id, "warp", move |c| c.warp.start(&settings).map_err(|e| e.to_string()), &shared.cancel_connect);
        emit_state(&app_for_task, &core.state.snapshot());
        result
    })
    .await
    .map_err(|err| err.to_string())?
}


macro_rules! connect_command {
    ($name:ident, $method:literal, $settings:ty, $field:ident) => {
        #[tauri::command]
        async fn $name(
            app: tauri::AppHandle,
            core: State<'_, Arc<SharedCore>>,
            settings: $settings,
        ) -> Result<StateSnapshot, String> {
            let shared = core.inner().clone();
            shared.cancel_connect.store(false, Ordering::SeqCst);
            let operation = {
                let mut core = shared.core.lock().map_err(|_| "core lock poisoned".to_string())?;
                let operation = core.begin_connect($method)?;
                emit_state(&app, &operation);
                operation
            };
            let operation_id = operation.operation_id;
            let app_for_task = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let mut core = shared.core.lock().map_err(|_| "core lock poisoned".to_string())?;
                let result = core.execute_connect(
                    operation_id,
                    $method,
                    move |c| c.$field.start(&settings).map_err(|e| e.to_string()),
                    &shared.cancel_connect,
                );
                emit_state(&app_for_task, &core.state.snapshot());
                result
            })
            .await
            .map_err(|err| err.to_string())?
        }
    };
}

connect_command!(connect_aether, "aether", AetherSettings, aether);
connect_command!(connect_psiphon, "psiphon", PsiphonSettings, psiphon);
connect_command!(connect_tor, "tor", TorSettings, tor);
connect_command!(connect_xray, "xray", XraySettings, xray);

#[tauri::command]
async fn disconnect(
    app: tauri::AppHandle,
    core: State<'_, Arc<SharedCore>>,
) -> Result<StateSnapshot, String> {
    let shared = core.inner().clone();
    // Ask any in-flight connect to abort, then wait for the core lock.
    shared.cancel_connect.store(true, Ordering::SeqCst);
    tauri::async_runtime::spawn_blocking(move || {
        let mut core = shared
            .core
            .lock()
            .map_err(|_| "core lock poisoned".to_string())?;
        let result = core.disconnect();
        emit_state(&app, &core.state.snapshot());
        result
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
async fn resolve_proxy_journal(
    app: tauri::AppHandle,
    core: State<'_, Arc<SharedCore>>,
    force_restore: bool,
) -> Result<StateSnapshot, String> {
    let shared = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut core = shared
            .core
            .lock()
            .map_err(|_| "core lock poisoned".to_string())?;
        let result = core.resolve_proxy_journal(force_restore);
        emit_state(&app, &core.state.snapshot());
        result
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
async fn test_method(
    app: tauri::AppHandle,
    core: State<'_, Arc<SharedCore>>,
    method: String,
    settings: serde_json::Value,
) -> Result<u128, String> {
    let shared = core.inner().clone();
    shared.cancel_connect.store(false, Ordering::SeqCst);
    tauri::async_runtime::spawn_blocking(move || {
        let mut core = shared.core.lock().map_err(|_| "core lock poisoned".to_string())?;
        let result = core.test_method(&method, settings, &shared.cancel_connect);
        emit_state(&app, &core.state.snapshot());
        result
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
async fn test_active_connection(shared: State<'_, Arc<SharedCore>>) -> Result<u128, String> {
    let proxy = {
        let core = shared.core.lock().map_err(|_| "core lock poisoned".to_string())?;
        core.state.snapshot().local_proxy.ok_or("not connected")?
    };
    tauri::async_runtime::spawn_blocking(move || probe_socks(&proxy))
        .await
        .map_err(|err| err.to_string())?
}

fn probe_socks(proxy: &str) -> Result<u128, String> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let started = Instant::now();
    // windows_proxy_server() yields "socks=127.0.0.1:8086"; TcpStream needs host:port.
    let addr = proxy.rsplit('=').next().unwrap_or(proxy).trim();
    let mut stream = TcpStream::connect(addr).map_err(|err| err.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
    stream.write_all(&[0x05, 0x01, 0x00]).map_err(|err| err.to_string())?;
    let mut greeting = [0u8; 2];
    stream.read_exact(&mut greeting).map_err(|err| err.to_string())?;
    if greeting != [0x05, 0x00] {
        return Err("SOCKS5 greeting rejected".into());
    }
    // CONNECT 1.1.1.1:443 through the tunnel: real data path, not a ping.
    stream
        .write_all(&[0x05, 0x01, 0x00, 0x01, 1, 1, 1, 1, 0x01, 0xbb])
        .map_err(|err| err.to_string())?;
    let mut reply = [0u8; 10];
    stream.read_exact(&mut reply).map_err(|err| err.to_string())?;
    if reply[1] != 0x00 {
        return Err(format!("tunnel CONNECT failed with SOCKS reply {}", reply[1]));
    }
    Ok(started.elapsed().as_millis())
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let journal_path = app
                .path()
                .app_data_dir()
                .map(|dir| dir.join("proxy-recovery-journal.json"))
                .unwrap_or_else(|_| PathBuf::from("proxy-recovery-journal.json"));
            let resource_dir = app.path().resource_dir().ok();
            let mut core = MwriVpnCore::new(journal_path, resource_dir);
            if let Err(message) = core.recover_proxy_journal() {
                let _ = core
                    .state
                    .begin_operation(AppPhase::Error, None);
                let _ = core.state.transition(AppPhase::Error, Some(message));
            }
            app.manage(Arc::new(SharedCore {
                core: Mutex::new(core),
                cancel_connect: AtomicBool::new(false),
            }));
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                if let Some(shared) = window.try_state::<Arc<SharedCore>>() {
                    if let Ok(mut core) = shared.core.lock() {
                        let _ = core.proxy.restore();
                        let _ = core.stop_active();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![get_state, connect_warp, connect_aether, connect_psiphon, connect_tor, connect_xray, disconnect, resolve_proxy_journal, test_active_connection, test_method])
        .run(tauri::generate_context!())
        .expect("error while running Mwri VPN");
}
