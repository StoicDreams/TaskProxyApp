<#
.SYNOPSIS
Runs the PowerShell scripts' tests (tests/powershell/*.Tests.ps1) with Pester, in parts at the same time.

.DESCRIPTION
The same in every Stoic Dreams project, so change it in all of them at once. Publish.ps1 runs it.
Pester 5.5 or later is installed for your user the first time, from the PowerShell Gallery, when this computer has none.
Pester runs a file's tests one at a time, so the tests are shared out into parts of about the same number, each file's
in line order, and each part runs in a PowerShell of its own, all at the same time. Each part's output is shown once
it ends, in turn, then the counts of them all. Each test runs a script in a temporary folder, never in this project,
so tests running side by side never meet. Nothing is retried: a test that only sometimes passes is a bug to fix.

.PARAMETER Path
Test files to run, relative to the project root. By default, every *.Tests.ps1 file in tests/powershell.

.PARAMETER Name
Run only the tests whose full name (the Describe and It names, joined by '.') matches one of these wildcards, such as
'*Publish.ps1*runs every step*'.

.PARAMETER Parts
How many parts run at once. By default, PW_WORKERS when it's a number (this computer's setting for how many tests run
at once), else one for each processor; never more than there are tests.
#>
[CmdletBinding()]
param(
    [string[]]$Path,
    [string[]]$Name,
    [int]$Parts
)
$ErrorActionPreference = 'Stop'

$minimum = [version]'5.5.0'
if (-not (Get-Module -ListAvailable -Name Pester | Where-Object Version -GE $minimum)) {
    Write-Host "Installing Pester $minimum or later for your user, which the scripts' tests need." -ForegroundColor Cyan
    Install-Module -Name Pester -MinimumVersion $minimum -Scope CurrentUser -Force -SkipPublisherCheck
}
Import-Module -Name Pester -MinimumVersion $minimum

