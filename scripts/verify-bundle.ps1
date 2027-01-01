# Fails CI if setup lacks cores/licences.
$ErrorActionPreference='Stop'
$setup=Get-ChildItem 'src-tauri/target/release/bundle/nsis/*.exe'|Select-Object -First 1
if(-not $setup){throw 'No NSIS setup'}
$mb=[math]::Round($setup.Length/1MB,1); Write-Host "Setup $mb MB"
if($setup.Length -lt 40MB){throw "Setup only $mb MB - cores missing"}
foreach($f in 'cores/warp-plus/warp-plus.exe','cores/aether/aether.exe','cores/tor/tor.exe','cores/xray/xray.exe','cores/licenses/aether-AGPL-3.0.txt','cores/licenses/psiphon-GPL-3.0.txt','cores/licenses/SOURCE-OFFER.txt'){if(-not (Test-Path $f)){throw "Missing $f"}}
Write-Host 'Bundle OK'
