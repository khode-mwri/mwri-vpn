use serde::Serialize;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppPhase {
    Idle,
    Optimizing,
    Racing,
    Connecting,
    Connected,
    Degraded,
    FailingOver,
    Disconnecting,
    Error,
}

impl AppPhase {
    fn can_transition_to(self, next: AppPhase) -> bool {
        use AppPhase::*;
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (Idle, Optimizing | Racing | Connecting | Error)
                | (Optimizing, Racing | Idle | Disconnecting | Error)
                | (Racing, Connecting | Idle | Disconnecting | Error)
                | (Connecting, Connected | Disconnecting | Error)
                | (Connected, Degraded | FailingOver | Disconnecting | Error)
                | (Degraded, Connected | FailingOver | Disconnecting | Error)
                | (FailingOver, Connected | Degraded | Disconnecting | Error)
                | (Disconnecting, Idle | Error)
                | (Error, Idle | Connecting | Optimizing | Racing | Disconnecting)
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StateSnapshot {
    pub version: u64,
    pub phase: AppPhase,
    pub operation_id: u64,
    pub active_method: Option<String>,
    pub local_proxy: Option<String>,
    pub message: Option<String>,
    pub updated_at_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionError {
    pub from: AppPhase,
    pub to: AppPhase,
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid state transition: {:?} -> {:?}", self.from, self.to)
    }
}

impl std::error::Error for TransitionError {}

#[derive(Debug)]
pub struct AppState {
    snapshot: StateSnapshot,
    next_operation_id: u64,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            snapshot: StateSnapshot {
                version: 1,
                phase: AppPhase::Idle,
                operation_id: 0,
                active_method: None,
                local_proxy: None,
                message: None,
                updated_at_unix_ms: now_unix_ms(),
            },
            next_operation_id: 1,
        }
    }

    pub fn snapshot(&self) -> StateSnapshot {
        self.snapshot.clone()
    }

    pub fn phase(&self) -> AppPhase {
        self.snapshot.phase
    }

    /// Starts a user-visible operation and returns its ID. Results carrying an
    /// older ID must be discarded by callers.
    pub fn begin_operation(
        &mut self,
        phase: AppPhase,
        active_method: Option<String>,
    ) -> Result<StateSnapshot, TransitionError> {
        self.transition_inner(phase, active_method, None, true)
    }

    pub fn transition(
        &mut self,
        phase: AppPhase,
        message: Option<String>,
    ) -> Result<StateSnapshot, TransitionError> {
        let active_method = self.snapshot.active_method.clone();
        self.transition_inner(phase, active_method, message, false)
    }

    pub fn set_local_proxy(&mut self, local_proxy: Option<String>) {
        self.snapshot.local_proxy = local_proxy;
        self.snapshot.version += 1;
        self.snapshot.updated_at_unix_ms = now_unix_ms();
    }

    pub fn is_current_operation(&self, operation_id: u64) -> bool {
        self.snapshot.operation_id == operation_id
    }

    fn transition_inner(
        &mut self,
        phase: AppPhase,
        active_method: Option<String>,
        message: Option<String>,
        new_operation: bool,
    ) -> Result<StateSnapshot, TransitionError> {
        if !self.snapshot.phase.can_transition_to(phase) {
            return Err(TransitionError {
                from: self.snapshot.phase,
                to: phase,
            });
        }
        if new_operation {
            self.snapshot.operation_id = self.next_operation_id;
            self.next_operation_id += 1;
        }
        self.snapshot.phase = phase;
        if phase == AppPhase::Idle {
            self.snapshot.local_proxy = None;
        }
        self.snapshot.active_method = if phase == AppPhase::Idle {
            None
        } else {
            active_method
        };
        self.snapshot.message = message;
        self.snapshot.version += 1;
        self.snapshot.updated_at_unix_ms = now_unix_ms();
        Ok(self.snapshot())
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_connect_flow() {
        let mut state = AppState::new();
        let op = state
            .begin_operation(AppPhase::Connecting, Some("warp".into()))
            .unwrap();
        assert!(state.is_current_operation(op.operation_id));
        state.transition(AppPhase::Connected, None).unwrap();
        state.transition(AppPhase::Disconnecting, None).unwrap();
        state.transition(AppPhase::Idle, None).unwrap();
    }

    #[test]
    fn invalid_transition_is_rejected_without_version_change() {
        let mut state = AppState::new();
        let before = state.snapshot().version;
        assert!(state.transition(AppPhase::Connected, None).is_err());
        assert_eq!(state.snapshot().version, before);
        assert_eq!(state.phase(), AppPhase::Idle);
    }
}
