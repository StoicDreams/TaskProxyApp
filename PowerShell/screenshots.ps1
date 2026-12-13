<#
.SYNOPSIS
Updates the TaskProxy.com videos from the current UI.

.DESCRIPTION
Records the website's media from the native app (native/src/record.rs, needing cargo and ffmpeg), driven as a user would
through a made-up demo project: the short looping videos that stand in for screenshots (video/loops, a plugin's under
video/loops/<plugin>), and the narrated tutorial videos (video). They are written to the TaskProxy website checkout
beside this repo, in webapp/root_files, so commit them there.
Every file is recorded again on every run. Recordings never come out byte for byte the same, so git shows them all as
changed: commit them when the UI changed enough to be worth it, or discard them. Publish.ps1 -SkipScreenshots leaves
this out.

.PARAMETER OutputPath
Write the videos under this folder instead.

.PARAMETER Only
Record only the loop or video with this name (such as dependencies, or jira/issue), leaving the rest as they are. A
name given empty, or one no loop or video has, records nothing and fails.
#>
[CmdletBinding()]
param(
    [string]$OutputPath,
    [string]$Only
)
$ErrorActionPreference = 'Stop'
if ($PSBoundParameters.ContainsKey('Only') -and [string]::IsNullOrWhiteSpace($Only)) {
    throw '-Only needs the name of a loop or video. Leave it out to record them all.'
}

$root = Split-Path $PSScriptRoot -Parent

# (Paths as they are: a folder named with [ ] is never read as a wildcard)
# (Back with Set-Location -LiteralPath: Pop-Location reads [ ] in a folder's name as a wildcard, 2026-12-10)
$startedIn = (Get-Location).ProviderPath
Set-Location -LiteralPath $root
try {
    if ($OutputPath) {
        $out = [System.IO.Path]::GetFullPath($OutputPath, (Get-Location).Path)
    }
    else {
        $out = [System.IO.Path]::GetFullPath((Join-Path $root '../../Websites/TaskProxy/webapp/root_files'))
        if (-not (Test-Path -LiteralPath $out)) {
            throw "The TaskProxy website checkout was not found at $out. Clone it there, or pass -OutputPath."
        }
    }
    if (-not (Test-Path 'native/Cargo.toml')) {
        throw "The native app (native/Cargo.toml), which records the videos, was not found."
    }
    Write-Host "Recording the loops and videos into $out" -ForegroundColor Cyan
    cargo build -p taskproxy-native --features record
    if ($LASTEXITCODE) { throw "Building the native recorder failed with exit code $LASTEXITCODE." }
    $recorder = Join-Path $root 'target/debug/taskproxy-native'
    if ($IsWindows) { $recorder += '.exe' }
    $recordArgs = @('--record', (Join-Path $out 'video/loops'), '--videos', (Join-Path $out 'video'))
    if ($PSBoundParameters.ContainsKey('Only')) { $recordArgs += @('--only', $Only.Trim()) }
    & $recorder @recordArgs
    if ($LASTEXITCODE) { throw "Recording the loops and videos failed with exit code $LASTEXITCODE." }
    Write-Host "Videos updated in $out. Commit them in the website's repo." -ForegroundColor Green
}
finally {
    Set-Location -LiteralPath $startedIn
}
