# Third-party notices

Mwri VPN runs each core below as a separate, unmodified binary in its own
folder, communicating only through child processes, SOCKS and logs. No core
is linked into the app as a library. Exact versions, download URLs and
SHA256 hashes are pinned in `cores.lock.json`; the build fails on any hash
mismatch.

- **warp-plus v1.2.6** — https://github.com/bepass-org/warp-plus
  Project licence MIT. The binary embeds Psiphon Tunnel Core (GPL-3.0).
  Source: https://github.com/bepass-org/warp-plus/archive/refs/tags/v1.2.6.zip
  and https://github.com/Psiphon-Labs/psiphon-tunnel-core
- **Aether v2.5.0** — https://github.com/CluvexStudio/Aether — AGPL-3.0.
  Bundled unmodified, including its `pt/` folder (Psiphon console client and
  Tor transports). Source of this exact version:
  https://github.com/CluvexStudio/Aether/archive/refs/tags/v2.5.0.zip
  If Aether itself is ever modified, the modified source will be published
  under AGPL-3.0.
- **Tor Expert Bundle 16.0.3** — https://www.torproject.org/download/tor/
  Tor is BSD-3-Clause; lyrebird and the other pluggable transports are
  BSD-like. Only tor.exe, its DLLs, the transports and geoip data ship.
- **Xray-core v26.12.31** — https://github.com/XTLS/Xray-core — MPL-2.0.
  Only xray.exe ships; geoip.dat/geosite.dat and wintun.dll (separate
  licences) are not included.

Full licence texts ship in the `licenses/` folder inside the installer and
the portable zip.
