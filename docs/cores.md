# Mwri VPN cores (آبودانی, 2027-01-01)

Rule: every core is a separate untouched binary; communication via process,
SOCKS and logs only; nothing is linked as a library. Versions pinned, hashes
verified in CI. `cores.lock.json` records name/version/source/hash/license/
source path; `licenses/` holds all licence texts + THIRD_PARTY_NOTICES.

| Core | Source | Version | Windows build | Size | License |
|---|---|---|---|---|---|
| warp-plus | bepass-org/warp-plus | v1.2.6 | windows-amd64 | 7.3 MB | MIT, embeds Psiphon core GPL-3.0 |
| Aether | CluvexStudio/Aether | v2.5.0 | aether-windows-x86_64.zip (official) | 25.1 MB | AGPL-3.0 |
| Psiphon | Psiphon-Labs/psiphon-tunnel-core | v2.0.44 | built in CI with Go (no official console binary) | ~15–25 MB est. | GPL-3.0 |
| Tor | Tor Expert Bundle, dist.torproject.org | 16.0.3 | windows x86_64 | ~23 MB | BSD-3 (Tor), BSD-like transports |
| Xray | XTLS/Xray-core | v26.12.31 | Xray-windows-64.zip | 16.4 MB | MPL-2.0; geo/wintun separate |

Notes:
- warp-plus maintenance slowed (last release Jun 2025); another reason Aether sits beside it.
- Aether zip also contains `pt/` with Psiphon console client + Tor transports; record exact contents at fetch time to avoid duplication. AGPL: separate untouched binary, licence text + copyright + source access for that exact version in app and installer; modifying Aether means publishing modified source. First-run download does not remove the obligation.
- Psiphon binary alone is not enough: config, Server Entries, channel/sponsor IDs needed — source undecided. Alternative is Aether's bundled Psiphon client, but then Psiphon settings tie to Aether.
- Tor: keep only tor.exe, transports (lyrebird: obfs4/WebTunnel/Snowflake), geoip.
- Xray: ship xray.exe only unless routing rules need geo files. Official binary unsigned; SmartScreen may warn.

Bundling:
- Full Setup: all cores inside installer, fully offline; compressed cores ~90 MB.
- Lite Setup: app only; cores downloaded first run from pinned official sources, hash-checked. Risk in Iran: if core download is filtered the app has no engine — Lite must not be the main offering.
- Portable: like Full, zip with data folder beside the app.
- Core update = manifest change + new build.

Open: Psiphon config/Server Entries source; app's own licence model must be decided before public release (AGPL + GPL in the bundle).

Decision (Mohammad, 2027-01-01): use the Psiphon client bundled inside Aether
(`pt/`) instead of a separate Psiphon core, at least for v1. Psiphon stays a
separate method with its own settings in the UI; only its engine is Aether.
Revisit if it proves limiting.
