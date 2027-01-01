#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod engines;
mod process_supervisor;
mod proxy;

use app_state::{AppPhase, AppState, StateSnapshot};
use engines::warp_plus::{WarpPlusAdapter, WarpSettings};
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
            warp: WarpPlusAdapter::new(resource_dir.map(|dir| {
                dir.join("cores").join("warp-plus").join(if cfg!(windows) {
                    "warp-plus.exe"
                } else {
                    "warp-plus"
                })
            })),
            proxy: ProxyManager::new(backend, journal_path),
        }
    }

    fn recover_proxy_journal(&mut self) -> Result<(), String> {
        if self.proxy.has_journal() {
            self.proxy.restore().map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn begin_connect_warp(&mut self) -> Result<StateSnapshot, String> {
        if self.proxy.has_journal() {
            return Err(
                "a previous system-proxy journal is unresolved; resolve it before connecting"
                    .into(),
            );
        }
        self.state
            .begin_operation(AppPhase::Connecting, Some("warp".into()))
            .map_err(|err| err.to_string())
    }

    fn execute_connect_warp(
        &mut self,
        operation_id: u64,
        settings: WarpSettings,
        cancel: &AtomicBool,
    ) -> Result<StateSnapshot, String> {
        let result = (|| -> Result<(), String> {
            let endpoint = self
                .warp
                .start(&settings)
                .map_err(|err| err.to_string())?;
            self.wait_until_ready(Duration::from_secs(25), cancel)?;
            if !self.state.is_current_operation(operation_id) {
                return Err("operation superseded".into());
            }
            self.proxy
                .apply(operation_id, &endpoint.windows_proxy_server())
                .map_err(|err| err.to_string())?;
            self.state
                .set_local_proxy(Some(endpoint.windows_proxy_server()));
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
                let _ = self.warp.stop();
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
            let health = self.warp.health();
            match health.status {
                HealthStatus::Ready => return Ok(()),
                HealthStatus::Unhealthy => {
                    return Err(health
                        .detail
                        .unwrap_or_else(|| "warp-plus became unhealthy".into()));
                }
                HealthStatus::Stopped => return Err("warp-plus stopped during startup".into()),
                HealthStatus::Starting => {}
            }
            if Instant::now() >= deadline {
                return Err("warp-plus did not open its local SOCKS port in time".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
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

    fn disconnect(&mut self) -> Result<StateSnapshot, String> {
        if self.state.phase() == AppPhase::Idle {
            return Ok(self.state.snapshot());
        }
        self.state
            .transition(AppPhase::Disconnecting, None)
            .map_err(|err| err.to_string())?;
        let proxy_result = self.proxy.restore();
        let engine_result = self.warp.stop();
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
        let operation = core.begin_connect_warp()?;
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
        let result = core.execute_connect_warp(operation_id, settings, &shared.cancel_connect);
        emit_state(&app_for_task, &core.state.snapshot());
        result
    })
    .await
    .map_err(|err| err.to_string())?
}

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
        .invoke_handler(tauri::generate_handler![get_state, connect_warp, disconnect, resolve_proxy_journal])
        .run(tauri::generate_context!())
        .expect("error while running Mwri VPN");
}
