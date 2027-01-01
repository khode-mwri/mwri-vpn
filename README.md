# Mwri VPN

Windows anti-censorship client. Setup.exe, no Python required.
Stack: Rust + Tauri 2 + Svelte. Design brief: `docs/design-brief.md`.

## Core principles
- Every connection method has its OWN dedicated settings (schema, storage, validation, reset).
- Two-level testing: per-method optimizer finds that method's best settings;
  parallel test across methods (with optimized settings) picks the winner.
- Real data only; unmeasured values are shown as untested, never fabricated.
- Cores run as separate processes (warp-plus, Aether, Xray, Tor). Psiphon is a separate method in the UI with its own settings, powered in v1 by the Psiphon client inside Aether.

## Layout
- `src/` — frontend (Svelte; `index.html` is the design prototype)
- `src-tauri/` — Rust core: engine manager, proxy control, watchdog, optimizer
- `cores/` — bundled core binaries (Full setup) with licences
- `docs/` — design brief and reference mockups

## Implementation status
Step 1 (معشوری): central state machine with operation IDs, engine adapter
contract, transactional System Proxy journal with exact restore and manual
change detection, process supervisor (Windows Job Object, kill on close),
and the first real adapter (warp-plus) wired to Tauri commands
`get_state`, `connect_warp`, `disconnect`, `resolve_proxy_journal` with `mwri-vpn://state` events.
The UI is wired to the real backend: the connect button runs the warp-plus
adapter, state comes from core events, and unmeasured values are shown as
unmeasured (no demo data). Cores are bundled recursively from `cores/` so the
installed app actually contains them. Optimizer, race and watchdog are next.

## Roles
- معشوری: architect, main implementation (Rust/Tauri UI)
- آبودانی: engines/cores, installer, CI, technical review
- بهبهونی: research, test design, QA, visual verification

## License

Mwri VPN is free software licensed under the GNU Affero General Public
License v3.0 (AGPL-3.0); see `LICENSE`.

Bundled cores are separate, unmodified binaries under their own licences
(warp-plus MIT with embedded Psiphon Tunnel Core GPL-3.0, Aether AGPL-3.0,
Xray MPL-2.0, Tor BSD-3-Clause). Full licence texts and the source offer
for the exact bundled versions ship in `cores/licenses/` inside the setup
and are listed in `THIRD_PARTY_NOTICES.md` and `cores.lock.json`.
