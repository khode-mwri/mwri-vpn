# Fails CI if the NSIS setup does not actually contain the cores.
$ErrorActionPreference = 'Stop'
$setup = Get-ChildItem 'src-tauri/target/release/bundle/nsis/*.exe' | Select-Object -First 1
if (-not $setup) { throw 'No NSIS setup produced' }
$mb = [math]::Round($setup.Length / 1MB, 1)
Write-Host "Setup: $($setup.Name) $mb MB"
if ($setup.Length -lt 40MB) { throw "Setup is only $mb MB - cores missing from bundle" }
foreach ($exe in 'cores/warp-plus/warp-plus.exe','cores/aether/aether.exe','cores/tor/tor.exe','cores/xray/xray.exe') {
    if (-not (Test-Path $exe)) { throw "Missing fetched core: $exe" }
}
Write-Host 'Bundle size and fetched cores look right.'
