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
Do not run the tests: the PowerShell scripts' (with Pester) and the end-to-end tests (e2e/), which run only here, and
those the deploy workflow runs too (the services', the task items' and the native app's).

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

# Checks that don't need each other's results, run at the same time: each in a PowerShell of its own, from this folder,
# with this one's environment, given as @{ Name; Command } (PowerShell, as text). Each one's output is shown once it
# ends, in the order given, so outputs never interleave, and every one that failed is named when Publish fails.
function Invoke-Together([object[]]$Checks) {
    $Checks = @($Checks | Where-Object { $_ })
    if ($Checks.Count -eq 0) { return }
    # PowerShell for them: pwsh where it's installed, else Proxy Terminal's proxsh, else this one
    $shell = (Get-Command pwsh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if (-not $shell) { $shell = (Get-Command proxsh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source }
    if (-not $shell) { $shell = (Get-Process -Id $PID).Path }
    $work = [System.IO.Directory]::CreateTempSubdirectory('publish-checks-').FullName
    $here = (Get-Location).ProviderPath
    try {
        $started = for ($at = 0; $at -lt $Checks.Count; $at++) {
            $check = $Checks[$at]
            $script = Join-Path $work "check-$at.ps1"
            # (Its errors are read with its output, as text, as Invoke-Check reads them)
            Set-Content -LiteralPath $script -Value @(
                "Set-Location -LiteralPath $(ConvertTo-Quoted $here)"
                '$global:LASTEXITCODE = 0'
                "& { $($check.Command) } 2>&1 | ForEach-Object { `"`$_`" }"
                'exit $LASTEXITCODE'
            )
            Write-Host "== $($check.Name) (started)" -ForegroundColor Cyan
            $output = Join-Path $work "check-$at.out"
            $errors = Join-Path $work "check-$at.err"
            $process = Start-Process -FilePath $shell -ArgumentList "-NoProfile -NonInteractive -File `"$script`"" -RedirectStandardOutput $output -RedirectStandardError $errors -PassThru -NoNewWindow
            [pscustomobject]@{ Name = $check.Name; Output = $output; Errors = $errors; Process = $process }
        }
        $failed = foreach ($run in $started) {
            $run.Process.WaitForExit()
            Write-Host "== $($run.Name)" -ForegroundColor Cyan
            foreach ($file in $run.Output, $run.Errors) {
                if ((Test-Path -LiteralPath $file) -and (Get-Item -LiteralPath $file).Length -gt 0) { Get-Content -LiteralPath $file | Out-Host }
            }
            if ($run.Process.ExitCode) { "$($run.Name) failed with exit code $($run.Process.ExitCode)." }
        }
        if ($failed) {
            # (Each on a line of its own, as the error's own text is wrapped)
            foreach ($line in $failed) { Write-Host $line -ForegroundColor Red }
            throw ($failed -join ' ')
        }
    }
    finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Updates Cargo.lock as CI and everyone else builds it, with the crates on crates.io: cargo run in this folder reads the
# git-ignored .cargo/config.toml, whose local checkouts are locked without their crates.io source, and --locked refuses
# such a lock (2026-12-13). Cargo looks for that file from the folder it runs in, so this runs elsewhere.
function Update-CommittedLock([string]$Name, [string[]]$Arguments = @()) {
    $project = (Get-Location).ProviderPath
    $manifest = Join-Path $project 'Cargo.toml'
    Set-Location -LiteralPath ([System.IO.Path]::GetTempPath())
    try { Invoke-Check $Name { cargo update @Arguments --manifest-path $manifest } }
    finally { Set-Location -LiteralPath $project }
}

# Checks that the app builds with the crates on crates.io that Cargo.lock names, as CI builds it. Everything else here
# builds with the local checkouts of .cargo/config.toml, so code using something not published yet passed every test and
# failed only in the release (2026-12-13). Without that file, the tests build with the published crates themselves.
function Test-PublishedCrates {
    if (-not (Test-Path -LiteralPath '.cargo/config.toml') -or -not (Test-Path -LiteralPath 'native/Cargo.toml')) { return }
    $project = (Get-Location).ProviderPath
    $manifest = Join-Path $project 'Cargo.toml'
    # (A folder of its own, so neither build undoes the other's)
    $target = Join-Path $project 'target' 'published'
    Set-Location -LiteralPath ([System.IO.Path]::GetTempPath())
    try { Invoke-Check 'Check the app builds with the published crates' { cargo check --locked -p taskproxy-native --features web-view --manifest-path $manifest --target-dir $target } }
    catch { throw "$_ If it names something missing from a Fabric crate or Proxy Terminal, publish that crate's newest version first, then run Publish again." }
    finally { Set-Location -LiteralPath $project }
}

# Text as a PowerShell string that reads as it is.
function ConvertTo-Quoted([string]$Text) { "'" + $Text.Replace("'", "''") + "'" }

# The tests the deploy workflow runs, found from the project, so a push that would fail CI is caught here first, and
# those that run only here (the scripts' and the end-to-end tests).
function Invoke-Tests {
    # What the tests need is built first, one thing after another; then the tests themselves all run at once
    # (Invoke-Together), each Cargo command a build of its own.
    $checks = [System.Collections.Generic.List[object]]::new()
    # The PowerShell scripts' tests, with Pester (TestScripts.ps1).
    if (Test-Path 'tests/powershell') { $checks.Add(@{ Name = "Run the scripts' tests"; Command = "& $(ConvertTo-Quoted (Join-Path $PSScriptRoot 'TestScripts.ps1'))" }) }
    if (Test-Path 'services/Cargo.toml') {
        $checks.Add(@{ Name = 'Run the Rust tests'; Command = 'cargo test -p taskproxy --lib' })
    }
    elseif (Test-Path 'Cargo.toml') {
        $checks.Add(@{ Name = 'Run the Rust tests'; Command = 'cargo test' })
    }
    # The built-in Tasks' item store (items/), pure
    if (Test-Path 'items/Cargo.toml') {
        $checks.Add(@{ Name = "Run the task items' tests"; Command = 'cargo test -p taskproxy-items' })
    }
    # The native app's screens' tests, with the recorder's, built without the isolated web views as CI builds them
    if (Test-Path 'native/Cargo.toml') {
        $checks.Add(@{ Name = "Run the native app's tests"; Command = 'cargo test -p taskproxy-native --no-default-features --features record' })
    }
    # The end-to-end tests, on this computer only and never in CI: real programs, PowerShell, the login shell, the
    # process list, the network, which the services' own tests only play. Run on their own, so the services are built
    # without test-support.
    if (Test-Path 'e2e/Cargo.toml') {
        $checks.Add(@{ Name = 'Run the end-to-end tests'; Command = 'cargo test -p taskproxy-e2e' })
    }
    if (Test-Path 'package.json') {
        if (-not (Test-Path 'node_modules') -and (Test-Path 'package-lock.json')) { Invoke-Check 'Install the test tools' { npm ci } }
        $scripts = (Get-Content 'package.json' -Raw | ConvertFrom-Json).scripts
        # Playwright reads CI, which turns on the same retries and checks the deploy workflow gets.
        $settings = "`$env:CI = 'true'; " + $(if ($NoCache -or $Version -ne 'patch') { "`$env:PW_NO_CACHE = '1'; " } else { '' })
        if ($scripts.'test:min') { $checks.Add(@{ Name = 'Run the UI tests on the minified files'; Command = "${settings}npm run test:min" }) }
        elseif ($scripts.'test:unit' -and $scripts.'test:browser' -and $scripts.test -eq "$($scripts.'test:unit') && $($scripts.'test:browser')") {
            $checks.Add(@{ Name = 'Run the unit tests'; Command = "${settings}npm run test:unit" })
            $checks.Add(@{ Name = 'Run the browser tests'; Command = "${settings}npm run test:browser" })
        }
        elseif ($scripts.test) { $checks.Add(@{ Name = 'Run the UI tests'; Command = "${settings}npm test" }) }
    }
    Invoke-Together $checks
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
    # (The folder as it is: Start-Process reads [ ] in its name as a wildcard, and finds no such folder)
    Start-Process -FilePath $pwsh -ArgumentList ($arguments -join ' ') `
        -WorkingDirectory ([WildcardPattern]::Escape((Get-Location).ProviderPath)) -RedirectStandardOutput $log -RedirectStandardError "$log.errors" | Out-Null
    Write-Host "Recording in the background. Its output is in $log, and any errors in $log.errors."
}

# (Paths as they are: a folder named with [ ] is never read as a wildcard)
# (Back with Set-Location -LiteralPath: Pop-Location reads [ ] in a folder's name as a wildcard, 2026-12-10)
$startedIn = (Get-Location).ProviderPath
Set-Location -LiteralPath (Split-Path $PSScriptRoot -Parent)
try {
    # First, so the build and the tests below use the updated dependencies. It moves Cargo.lock to the newest
    # semver-compatible versions, which picks up security fixes such as the ones Dependabot reports.
    if (-not $SkipCargoUpdate -and (Test-Path 'Cargo.toml')) {
        Invoke-Check 'Update the Rust dependencies' { cargo update }
        Update-CommittedLock 'Update the dependencies in Cargo.lock'
    }
    # From the dependencies just updated, so the notices the bundles ship name what they hold (CI checks it's current).
    if (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'Notices.ps1')) { Invoke-Step 'Write the third-party notices' 'Notices.ps1' }
    if (-not $SkipIcons -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'UpdateIcons.ps1'))) { Invoke-Step 'Bundle the Web UI icons' 'UpdateIcons.ps1' }
    if (-not $SkipMinify) { Invoke-Step 'Minify CSS and JavaScript' 'Minify.ps1' }
    # Before the tests, so a crate still to be published is known first
    if (-not $SkipTests) { Test-PublishedCrates }
    if (-not $SkipTests) { Invoke-Tests }
    # Last, once everything has passed, so a Publish that fails leaves the version alone and running it again bumps it
    # only once, and so the new version never changes what the tests used.
    if (-not $SkipIncrementVersion) {
        $versionArguments = @{}
        if ($Version -eq 'major') { $versionArguments.major = $true }
        if ($Version -eq 'minor') { $versionArguments.minor = $true }
        Invoke-Step "Increment the $Version version" 'IncrementVersion.ps1' $versionArguments
    }
    # Cargo.lock names this project's own version too, which only this updates, without touching dependencies. Always, as a
    # cargo command above may have written local checkouts to it.
    if (Test-Path 'Cargo.toml') { Update-CommittedLock 'Write Cargo.lock for crates.io' @('--workspace') }
    if (-not $SkipScreenshots -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'screenshots.ps1'))) {
        if ($WaitForScreenshots) { Invoke-Step 'Update the website images and videos' 'screenshots.ps1' }
        else { Start-Screenshots }
    }
    Complete-PublishLog
    Write-Host 'Ready to commit.' -ForegroundColor Green
}
finally {
    Set-Location -LiteralPath $startedIn
}