# (Back with Set-Location -LiteralPath: Pop-Location reads [ ] in the folder it returns to as a wildcard, 2026-12-10)
$startedIn = (Get-Location).ProviderPath
$repo = Split-Path $PSScriptRoot -Parent
# (Pester reads its paths, and the folder it goes back to with Set-Location -Path, as wildcards, 2026-12-10: from a
# folder named with [ ] it starts in the temporary folder, given the tests' full paths escaped)
$runFrom = if ($repo -match '[\[\]*?]') { [System.IO.Path]::GetTempPath() } else { $repo }
function ConvertTo-PesterPath([string]$File) { $File -replace '([\[\]*?`])', '`$1' }
function ConvertTo-Quoted([string]$Text) { "'" + $Text.Replace("'", "''") + "'" }
$work = [System.IO.Directory]::CreateTempSubdirectory('test-scripts-').FullName
Set-Location -LiteralPath $runFrom
try {
    $files = @(@(if ($Path) { $Path } else { 'tests/powershell' }) | ForEach-Object { [System.IO.Path]::Combine($repo, $_) })

    # The tests, found without running them: each one's place (file and line) once, in order
    $find = New-PesterConfiguration
    $find.Run.Path = @($files | ForEach-Object { ConvertTo-PesterPath $_ })
    $find.Run.SkipRun = $true
    $find.Run.PassThru = $true
    $find.Output.Verbosity = 'None'
    if ($Name) { $find.Filter.FullName = $Name }
    $found = Invoke-Pester -Configuration $find
    # A file that can't even be read for its tests fails, its error shown by running it as Pester would
    $broken = @($found.Containers | Where-Object { $_.Result -eq 'Failed' })
    if ($broken.Count -gt 0) {
        $config = New-PesterConfiguration
        $config.Run.Path = @($broken | ForEach-Object { ConvertTo-PesterPath $_.Item.FullName })
        $config.Output.Verbosity = 'Detailed'
        Invoke-Pester -Configuration $config | Out-Null
        exit 1
    }
    $places = [System.Collections.Generic.List[object]]::new()
    $seen = @{}
    foreach ($test in $found.Tests) {
        $key = "$($test.ScriptBlock.File):$($test.StartLine)"
        if (-not $seen.ContainsKey($key)) {
            $seen[$key] = $true
            $places.Add([pscustomobject]@{ File = $test.ScriptBlock.File; Line = $test.StartLine })
        }
    }
    if ($places.Count -eq 0) {
        Write-Host 'No tests ran.' -ForegroundColor Red
        exit 1
    }

    $workers = if ($Parts -gt 0) { $Parts } elseif ($env:PW_WORKERS -match '^\s*(\d+)\s*$' -and [int]$Matches[1] -gt 0) { [int]$Matches[1] } else { [Environment]::ProcessorCount }
    $count = [Math]::Max(1, [Math]::Min($workers, $places.Count))
    $each = [int][Math]::Ceiling($places.Count / $count)
    # PowerShell for the parts: pwsh where it's installed, else Proxy Terminal's proxsh, else this one
    $shell = (Get-Command pwsh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if (-not $shell) { $shell = (Get-Command proxsh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source }
    if (-not $shell) { $shell = (Get-Process -Id $PID).Path }

    $started = [System.Collections.Generic.List[object]]::new()
    for ($at = 0; $at -lt $places.Count; $at += $each) {
        $mine = @($places[$at..([Math]::Min($at + $each, $places.Count) - 1)])
        $n = $started.Count + 1
        $counts = Join-Path $work "part-$n.json"
        $runPaths = @($mine | ForEach-Object { $_.File } | Select-Object -Unique | ForEach-Object { ConvertTo-Quoted (ConvertTo-PesterPath $_) }) -join ', '
        $runLines = @($mine | ForEach-Object { ConvertTo-Quoted "$($_.File):$($_.Line)" }) -join ', '
        $lines = @(
            "`$ErrorActionPreference = 'Stop'"
            "Import-Module -Name Pester -MinimumVersion $minimum"
            '$config = New-PesterConfiguration'
            "`$config.Run.Path = @($runPaths)"
            "`$config.Filter.Line = @($runLines)"
            '$config.Run.PassThru = $true'
            "`$config.Output.Verbosity = 'Detailed'"
            '$result = Invoke-Pester -Configuration $config'
            "@{ Passed = `$result.PassedCount; Failed = `$result.FailedCount; Skipped = `$result.SkippedCount; Result = `"`$(`$result.Result)`" } | ConvertTo-Json | Set-Content -LiteralPath $(ConvertTo-Quoted $counts)"
            'exit ([int]($result.Result -ne ''Passed''))'
        )
        $script = Join-Path $work "part-$n.ps1"
        Set-Content -LiteralPath $script -Value ($lines -join "`n")
        $output = Join-Path $work "part-$n.out"
        $errors = Join-Path $work "part-$n.err"
        $process = Start-Process -FilePath $shell -ArgumentList "-NoProfile -NonInteractive -File `"$script`"" -WorkingDirectory $runFrom -RedirectStandardOutput $output -RedirectStandardError $errors -PassThru -NoNewWindow
        $started.Add([pscustomobject]@{ N = $n; Process = $process; Output = $output; Errors = $errors; Counts = $counts; Tests = $mine.Count })
    }
    Write-Host "Running the tests at $($places.Count) places in $($started.Count) parts at once." -ForegroundColor Cyan

    $passed = 0; $failed = 0; $skipped = 0; $bad = @()
    foreach ($part in $started) {
        $part.Process.WaitForExit()
        Write-Host "== Part $($part.N) of $($started.Count)" -ForegroundColor Cyan
        foreach ($file in $part.Output, $part.Errors) {
            if ((Test-Path -LiteralPath $file) -and (Get-Item -LiteralPath $file).Length -gt 0) { Get-Content -LiteralPath $file | Out-Host }
        }
        $result = if (Test-Path -LiteralPath $part.Counts) { Get-Content -LiteralPath $part.Counts -Raw | ConvertFrom-Json } else { $null }
        if ($result) { $passed += $result.Passed; $failed += $result.Failed; $skipped += $result.Skipped }
        if (-not $result -or $result.Result -ne 'Passed' -or $part.Process.ExitCode -ne 0) { $bad += $part.N }
    }
    Write-Host "Tests Passed: $passed, Failed: $failed, Skipped: $skipped, in $($started.Count) parts" -ForegroundColor $(if ($bad) { 'Red' } else { 'Green' })
    # Not Run.Exit, which would end Publish.ps1 when it runs this.
    if ($bad) {
        Write-Host "Part $($bad -join ', ') failed." -ForegroundColor Red
        exit 1
    }
    if ($passed -eq 0) {
        Write-Host 'No tests ran.' -ForegroundColor Red
        exit 1
    }
}
finally {
    Set-Location -LiteralPath $startedIn
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
