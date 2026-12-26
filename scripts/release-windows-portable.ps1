#Requires -Version 5.1
<#
.SYNOPSIS
  Builds a portable, zero-install Windows release of Cowssitura.

.DESCRIPTION
  Produces release\Cowssitura-<version>-windows-x64-portable.zip containing
  Cowssitura.exe (SoundFont and UI embedded) plus WebView2Loader.dll when the
  windows-gnu toolchain is used (MSVC builds link the loader statically).

.PARAMETER SkipBuild
  Reuse an existing release binary instead of rebuilding.

.PARAMETER Offline
  Pass --offline to Cargo when building the release binary.
#>
param([switch]$SkipBuild, [switch]$Offline)

$ErrorActionPreference = 'Stop'
$root     = Split-Path -Parent $PSScriptRoot
$desktop  = Join-Path $root 'apps\desktop'
$tauriDir = Join-Path $desktop 'src-tauri'
$version  = (Get-Content (Join-Path $tauriDir 'tauri.conf.json') -Raw | ConvertFrom-Json).version

# Ensure Cargo is on PATH when launched from a fresh shell.
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    if (Test-Path $cargoBin) { $env:PATH = "$cargoBin;$env:PATH" }
}

# The windows-gnu toolchain needs a MinGW linker on PATH (WinLibs via winget).
if (-not (Get-Command gcc -ErrorAction SilentlyContinue)) {
    $winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*\mingw64\bin" -Directory -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
    if ($winlibs) { $env:PATH = "$winlibs;$env:PATH" }
}

if (-not $SkipBuild) {
    $tauriCli = Join-Path $desktop 'node_modules\.bin\tauri.cmd'
    if (-not (Test-Path $tauriCli)) { throw "Tauri CLI not found. Run 'npm install' in apps\desktop first." }
    Push-Location $desktop
    try {
        if ($Offline) {
            & $tauriCli build --no-bundle -- --offline
        } else {
            & $tauriCli build --no-bundle
        }
        if ($LASTEXITCODE -ne 0) { throw "tauri build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $tauriDir 'target' }
$releaseDir = Join-Path $targetRoot 'release'
$exe = Join-Path $releaseDir 'cowssitura-desktop.exe'
if (-not (Test-Path $exe)) { throw "Release binary not found: $exe" }

$hostTriple = (& rustc -vV | Select-String '^host:').ToString().Split(':')[1].Trim()
$isGnuBuild = $hostTriple -like '*-gnu*'

$loader = Join-Path $releaseDir 'WebView2Loader.dll'
if (-not (Test-Path $loader)) {
    $loader = Get-ChildItem (Join-Path $releaseDir 'build') -Recurse -Filter 'WebView2Loader.dll' -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if ($isGnuBuild -and (-not $loader -or -not (Test-Path $loader))) {
    throw "WebView2Loader.dll is required for windows-gnu builds but was not found under $releaseDir"
}

$name    = "Cowssitura-$version-windows-x64-portable"
$outRoot = Join-Path $root 'release'
$stage   = Join-Path $outRoot $name
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage -Force | Out-Null

try {
    Copy-Item $exe (Join-Path $stage 'Cowssitura.exe')
    if ($isGnuBuild -and $loader -and (Test-Path $loader)) {
        Copy-Item $loader $stage
    }

    @"
Cowssitura $version (Windows x64, portable)
===========================================

Run Cowssitura.exe. No installation is required.

Requirements
- Windows 10 or 11 with the Microsoft Edge WebView2 Runtime
  (included with Windows 11 and current Windows 10 updates).
- A microphone and closed-back headphones are recommended.

Your data
- Vocal profile, calibration, and Voice Journal takes are stored locally in
  %APPDATA%\studio.cowssitura.desktop. Nothing is sent to the internet.

Keep WebView2Loader.dll next to Cowssitura.exe if it is present.
"@ | Set-Content -Path (Join-Path $stage 'README.txt') -Encoding UTF8

    $zip = Join-Path $outRoot "$name.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path $stage -DestinationPath $zip

    Write-Host ""
    Write-Host "Portable release ready: $zip"
    Get-ChildItem $stage | Format-Table Name, @{ Name = 'Size (KB)'; Expression = { [math]::Round($_.Length / 1KB, 1) } } -AutoSize
} finally {
    if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
}
