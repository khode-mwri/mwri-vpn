# Nexus (codename)

Windows anti-censorship client. Setup.exe, no Python required.
Stack: Rust + Tauri 2 + Svelte. Design brief: `docs/design-brief.md`.

## Core principles
- Every connection method has its OWN dedicated settings (schema, storage, validation, reset).
- Two-level testing: per-method optimizer finds that method's best settings;
  parallel test across methods (with optimized settings) picks the winner.
- Real data only; unmeasured values are shown as untested, never fabricated.
- Cores run as separate processes (warp-plus, Aether, Xray, Tor, Psiphon).

## Layout
- `src/` — frontend (Svelte; `index.html` is the design prototype)
- `src-tauri/` — Rust core: engine manager, proxy control, watchdog, optimizer
- `cores/` — bundled core binaries (Full setup) with licences
- `docs/` — design brief and reference mockups

## Roles
- معشوری: architect, main implementation (Rust/Tauri UI)
- آبودانی: engines/cores, installer, CI, technical review
- بهبهونی: research, test design, QA, visual verification
