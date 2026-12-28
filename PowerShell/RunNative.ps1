<#
.SYNOPSIS
Builds and runs the native app (native/), and builds and runs it again whenever its sources change.

.DESCRIPTION
For trying the native app as it's converted. It watches:
- the Rust and the app's pages (native/src, native/d, services/src, and Fabric UI's sources when its checkout is beside
  this one, which the project's local patch builds from).
The app keeps running while a build is made. Only once the build works is it closed and the new one opened, whichever
copy it is and however it was started, so a build that fails leaves it running, and says why. A build stuck linking (rust-lld has been seen to sit
for an hour where a retry links in seconds) is stopped and tried once more.

The app is closed as its window would be: it saves first, then opens the new build itself. So this can be run in Task
Proxy's own Terminals too: it builds, and the app closes (ending this script with it) and opens again. Run there, it
doesn't watch: run it again for the next build. Elsewhere, press Ctrl+C to stop watching. The app opened is on its own:
it keeps running when this script ends or its terminal closes.

.PARAMETER Backend
The window to run on Linux: gtk (the default) or winit.

.PARAMETER BuildOnly
Build once, without running or watching: to check everything builds.

.PARAMETER NoWatch
Build and run once, without watching.
#>
[CmdletBinding()]
param(
    [ValidateSet('gtk', 'winit')]
    [string]$Backend = 'gtk',
    [switch]$BuildOnly,
    [switch]$NoWatch
)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot -Parent
$native = Join-Path $root 'native'
$fabric = [System.IO.Path]::GetFullPath((Join-Path $root '../../Libraries/FabricUI'))
# How long a build may take before it's taken as stuck linking, and stopped and tried again.
$buildTimeout = [TimeSpan]::FromMinutes(12)
# How long the sources must stay unchanged before building: a save of several files is one change.
$settle = [TimeSpan]::FromSeconds(1.5)

$rustSources = @((Join-Path $native 'src'), (Join-Path $native 'd'), (Join-Path $root 'services/src'), (Join-Path $native 'Cargo.toml'), (Join-Path $root 'services/Cargo.toml'))
if (Test-Path -LiteralPath (Join-Path $fabric 'src')) {
    $rustSources += Get-ChildItem -LiteralPath $fabric -Directory | Where-Object { $_.Name -ne 'target' -and $_.Name -ne '.git' } | ForEach-Object { $_.FullName }
}

function Write-Step([string]$text, [string]$color = 'Cyan') {
    Write-Host ("[{0:HH:mm:ss}] {1}" -f (Get-Date), $text) -ForegroundColor $color
}

# The newest change to the files under $paths: a source file, not a minified or built one.
function Get-Latest([string[]]$paths) {
    $latest = [datetime]::MinValue
    foreach ($path in $paths) {
        if (-not (Test-Path -LiteralPath $path)) { continue }
        $item = Get-Item -LiteralPath $path
        $files = if ($item.PSIsContainer) { Get-ChildItem -LiteralPath $path -Recurse -File -ErrorAction SilentlyContinue } else { @($item) }
        foreach ($file in $files) {
            if ($file.FullName -match '[\\/](target|node_modules|vendor|\.git)[\\/]') { continue }
            if ($file.LastWriteTimeUtc -gt $latest) { $latest = $file.LastWriteTimeUtc }
        }
    }
    $latest
}

# Runs a program to its end, returning whether it worked; one taking longer than $timeout is stopped (with what it
# started) and counts as stuck.
function Invoke-Program([string]$file, [string[]]$arguments, [string]$where, [TimeSpan]$timeout = [TimeSpan]::Zero) {
    # (The folder as it is: Start-Process reads [ ] in its name as a wildcard, and finds no such folder)
    $process = Start-Process -FilePath $file -ArgumentList $arguments -WorkingDirectory ([WildcardPattern]::Escape($where)) -NoNewWindow -PassThru
    $handle = $process.Handle  # (Kept, so the exit code can be read on Windows)
    if ($timeout -gt [TimeSpan]::Zero) {
        if (-not $process.WaitForExit([int]$timeout.TotalMilliseconds)) {
            Write-Step "$file took longer than $([int]$timeout.TotalMinutes) minutes: stopping it." 'Yellow'
            # (With what it started: a stuck link's rust-lld is in the build's tree. Never every linker by name, which
            # stopped other projects' builds too, 2026-12-09)
            $process.Kill($true)
            return 'stuck'
        }
    } else {
        $process.WaitForExit()
    }
    if ($process.ExitCode -eq 0) { 'ok' } else { 'failed' }
}

