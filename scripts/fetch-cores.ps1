# Downloads the pinned cores from cores.lock.json into cores/<id>/ and
# verifies SHA256 for every archive. Any mismatch fails the build.
# Run from the repo root on Windows (CI):  pwsh ./scripts/fetch-cores.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$lock = Get-Content (Join-Path $root 'cores.lock.json') -Raw | ConvertFrom-Json
$coresDir = Join-Path $root 'cores'
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("mwri-cores-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $tmp | Out-Null
$installed = @()

foreach ($core in $lock.cores) {
    $fileName = Split-Path $core.url -Leaf
    $archive = Join-Path $tmp $fileName
    Write-Host "== $($core.id) $($core.version): $fileName"
    Invoke-WebRequest -Uri $core.url -OutFile $archive -UseBasicParsing
    $hash = (Get-FileHash $archive -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $core.sha256.ToLower()) {
        throw "SHA256 mismatch for $($core.id): got $hash, lock says $($core.sha256)"
    }
    $extract = Join-Path $tmp $core.id
    New-Item -ItemType Directory -Force $extract | Out-Null
    if ($fileName.EndsWith('.tar.gz')) {
        tar -xzf $archive -C $extract
        if ($LASTEXITCODE -ne 0) { throw "tar failed for $($core.id)" }
    } else {
        Expand-Archive -Path $archive -DestinationPath $extract -Force
    }
    $dest = Join-Path $coresDir $core.id
    if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
    New-Item -ItemType Directory -Force $dest | Out-Null
    $kept = @()
    foreach ($pattern in $core.keep) {
        Get-ChildItem -Path $extract -Recurse -File -Filter $pattern | ForEach-Object {
            $rel = $_.FullName.Substring($extract.Length + 1)
            $target = Join-Path $dest $rel
            New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
            Copy-Item $_.FullName $target -Force
            $kept += $rel
        }
    }
    if ($kept.Count -eq 0) { throw "Nothing kept for $($core.id); archive layout changed?" }
    # Record Aether's pt/ contents so the bundled Psiphon client and Tor
    # transports are known exactly and never duplicated by another core.
    $pt = Join-Path $dest 'pt'
    if (Test-Path $pt) {
        Get-ChildItem -Path $pt -Recurse -File |
            ForEach-Object { "$($_.FullName.Substring($dest.Length + 1))  $($_.Length) bytes" } |
            Set-Content (Join-Path $dest 'PT-CONTENTS.txt')
    }
    $installed += [ordered]@{
        id = $core.id; version = $core.version; sha256 = $hash
        license = $core.license; source = $core.source; files = $kept
    }
    Write-Host "   ok, $($kept.Count) file(s) kept"
}

$installed | ConvertTo-Json -Depth 5 |
    Set-Content (Join-Path $coresDir 'CORES-INSTALLED.json')
Copy-Item (Join-Path $root 'cores.lock.json') (Join-Path $coresDir 'cores.lock.json') -Force
Copy-Item (Join-Path $root 'THIRD_PARTY_NOTICES.md') (Join-Path $coresDir 'THIRD_PARTY_NOTICES.md') -Force

# Full licence texts for every bundled core, fetched from the pinned
# upstream tags so the setup always carries them (AGPL/GPL/MPL/BSD).
$licDir = Join-Path $coresDir 'licenses'
New-Item -ItemType Directory -Force $licDir | Out-Null
$licences = @(
    @{ file = 'warp-plus-MIT.txt';        url = 'https://raw.githubusercontent.com/bepass-org/warp-plus/v1.2.6/LICENSE' },
    @{ file = 'psiphon-GPL-3.0.txt';      url = 'https://raw.githubusercontent.com/Psiphon-Labs/psiphon-tunnel-core/master/LICENSE' },
    @{ file = 'aether-AGPL-3.0.txt';      url = 'https://raw.githubusercontent.com/CluvexStudio/Aether/v2.5.0/LICENSE' },
    @{ file = 'xray-MPL-2.0.txt';         url = 'https://raw.githubusercontent.com/XTLS/Xray-core/v26.12.31/LICENSE' },
    @{ file = 'tor-BSD-3-Clause.txt';     url = 'https://raw.githubusercontent.com/spdx/license-list-data/main/text/BSD-3-Clause.txt' }
)
foreach ($lic in $licences) {
    $licPath = Join-Path $licDir $lic.file
    $fetched = $false
    $lastError = $null
    for ($attempt = 1; $attempt -le 3 -and -not $fetched; $attempt++) {
        try {
            Invoke-WebRequest -Uri $lic.url -OutFile $licPath -UseBasicParsing -UserAgent 'mwri-vpn-ci'
            $fetched = $true
        } catch {
            $lastError = $_
            Write-Host "Licence fetch attempt $attempt/3 failed for $($lic.file) from $($lic.url): $($_.Exception.Message)"
            if ($attempt -lt 3) { Start-Sleep -Seconds (2 * $attempt) }
        }
    }
    if (-not $fetched) { throw "Failed to fetch licence $($lic.file) from $($lic.url) after 3 attempts: $($lastError.Exception.Message)" }
    if ((Get-Item (Join-Path $licDir $lic.file)).Length -lt 500) {
        throw "Licence text $($lic.file) from $($lic.url) looks truncated"
    }
}

# Written offer of source for the exact bundled versions (AGPL/GPL).
$offer = @('Source code for the exact bundled core versions:', '')
foreach ($core in $lock.cores) {
    $offer += "$($core.id) $($core.version) - $($core.license)"
    $offer += "  source: $($core.source)"
    $offer += "  archive: $($core.sourceArchive)"
}
$offer | Set-Content (Join-Path $licDir 'SOURCE-OFFER.txt')
Remove-Item $tmp -Recurse -Force
Write-Host "All cores fetched and hash-verified."
