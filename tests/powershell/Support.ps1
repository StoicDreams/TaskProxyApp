# What Task Proxy's own script tests share, dot-sourced in each file's BeforeAll. (Scripts.Tests.ps1 has its own copy,
# since it is shared with every site.) Each test runs a script in a temporary folder, never in this repo.

$Root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$Scripts = Join-Path $Root 'PowerShell'
$TestTemps = [System.Collections.Generic.List[string]]::new()

# Programs these tests start get the same environment wherever the tests run: the run's own settings, such as CI's and
# Publish's, are left out, so a script never behaves differently on CI, in a full run, or beside other tests.
$RunSettings = @('CI', 'GITHUB_ACTIONS', 'PW_NO_CACHE', 'PW_WORKERS', 'PW_NICE', 'PW_TEST_CACHE_ROOT', 'LIVE_CDN_CACHE', 'WEBUI_CDN_ROOT', 'TASKPROXY_CDN')

<# Output with PowerShell's error lines that wrap (`     | …` after the first) joined to the line before, so a message is
matched whole however wide the terminal running the tests is (2026-12-11: one split across two lines in a narrow
one). #>
function Join-Wrapped([string]$Text) { ($Text -replace '\x1b\[[0-9;]*m', '') -replace '[ \t]*\r?\n[ \t]*\|[ \t]*(?=\S)', ' ' }
<# Runs a program to its end, with the environment above plus these values, and gives its exit code and output. #>
function Invoke-Program([string]$File, [string[]]$Arguments = @(), [string]$WorkingDirectory, [hashtable]$Environment = @{}) {
    $info = [System.Diagnostics.ProcessStartInfo]::new($File)
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.WorkingDirectory = $WorkingDirectory
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($key in @($info.Environment.Keys)) {
        if ($RunSettings -contains $key.ToUpperInvariant()) { [void]$info.Environment.Remove($key) }
    }
    foreach ($key in $Environment.Keys) { $info.Environment[$key] = [string]$Environment[$key] }
    try { $process = [System.Diagnostics.Process]::Start($info) }
    catch { throw "Could not run $File, which these tests need: $($_.Exception.Message)" }
    $output = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit(180000)) {
        $process.Kill($true)
        throw "$File $($Arguments -join ' ') was still running after 3 minutes."
    }
    $process.WaitForExit()
    [pscustomobject]@{ Code = $process.ExitCode; Output = (Join-Wrapped ($output.Result + $errors.Result)) }
}

function Invoke-Script([string]$WorkingDirectory, [string]$Script, [string[]]$Arguments = @(), [hashtable]$Environment = @{}) {
    Invoke-Program 'pwsh' (@('-NoProfile', '-NonInteractive', '-File', $Script) + $Arguments) $WorkingDirectory $Environment
}

<# A new empty temporary folder, removed by Remove-TestTemps. #>
function New-TempFolder([string]$Prefix = 'scripts-tests-') {
    $dir = [System.IO.Directory]::CreateTempSubdirectory($Prefix).FullName
    # The real path, as the scripts see their folder (macOS's temporary folder is behind a link).
    if (-not $IsWindows) { $dir = (& realpath $dir) }
    $TestTemps.Add($dir)
    $dir
}

function Remove-TestTemps {
    foreach ($dir in $TestTemps) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
    $TestTemps.Clear()
}

function Write-File([string]$Dir, [string]$Path, [string]$Text) {
    $file = Join-Path $Dir $Path
    New-Item -ItemType Directory -Force -Path (Split-Path $file -Parent) | Out-Null
    [System.IO.File]::WriteAllText($file, $Text)
}

function Read-File([string]$Dir, [string]$Path) { [System.IO.File]::ReadAllText((Join-Path $Dir $Path)) }

function Read-Lines([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return , @() }
    , @(([System.IO.File]::ReadAllText($Path)).Trim() -split '\r?\n')
}

function Join-Env([hashtable[]]$Parts) {
    $all = @{}
    foreach ($part in $Parts) { foreach ($key in $part.Keys) { $all[$key] = $part[$key] } }
    $all
}

<# This text, matched as it is by Should -MatchExactly. #>
function Text([string]$Value) { [regex]::Escape($Value) }

<# Checks the condition again until it is true, failing after a minute, which only ends a test that would hang. #>
function Wait-Until([scriptblock]$Condition, [string]$Because) {
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    while (-not (& $Condition)) {
        if ([DateTime]::UtcNow -gt $deadline) { throw "Still not true after 60 seconds: $Because" }
        Start-Sleep -Milliseconds 20
    }
}
