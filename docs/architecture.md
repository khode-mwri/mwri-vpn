# Mwri VPN core architecture (معشوری, 2027-01-01)

Modules: `app_state` central state machine, `engines` per-method adapters,
`process_supervisor` safe external-core execution, `proxy` System Proxy,
`optimizer` + `race` two-level testing, `watchdog` health/failover,
`config` versioned per-method settings schemas, `telemetry` real numbers/events,
`platform_windows` tray, registry, Job Object.

State machine (single source of truth): Idle, Optimizing, Racing, Connecting,
Connected, Degraded, FailingOver, Disconnecting, Error. UI never guesses state;
core emits versioned events; every operation has an ID so stale results cannot
overwrite newer state.

Engine trait: validate own settings, prepare, start, stop, health, local
SOCKS/HTTP output, structured error. warp-plus and Aether have separate adapters
and processes; Aether optional/removable. External cores run with pinned path,
hash and version, args without shell, restricted working dir, Job Object so no
orphans.

System Proxy is transactional: previous value stored exactly in a recovery
journal, proxy applied then read back and verified; on disconnect, crash or next
launch the previous value is restored (not merely switched off). Manual user
changes mid-session are detected, never silently overwritten.

Two-level testing: per-method optimizer searches only that method's settings with
time budget, attempt cap and stop criteria; best result cached with time and
network conditions; previous settings kept for rollback. Race across methods
uses identical destination/criteria: real data-transfer success, latency,
stability, speed — not ping only. Score and winner reason stored and returned.

Watchdog checks process health, local port, data transfer and system proxy
separately; first recover same engine with bounded backoff, then failover to next
winner, with hysteresis and minimum dwell to prevent flapping. Every decision
and reason is an event.

Per-method settings: separate versioned schema, atomic save, core-side validation,
separate reset, version migration. Secrets never in plain files/logs; DPAPI.
Global settings separate from method settings.

UI/core contract: Tauri commands send user intent only; immediate reply is
acceptance + operation ID; progress, live numbers, errors and state changes come
as events. No fabricated display numbers; missing real data shows "measuring".

Build order: state machine, engine trait, proxy recovery journal, one real
adapter; then optimizer and race.