function Build-Native {
    for ($try = 1; $try -le 2; $try++) {
        Write-Step 'Building the native app (cargo build --features web-view)...'
        # (With its web views, as the app ships: they're off by default so the unit tests load no WebKit)
        $result = Invoke-Program 'cargo' @('build', '--features', 'web-view') $native $buildTimeout
        if ($result -eq 'ok') { return $true }
        if ($result -eq 'failed') {
            Write-Step 'The native app did not build: see above. The app before it keeps running.' 'Red'
            return $false
        }
    }
    Write-Step 'The build was stuck twice: try again, or build it by hand.' 'Red'
    $false
}

# The newest change the last build was started with.
$rustSeen = [datetime]::MinValue
# Builds the app as its sources are now: again when they changed while it built, since the build may have read them
# before (2026-12-23: the app started was a build of a change half made, and nothing said so). While they keep
# changing, the third build is run as it is, and watching builds the rest.
function Build-Latest {
    for ($build = 1; $build -le 3; $build++) {
        $script:rustSeen = Get-Latest $rustSources
        if (-not (Build-Native)) { return $false }
        if ((Get-Latest $rustSources) -le $script:rustSeen) { return $true }
        if ($build -lt 3) { Write-Step 'Files changed during the build: building again.' }
    }
    Write-Step 'Files kept changing during the builds: this app may be missing the last changes.' 'Yellow'
    $true
}

# The program to run for the one built: on Windows a copy of it, since a program running there can't be written over, so
# the next build would fail while the app runs. The copy an app before runs from is passed over the same way.
function Get-Runnable([string]$binary, [bool]$copied) {
    if (-not $copied) { return $binary }
    $name = [System.IO.Path]::GetFileNameWithoutExtension($binary)
    foreach ($number in 1..3) {
        $copy = Join-Path (Split-Path $binary -Parent) "$name-run$number$([System.IO.Path]::GetExtension($binary))"
        try {
            [System.IO.File]::Copy($binary, $copy, $true)
            return $copy
        } catch [System.IO.IOException], [System.UnauthorizedAccessException] {
            continue
        }
    }
    throw "No copy of $binary could be made to run: close the Task Proxy running, then run this again."
}

# Opens the app built. A copy running is asked to close by the new one (--replace), and opens it once it has saved.
function Start-App {
    $binary = Join-Path $root ('target/debug/taskproxy-native' + $(if ($IsWindows) { '.exe' } else { '' }))
    $arguments = @('--replace')
    if ($Backend -eq 'winit') { $arguments += '--backend', 'winit' }
    Write-Step 'Opening the native app, in place of the one running.' 'Green'
    $started = Start-Process -FilePath (Get-Runnable $binary $IsWindows) -ArgumentList $arguments -WorkingDirectory ([WildcardPattern]::Escape($native)) -PassThru
    $handle = $started.Handle  # (Kept, so the exit code can be read on Windows)
    # (It ends once the app running has closed, which can take it a minute, or at once with none running)
    $null = $started.WaitForExit()
    if ($started.ExitCode -ne 0) { Write-Step 'The new app did not open: see above.' 'Yellow' }
}

if (-not (Build-Latest)) { exit 1 }
if ($BuildOnly) {
    Write-Step 'Built.' 'Green'
    exit 0
}
Start-App
# (In Task Proxy's Terminals, the app closing ends this script)
if ($NoWatch -or $env:TASKPROXY_RUN) { exit 0 }

Write-Step 'Watching for changes. Ctrl+C stops watching (the app keeps running).'
while ($true) {
    Start-Sleep -Milliseconds 700
    $rust = Get-Latest $rustSources
    if ($rust -le $rustSeen) { continue }
    # Wait for the change to settle
    $newest = [datetime]::UtcNow
    do {
        Start-Sleep -Milliseconds 300
        $nowRust = Get-Latest $rustSources
        if ($nowRust -gt $rust) {
            $rust = $nowRust
            $newest = [datetime]::UtcNow
        }
    } while (([datetime]::UtcNow - $newest) -lt $settle)
    if (Build-Latest) { Start-App }
    Write-Step 'Watching for changes.'
}
