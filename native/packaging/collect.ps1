<#
.SYNOPSIS
Collects the bundles cargo-packager made (target/packages, the workspace's) into the release's upload, named and placed as the
Tauri app's were, and signs the files the app updates from.

.DESCRIPTION
The CDN's app catalog lists the app's downloads from where the release workflow uploads them, as it listed the Tauri
app's, so the bundles keep its folders and names:
- Linux: appimage/Task Proxy_<version>_amd64.AppImage and deb/Task Proxy_<version>_amd64.deb;
- Windows: nsis/Task Proxy_<version>_x64-setup.exe (installs for the person) and msi/Task Proxy_<version>_x64_en-US.msi (installs
  for everyone, in Program Files);
- macOS: macos/Task Proxy.app.tar.gz (the .app, packed for the updater) and dmg/Task Proxy_<version>_aarch64.dmg.
The updater's files (the AppImage, both Windows installers and the .app.tar.gz) are then signed with tools/sign-update, which
needs UPDATE_SIGNING_KEY and UPDATE_SIGNING_KEY_PASSWORD, and writes a .sig beside each.

.PARAMETER Version
The release's version.

.PARAMETER Out
The folder to collect into.

.PARAMETER Packages
Where cargo-packager wrote the bundles. target/packages by default (the workspace's target folder).

.PARAMETER NoSign
Collect without signing.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [Parameter(Mandatory = $true)]
    [string]$Out,
    [string]$Packages,
    [switch]$NoSign
)
$ErrorActionPreference = 'Stop'
$native = Split-Path $PSScriptRoot -Parent
$root = Split-Path $native -Parent
if (-not $Packages) { $Packages = Join-Path $root 'target/packages' }
$Out = [System.IO.Path]::GetFullPath($Out, (Get-Location).Path)
$product = 'Task Proxy'

# The one bundle made whose name matches $pattern (a file, or with -Directory a folder such as an .app)
function Find-Bundle([string]$pattern, [switch]$Directory) {
    $found = @(Get-ChildItem -LiteralPath $Packages -Recurse -Directory:$Directory -File:(-not $Directory) |
            Where-Object { $_.Name -like $pattern })
    if ($found.Count -ne 1) { throw "Expected one bundle like '$pattern' in $Packages, found $($found.Count)." }
    $found[0].FullName
}

function Copy-Bundle([string]$from, [string]$folder, [string]$name) {
    $dir = Join-Path $Out $folder
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $to = Join-Path $dir $name
    Copy-Item -LiteralPath $from -Destination $to -Force
    $to
}

$updates = @()
if ($IsLinux) {
    $updates += Copy-Bundle (Find-Bundle '*.AppImage') 'appimage' "${product}_${Version}_amd64.AppImage"
    Copy-Bundle (Find-Bundle '*.deb') 'deb' "${product}_${Version}_amd64.deb" | Out-Null
}
elseif ($IsWindows) {
    $updates += Copy-Bundle (Find-Bundle '*.exe') 'nsis' "${product}_${Version}_x64-setup.exe"
    # (A copy installed for everyone updates with the MSI: the per-user installer would put a second copy beside it)
    $updates += Copy-Bundle (Find-Bundle '*.msi') 'msi' "${product}_${Version}_x64_en-US.msi"
}
elseif ($IsMacOS) {
    $app = Find-Bundle '*.app' -Directory
    $dir = Join-Path $Out 'macos'
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $packed = Join-Path $dir "$product.app.tar.gz"
    # The .app as the updater unpacks it: one folder, named for the product
    tar -czf $packed -C (Split-Path $app -Parent) (Split-Path $app -Leaf)
    if ($LASTEXITCODE) { throw "Packing the .app failed with exit code $LASTEXITCODE." }
    $updates += $packed
    Copy-Bundle (Find-Bundle '*.dmg') 'dmg' "${product}_${Version}_aarch64.dmg" | Out-Null
}
else {
    throw 'Bundles are collected on Linux, Windows or macOS.'
}

if (-not $NoSign) {
    if (-not $env:UPDATE_SIGNING_KEY) { throw 'UPDATE_SIGNING_KEY is needed to sign the updates (or pass -NoSign).' }
    cargo run --quiet --release --manifest-path (Join-Path $root 'tools/sign-update/Cargo.toml') -- --version $Version @updates
    if ($LASTEXITCODE) { throw "Signing the updates failed with exit code $LASTEXITCODE." }
}
Write-Host "Collected the bundles into $Out." -ForegroundColor Green
