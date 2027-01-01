# Fails CI if the Setup is too small to contain the cores, if any core
# binary is missing from cores/, or if licence files are absent.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$setup = Get-ChildItem (Join-Path $root 'src-tauri/target/release/bundle/nsis/*.exe') |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $setup) { throw 'No NSIS setup found' }
$sizeMb = [math]::Round($setup.Length / 1MB, 1)
Write-Host "Setup: $($setup.Name) $sizeMb MB"
if ($setup.Length -lt 40MB) {
    throw "Setup is only $sizeMb MB (<40MB): cores are not bundled"
}
foreach ($core in @('warp-plus/warp-plus.exe','aether/aether.exe','tor/tor.exe','xray/xray.exe')) {
    $path = Join-Path $root "cores/$core"
    if (-not (Test-Path $path)) { throw "Missing core binary: cores/$core" }
    Write-Host "core ok: $core"
}
foreach ($file in @('cores.lock.json','cores/cores.lock.json')) {
    if (-not (Test-Path (Join-Path $root $file))) { throw "Missing licence/lock file: $file" }
}
$licence = @('LICENSE','LICENSE.md','THIRD_PARTY_NOTICES.md','cores/THIRD_PARTY_NOTICES.md') |
    Where-Object { Test-Path (Join-Path $root $_) }
if (-not $licence) { throw 'No LICENSE or THIRD_PARTY_NOTICES file found' }
Write-Host "licence ok: $($licence -join ', ')"
Write-Host 'Bundle verified.'
