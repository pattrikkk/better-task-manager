# Fetches the third-party pieces Task Manager bundles, then builds the
# hardware helper. Run once before `npm run tauri dev` / `tauri build`:
#   powershell -ExecutionPolicy Bypass -File scripts\fetch-deps.ps1
#
#  - LibreHardwareMonitorLib 0.9.6 (MPL-2.0) and its .NET Framework deps (NuGet)
#  - WinDivert 2.2.2 (LGPL-3.0)          — per-process network limiter
#  - PawnIO 2.2.0 setup (GPL-2.0)        — driver LibreHardwareMonitor uses for fans
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot -Parent
$res = Join-Path $root 'src-tauri\resources'
$cache = Join-Path $env:TEMP 'taskmanager-deps'
New-Item -ItemType Directory -Force $cache, "$cache\pkgs", "$res\hwhelper", "$res\windivert" | Out-Null

# --- LibreHardwareMonitorLib + dependencies (net472 builds) -------------------
$prefs = 'net472', 'net471', 'net47', 'net463', 'net462', 'net461', 'net46', 'net452', 'net45', 'netstandard2.0'
$seen = @{}
function Resolve-Pkg($id, $ver) {
    $key = $id.ToLower(); if ($seen[$key]) { return }; $seen[$key] = $ver
    $z = "$cache\pkgs\$key.$ver.zip"; $x = "$cache\pkgs\$key.$ver"
    if (-not (Test-Path $x)) {
        Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$key/$ver/$key.$ver.nupkg" -OutFile $z
        Expand-Archive $z $x -Force
    }
    $libdir = $null
    foreach ($p in $prefs) { foreach ($r in "$x\runtimes\win-x64\lib\$p", "$x\lib\$p") { if (-not $libdir -and (Test-Path $r)) { $libdir = $r } } }
    if ($libdir) { Get-ChildItem $libdir -Filter *.dll | Copy-Item -Destination "$res\hwhelper" -Force }
    [xml]$ns = Get-Content (Get-ChildItem $x -Filter *.nuspec).FullName
    $groups = $ns.package.metadata.dependencies.group
    $g = $null
    foreach ($p in '.NETFramework4.7.2', '.NETFramework4.6.2', '.NETFramework4.6.1', '.NETFramework4.6', '.NETFramework4.5', '.NETStandard2.0') {
        if (-not $g) { $g = $groups | Where-Object { $_.targetFramework -eq $p } | Select-Object -First 1 }
    }
    if ($g) { foreach ($dep in $g.dependency) { Resolve-Pkg $dep.id (($dep.version -replace '[\[\]\(\) ]', '' -split ',')[0]) } }
}
Write-Host 'Resolving LibreHardwareMonitorLib...'
Resolve-Pkg 'LibreHardwareMonitorLib' '0.9.6'

# Binding redirects so every assembly loads the single copy we ship.
$redirects = foreach ($dll in Get-ChildItem "$res\hwhelper" -Filter *.dll) {
    $n = [Reflection.AssemblyName]::GetAssemblyName($dll.FullName)
    $tok = ($n.GetPublicKeyToken() | ForEach-Object { $_.ToString('x2') }) -join ''
    if ($tok) {
        "      <dependentAssembly><assemblyIdentity name=`"$($n.Name)`" publicKeyToken=`"$tok`" culture=`"neutral`" /><bindingRedirect oldVersion=`"0.0.0.0-$($n.Version)`" newVersion=`"$($n.Version)`" /></dependentAssembly>"
    }
}
@"
<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <startup><supportedRuntime version="v4.0" sku=".NETFramework,Version=v4.7.2" /></startup>
  <runtime>
    <assemblyBinding xmlns="urn:schemas-microsoft-com:asm.v1">
$($redirects -join "`n")
    </assemblyBinding>
  </runtime>
</configuration>
"@ | Set-Content "$res\hwhelper\HwHelper.exe.config" -Encoding UTF8

# --- Build the helper with the C# compiler that ships with Windows -----------
$csc = "$env:windir\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$fw = "$env:windir\Microsoft.NET\Framework64\v4.0.30319"
$facades = "$fw\..\..\..\Microsoft.NET\assembly\GAC_MSIL\netstandard"
$refs = (Get-ChildItem "$res\hwhelper" -Filter *.dll | ForEach-Object { "/r:$($_.FullName)" })
$netstd = Get-ChildItem "$env:windir\Microsoft.NET\assembly\GAC_MSIL\netstandard" -Recurse -Filter netstandard.dll | Select-Object -First 1
if ($netstd) { $refs += "/r:$($netstd.FullName)" }
Write-Host 'Compiling HwHelper.exe...'
& $csc /nologo /optimize+ /platform:x64 /target:exe "/out:$res\hwhelper\HwHelper.exe" $refs "/r:$fw\System.Management.dll" (Join-Path $root 'src-tauri\hwhelper\HwHelper.cs')
if ($LASTEXITCODE -ne 0) { throw 'HwHelper build failed' }

# --- WinDivert ------------------------------------------------------------------
if (-not (Test-Path "$res\windivert\WinDivert64.sys")) {
    Write-Host 'Downloading WinDivert...'
    Invoke-WebRequest 'https://github.com/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip' -OutFile "$cache\windivert.zip"
    Expand-Archive "$cache\windivert.zip" "$cache\windivert" -Force
    Copy-Item "$cache\windivert\WinDivert-2.2.2-A\x64\WinDivert.dll", "$cache\windivert\WinDivert-2.2.2-A\x64\WinDivert64.sys", "$cache\windivert\WinDivert-2.2.2-A\LICENSE" "$res\windivert" -Force
}

# --- PawnIO setup ---------------------------------------------------------------
if (-not (Test-Path "$res\PawnIO_setup.exe")) {
    Write-Host 'Downloading PawnIO setup...'
    Invoke-WebRequest 'https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe' -OutFile "$res\PawnIO_setup.exe"
}
Write-Host "Done. Resources in $res"
