# Release build and a portable folder + zip in release/.
# Run scripts/fetch-deps.ps1 first so resources/ holds the helper and drivers.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }

cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

$name = "TaskManager-$version"
$out = Join-Path $root "release\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item (Join-Path $target 'release\task-manager.exe') $out
if (Test-Path (Join-Path $root 'resources')) {
  Copy-Item -Recurse (Join-Path $root 'resources') (Join-Path $out 'resources')
} else {
  Write-Warning 'resources/ is missing: fans, sensors and network limits will not work. Run scripts/fetch-deps.ps1.'
}
$zip = Join-Path $root "release\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $out -DestinationPath $zip
Write-Host "Packaged $out and $zip"
