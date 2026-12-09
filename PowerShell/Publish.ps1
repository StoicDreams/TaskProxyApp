<#
.SYNOPSIS
Prepares Task Proxy for a commit: updates the Rust dependencies and the third-party notices the bundles ship, bundles the Web UI icons, minifies any CSS and JavaScript (Task Proxy has none since its web frontend was removed, so Minify.ps1 says so), runs the tests that CI runs, increments the version, and starts updating the website's videos.

.DESCRIPTION
Select this script in Task Proxy's Git Controller to run it before every commit. If any step fails, the commit is cancelled.

.PARAMETER Version
Which part of the version to increment.

.PARAMETER SkipCargoUpdate
Do not run cargo update, so Cargo.lock keeps the dependency versions it has.

.PARAMETER SkipIncrementVersion
Leave the version as it is.

.PARAMETER SkipIcons
Do not download the Web UI icons into the bundle the app is built with (UpdateIcons.ps1). Otherwise they are brought up to
date first, so the build and the tests use them, when this project has that script.

.PARAMETER SkipMinify
Do not run Minify.ps1, which regenerates any .min.js and .min.css files.

.PARAMETER SkipTests
Do not run the tests: those the deploy workflow runs (the PowerShell scripts' with Pester, the services' and the native
app's), and the end-to-end tests (e2e/), which run only here.

.PARAMETER NoCache
Kept so Publish takes the same switches as other Stoic Dreams projects'. Task Proxy has no test cache, so every test
runs every time either way.

.PARAMETER SkipScreenshots
Do not update the TaskProxy.com images and videos with screenshots.ps1, for a commit whose UI changes are not worth
re-recording them. Also -SkipMedia. They are updated last, once the tests pass, and only when this project has that script.

.PARAMETER WaitForScreenshots
Wait for the images and videos, and fail if they can't be recorded. Otherwise they start once the tests pass and record
after Publish ends, so the commit doesn't wait for them: in a Task Proxy terminal named "Website media" when Task Proxy
runs Publish, or else in the background, with a log. They are written to the TaskProxy website's repo, not this one, so
nothing in this commit needs them. Commit them there once they finish.
#>
[CmdletBinding()]
param(
    [ValidateSet('patch', 'minor', 'major')]
    [string]$Version = 'patch',
    [switch]$SkipCargoUpdate,
    [switch]$SkipIncrementVersion,
    [switch]$SkipIcons,
    [switch]$SkipMinify,
    [switch]$SkipTests,
    [switch]$NoCache,
    [Alias('SkipMedia')]
    [switch]$SkipScreenshots,
    [switch]$WaitForScreenshots
)
$ErrorActionPreference = 'Stop'

# A Publish that fails leaves everything it printed in .logs (which git ignores), so the failure can be read after the
# terminal is gone. Each Publish starts by clearing the logs before it, and one that passes leaves none.
$publishLogs = Join-Path (Split-Path $PSScriptRoot -Parent) '.logs'
if (Test-Path -LiteralPath $publishLogs) { Get-ChildItem -LiteralPath $publishLogs -Force | Remove-Item -Recurse -Force }
$null = New-Item -ItemType Directory -Force -Path $publishLogs
$publishLog = Join-Path $publishLogs ('publish-{0:yyyy-MM-dd-HHmmss}.log' -f (Get-Date))
$null = Start-Transcript -LiteralPath $publishLog -UseMinimalHeader
# While the log is kept, PowerShell takes what programs print to stderr (cargo's progress, git's notes) for errors
# and shows it red. Show it plain; a real failure stops at the trap, which shows red again.
$publishErrorStyle = $PSStyle.Formatting.Error
$PSStyle.Formatting.Error = ''
trap {
    $PSStyle.Formatting.Error = $publishErrorStyle
    $null = Stop-Transcript
    Add-Content -LiteralPath $publishLog -Value ($_ | Out-String)
    Write-Host "Publish failed. What it printed is in $publishLog" -ForegroundColor Red
    break
}
function Complete-PublishLog {
    $PSStyle.Formatting.Error = $publishErrorStyle
    $null = Stop-Transcript
    Remove-Item -LiteralPath $publishLog -Force -ErrorAction SilentlyContinue
}

# IncrementVersion.ps1 clears the screen when it starts, which would hide what ran before it.
function Clear-Host { }

function Invoke-Step([string]$Name, [string]$Script, [hashtable]$Arguments = @{}) {
    Write-Host "== $Name" -ForegroundColor Cyan
    $global:LASTEXITCODE = 0
    & (Join-Path $PSScriptRoot $Script) @Arguments
    if ($LASTEXITCODE) { throw "$Name failed with exit code $LASTEXITCODE." }
}

function Invoke-Check([string]$Name, [scriptblock]$Command) {
    Write-Host "== $Name" -ForegroundColor Cyan
    $global:LASTEXITCODE = 0
    # (Its errors are read with its output, as text: a program's stderr run in a script block was written to the
    # log twice, 2026-12-08)
    & ([scriptblock]::Create("$Command 2>&1")) | ForEach-Object { "$_" } | Out-Host
    if ($LASTEXITCODE) { throw "$Name failed with exit code $LASTEXITCODE." }
}

# The same tests the deploy workflow runs, found from the project, so a push that would fail CI is caught here first.
function Invoke-Tests {
    # The PowerShell scripts' tests, with Pester (TestScripts.ps1).
    if (Test-Path 'tests/powershell') { Invoke-Step "Run the scripts' tests" 'TestScripts.ps1' }
    if (Test-Path 'services/Cargo.toml') {
        Invoke-Check 'Run the Rust tests' { cargo test -p taskproxy --lib }
    }
    elseif (Test-Path 'Cargo.toml') {
        Invoke-Check 'Run the Rust tests' { cargo test }
    }
    # The built-in Tasks' item store (items/), pure
    if (Test-Path 'items/Cargo.toml') {
        Invoke-Check "Run the task items' tests" { cargo test -p taskproxy-items }
    }
    # The native app's screens' tests, with the recorder's, built without the isolated web views as CI builds them
    if (Test-Path 'native/Cargo.toml') {
        Invoke-Check "Run the native app's tests" { cargo test -p taskproxy-native --no-default-features --features record }
    }
    # The end-to-end tests, on this computer only and never in CI: real programs, PowerShell, the login shell, the
    # process list, the network, which the services' own tests only play. Run on their own, so the services are built
    # without test-support.
    if (Test-Path 'e2e/Cargo.toml') {
        Invoke-Check 'Run the end-to-end tests' { cargo test -p taskproxy-e2e }
    }
    if (Test-Path 'package.json') {
        if (-not (Test-Path 'node_modules') -and (Test-Path 'package-lock.json')) { Invoke-Check 'Install the test tools' { npm ci } }
        $scripts = (Get-Content 'package.json' -Raw | ConvertFrom-Json).scripts
        # Playwright reads CI, which turns on the same retries and checks the deploy workflow gets.
        $previousCI = $env:CI
        $previousNoCache = $env:PW_NO_CACHE
        $env:CI = 'true'
        if ($NoCache -or $Version -ne 'patch') { $env:PW_NO_CACHE = '1' }
        try {
            if ($scripts.'test:min') { Invoke-Check 'Run the UI tests on the minified files' { npm run test:min } }
            elseif ($scripts.test) { Invoke-Check 'Run the UI tests' { npm test } }
        }
        finally {
            $env:CI = $previousCI
            $env:PW_NO_CACHE = $previousNoCache
        }
    }
}

# Starts screenshots.ps1 without waiting for it: in a Task Proxy terminal when Task Proxy runs this, so its progress and
# result show there, or else as a process of its own that writes a log.
function Start-Screenshots {
    $script = Join-Path $PSScriptRoot 'screenshots.ps1'
    $command = "& '$($script -replace "'", "''")'"
    Write-Host '== Update the website images and videos, without holding up the commit' -ForegroundColor Cyan
    if ((Get-Command Test-TaskProxy -ErrorAction SilentlyContinue) -and (Test-TaskProxy)) {
        Start-TaskProxyTerminal -Name 'Website media' -Command $command -WorkingDirectory (Get-Location).ProviderPath -Replace | Out-Null
        Write-Host "Recording in Task Proxy's 'Website media' terminal. Commit them in the website's repo once it finishes."
        return
    }
    $log = Join-Path ([System.IO.Path]::GetTempPath()) 'taskproxy-website-media.log'
    $pwsh = (Get-Process -Id $PID).Path
    # (One line with each argument quoted: Start-Process joins a list with spaces as it is, so a folder with a space in
    # its name split the script's path)
    $arguments = @('-NoProfile', '-NonInteractive', '-File', $script) | ForEach-Object { '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"' }
    Start-Process -FilePath $pwsh -ArgumentList ($arguments -join ' ') `
        -WorkingDirectory (Get-Location).ProviderPath -RedirectStandardOutput $log -RedirectStandardError "$log.errors" | Out-Null
    Write-Host "Recording in the background. Its output is in $log, and any errors in $log.errors."
}

Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    # First, so the build and the tests below use the updated dependencies. It moves Cargo.lock to the newest
    # semver-compatible versions, which picks up security fixes such as the ones Dependabot reports.
    if (-not $SkipCargoUpdate -and (Test-Path 'Cargo.toml')) { Invoke-Check 'Update the Rust dependencies' { cargo update } }
    # From the dependencies just updated, so the notices the bundles ship name what they hold (CI checks it's current).
    if (Test-Path (Join-Path $PSScriptRoot 'Notices.ps1')) { Invoke-Step 'Write the third-party notices' 'Notices.ps1' }
    if (-not $SkipIcons -and (Test-Path (Join-Path $PSScriptRoot 'UpdateIcons.ps1'))) { Invoke-Step 'Bundle the Web UI icons' 'UpdateIcons.ps1' }
    if (-not $SkipMinify) { Invoke-Step 'Minify CSS and JavaScript' 'Minify.ps1' }
    if (-not $SkipTests) { Invoke-Tests }
    # Last, once everything has passed, so a Publish that fails leaves the version alone and running it again bumps it
    # only once, and so the new version never changes what the tests used.
    if (-not $SkipIncrementVersion) {
        $versionArguments = @{}
        if ($Version -eq 'major') { $versionArguments.major = $true }
        if ($Version -eq 'minor') { $versionArguments.minor = $true }
        Invoke-Step "Increment the $Version version" 'IncrementVersion.ps1' $versionArguments
        # Cargo.lock names this project's own version too, which only this updates, without touching dependencies.
        if (Test-Path 'Cargo.toml') { Invoke-Check 'Update the version in Cargo.lock' { cargo update --workspace --offline } }
    }
    if (-not $SkipScreenshots -and (Test-Path (Join-Path $PSScriptRoot 'screenshots.ps1'))) {
        if ($WaitForScreenshots) { Invoke-Step 'Update the website images and videos' 'screenshots.ps1' }
        else { Start-Screenshots }
    }
    Complete-PublishLog
    Write-Host 'Ready to commit.' -ForegroundColor Green
}
finally {
    Pop-Location
}
