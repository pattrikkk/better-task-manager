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
# Code signing (optional). With a code signing certificate in the Windows
# certificate store (a Certum SimplySign or other cloud/USB certificate shows
# up there), set TM_SIGN_THUMBPRINT to its thumbprint and the app and its own
# helper are signed. Third-party files (WinDivert, PawnIO, the
# LibreHardwareMonitor DLLs) keep their makers' signatures.
if ($env:TM_SIGN_THUMBPRINT) {
  $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending | Select-Object -First 1
  if (-not $signtool) { throw 'signtool.exe not found: install the Windows SDK signing tools.' }
  $toSign = @((Join-Path $out 'task-manager.exe'))
  $helper = Join-Path $out 'resources\hwhelper\HwHelper.exe'
  if (Test-Path $helper) { $toSign += $helper }
  $timestamp = if ($env:TM_SIGN_TIMESTAMP) { $env:TM_SIGN_TIMESTAMP } else { 'http://time.certum.pl' }
  & $signtool.FullName sign /sha1 $env:TM_SIGN_THUMBPRINT /fd sha256 /tr $timestamp /td sha256 /d 'Task Manager' @toSign
  if ($LASTEXITCODE -ne 0) { throw 'signing failed' }
  Write-Host "Signed: $($toSign -join ', ')"
} else {
  Write-Host 'Not signed (TM_SIGN_THUMBPRINT is not set).'
}

$zip = Join-Path $root "release\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $out -DestinationPath $zip
Write-Host "Packaged $out and $zip"
