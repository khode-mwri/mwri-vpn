# Design brief — Windows anti-filtering app (approved direction, 2027-01-01)

Reference mockup: `workspace/imagine_media/media-generation-a-premium-award-winning-deskto-0-ad409e5f-e397-45b4-a2dd-9ff2a92822e8.webp`
Mohammad approved this design level («این سطح خوبه»). Name/text in mockup are placeholders; final UI is Persian RTL.

## Identity
- Deep charcoal-black (#0E0F11), one electric lime accent (#C6F24E), off-white type.
- Hairline borders, subtle depth, soft ambient glow only behind main status. No gradients elsewhere, no glass, no decorative map/route diagram (Mohammad: route map may prolong work and add bugs).
- Large typography hierarchy, generous whitespace. Premium consumer-product feel (Proton/Se7en level), not a settings page, not Android-like, not vibe-coder dashboard.

## Home layout
- Slim icon navigation rail; top bar with logo, profile, search (Ctrl+K), window controls.
- Centre: CONNECTED label, huge exit-city headline, IP/protocol line, live latency chart (1m/5m/1h/24h), stats row (ping, download, session), pill Disconnect button.
- Side panel: Parallel test — five engines as refined rows with progress bars and scores, winner highlighted with BEST badge; failed engine shown honestly.
- Parallel testing is the core interaction: all engines tested at once, ranked, best auto-selected; re-test without dropping current connection.

## Rules carried from brainstorm
- Real data only; unmeasured values show «تست نشده», never fake numbers.
- Engines: WARP, WARP-in-WARP/Gool, Psiphon+WARP/CFON, Tor+Snowflake, MITM+Xray (advanced).
- Proposed stack Tauri + Svelte + Rust (unconfirmed); Setup.exe installer, Full+Lite variants discussed.
- Roles: معشوری architect/main implementer, آبودانی engines/cores/installer/review, بهبهونی research/QA/testing. Implementation start not yet approved by Mohammad.

## Per-method settings (Mohammad, 2027-01-01 — critical)
Every connection method has its OWN dedicated settings; no single shared settings page for all engines. Settings are stored per method (and overridable per profile), validated per method, with reset-to-default per method.
- WARP: endpoint (auto-scan/manual), port, MTU, DNS, IPv6 on/off, WARP+ license key.
- WARP-in-WARP / Gool: inner/outer endpoints, exit country (NAT64), chain order.
- Psiphon + WARP / CFON: exit country, CDN fronting on/off, custom SNI, clean edge IP.
- Tor + Snowflake: bridge type (Snowflake/obfs4/WebTunnel), bridge import, exit country, circuit rebuild interval.
- MITM + Xray: front domain/SNI, config import, CA install/remove, advanced Xray options.
Common settings (proxy mode, autostart, tray, language, watchdog/failover thresholds) stay global and separate from per-method settings.

## Two-level testing (Mohammad, 2027-01-01)
1. Per-method optimizer: each method has its own dedicated test that searches its own setting space (e.g. only WARP-in-WARP: inner/outer endpoints, exit country) and applies that method's best settings.
2. Parallel test across methods: runs all methods with their optimized settings, ranks them, selects the winner.
Optimizer results are stored per method with timestamp; re-running one method's optimizer does not touch others.

## Aether core candidate
CluvexStudio/Aether: Rust userspace WARP core, MASQUE over HTTP/3 and HTTP/2 plus WireGuard, nested gool/mim, optional Tor, automatic endpoint discovery with end-to-end validation, local SOCKS5 proxy. License AGPL-3.0 — bundling/distribution must comply (separate process, attribution, source offer) or download on first run. Windows build availability to verify at implementation time.
