<#
.SYNOPSIS
Runs the tests affected by the last week's changes many times each under heavy load, to find tests that only pass
some of the time.

.DESCRIPTION
Run it by hand once a week for each project worked on that week. It is never part of a normal test run, Publish, or CI.

It looks at what changed in the last -Days days: commits, and work not committed yet. With nothing changed, it says
so and runs nothing. Otherwise it stresses:

- The UI tests (a project with package.json): the specs those changes affect. Where the UI test cache (.test-cache,
  see tests/support/test-cache.mjs) knows what each test used, the specs whose tests used a changed file; and without
  it, every spec. A change to the test setup itself (tests/support, the Playwright config, or package-lock.json)
  stresses every spec. Each runs -Repeat times at heavy parallel load, against the files CI tests, with no retries and
  no cache.
- The Rust tests (a project with Cargo.toml), when a Rust file, Cargo.toml or Cargo.lock changed: every test binary of
  the workspace's default members, built once and copied first (so another build can't replace it while it runs),
  three copies at once on one processor, -Repeat times. A slow computer such as CI's is where a test that guesses how
  long background work takes fails; three copies on one processor is slower than any of them.

.PARAMETER Days
How many days of changes to look at.

.PARAMETER Repeat
How many times each test runs.

.PARAMETER All
Stress every spec and every Rust test, whatever changed.

.PARAMETER Name
Stress only the Rust tests whose names contain one of these, whatever changed: the tests a change made or changed,
before calling it done.
#>
[CmdletBinding()]
param(
    [ValidateRange(1, 365)]
    [int]$Days = 7,
    [ValidateRange(2, 100)]
    [int]$Repeat = 10,
    [switch]$All,
    [string[]]$Name = @()
)
$ErrorActionPreference = 'Stop'

<# The UI tests under load: true when every one passed, or none needed to run. #>
function Invoke-UiStress([string[]]$Changed) {
    $scripts = (Get-Content 'package.json' -Raw | ConvertFrom-Json).scripts
    # The same files CI tests: the minified ones where the project has test:min, or the project npm test names.
    $project = if ($scripts.'test:min') { 'min' } elseif ("$($scripts.test)" -match '--project[= ](\S+)') { $Matches[1] } else { $null }

    $specs = @()
    $setup = $Changed | Where-Object { $_ -like 'tests/support/*' -or $_ -like 'playwright*.config.mjs' -or $_ -eq 'package-lock.json' }
    if (-not $All -and -not $setup -and (Test-Path '.test-cache')) {
        $changedSet = [System.Collections.Generic.HashSet[string]]::new([string[]]$Changed)
        $found = [System.Collections.Generic.HashSet[string]]::new()
        foreach ($entry in Get-ChildItem '.test-cache' -Filter '*.json') {
            $record = Get-Content -LiteralPath $entry.FullName -Raw | ConvertFrom-Json
            $spec = ($record.id -split ' > ')[1]
            if (-not $spec -or $found.Contains($spec)) { continue }
            foreach ($key in $record.deps.PSObject.Properties.Name) {
                if ($changedSet.Contains(($key -replace '^[a-z]+:', ''))) { [void]$found.Add($spec); break }
            }
        }
        # Specs changed themselves, including ones the cache never records, such as those that run scripts.
        foreach ($path in $Changed) {
            if ($path -like 'tests/*.spec.mjs' -and (Test-Path -LiteralPath $path)) { [void]$found.Add($path) }
        }
        $specs = @($found | Sort-Object)
        if (-not $specs.Count) {
            Write-Host "Nothing the UI tests use changed in the last $Days days, so there is nothing to stress." -ForegroundColor Green
            return $true
        }
        Write-Host "Stressing the $($specs.Count) specs affected by the last $Days days of changes:" -ForegroundColor Cyan
        $specs | ForEach-Object { Write-Host "  $_" }
    }
    else {
        Write-Host 'Stressing every spec.' -ForegroundColor Cyan
    }

    $arguments = @('playwright', 'test') + $specs + @("--repeat-each=$Repeat", '--workers=150%', '--retries=0', '--timeout=60000', '--reporter=dot')
    if ($project) { $arguments += "--project=$project" }
    # Every test runs, rather than the cache skipping the ones that passed.
    $previousNoCache = $env:PW_NO_CACHE
    $env:PW_NO_CACHE = '1'
    try {
        & npx @arguments | Out-Host
        $code = $LASTEXITCODE
    }
    finally {
        $env:PW_NO_CACHE = $previousNoCache
    }
    if ($code -ne 0) {
        Write-Host 'Some tests failed under load. Each is a timing race to fix: see "Tests that pass every time".' -ForegroundColor Red
        return $false
    }
    Write-Host "Every test passed $Repeat times under load." -ForegroundColor Green
    $true
}

<# The first processor this process may run on, which its copies are kept to: the system may allow only some, as a
   container or CI runner does, and keeping a copy to one it doesn't allow fails before any test runs. None where the
   system won't say (macOS). #>
function Get-OneProcessor {
    if ($IsLinux) {
        # (The kernel's own list, which names processors past the 64 that .NET's mask holds)
        $line = Get-Content -LiteralPath '/proc/self/status' -ErrorAction SilentlyContinue | Where-Object { $_ -like 'Cpus_allowed_list:*' } | Select-Object -First 1
        if ($line -match ':\s*(\d+)') { return [int]$Matches[1] }
    }
    try { $mask = [long][System.Diagnostics.Process]::GetCurrentProcess().ProcessorAffinity }
    catch { return $null }
    for ($cpu = 0; $cpu -lt 64; $cpu++) {
        if ($mask -band ([long]1 -shl $cpu)) { return $cpu }
    }
    $null
}

<# One copy of a Rust test binary, kept to processor $Cpu where the system allows it, its output read as it runs.
   Applied says whether it was kept to it. #>
function Start-OnOneProcessor([string]$Binary, [string]$Folder, [string[]]$Arguments, [string]$Taskset, $Cpu) {
    $kept = $Taskset -and $null -ne $Cpu
    $info = if ($kept) { [System.Diagnostics.ProcessStartInfo]::new($Taskset) } else { [System.Diagnostics.ProcessStartInfo]::new($Binary) }
    if ($kept) { foreach ($part in @('-c', [string]$Cpu, $Binary)) { $info.ArgumentList.Add($part) } }
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.WorkingDirectory = $Folder
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [System.Diagnostics.Process]::Start($info)
    if (-not $kept -and $null -ne $Cpu -and $IsWindows) {
        # (Windows keeps every thread of a running process to the processor given. Linux keeps only its first thread,
        # and those it has started already keep every processor, so without taskset a copy is said not kept there,
        # rather than kept in part)
        try {
            $process.ProcessorAffinity = [IntPtr]([long]1 -shl $Cpu)
            $kept = $true
        }
        catch { }
    }
    [pscustomobject]@{ Process = $process; Applied = $kept; Output = $process.StandardOutput.ReadToEndAsync(); Errors = $process.StandardError.ReadToEndAsync() }
}

<# The Rust tests under load: true when every one passed, or none needed to run. #>
function Invoke-RustStress([string[]]$Changed) {
    if (-not $All -and -not $Name.Count) {
        $rust = @($Changed | Where-Object { $_ -like '*.rs' -or (Split-Path $_ -Leaf) -in @('Cargo.toml', 'Cargo.lock') })
        if (-not $rust.Count) {
            Write-Host "Nothing the Rust tests use changed in the last $Days days, so there is nothing to stress." -ForegroundColor Green
            return $true
        }
    }
    Write-Host 'Building the Rust tests.' -ForegroundColor Cyan
    $built = @(& cargo test --no-run --message-format=json 2>$null)
    if ($LASTEXITCODE -ne 0) { throw 'The Rust tests did not build: run cargo test --no-run to see why.' }
    $binaries = @($built | ForEach-Object { try { $_ | ConvertFrom-Json } catch { } } | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.executable -and $_.profile.test })
    if (-not $binaries.Count) {
        Write-Host 'This project has no Rust tests to stress.'
        return $true
    }
    # Copies, so a build started meanwhile can't replace a binary while its copies run
    $kept = [System.IO.Directory]::CreateTempSubdirectory('stress-rust-').FullName
    try {
        $runs = @()
        foreach ($binary in $binaries) {
            $copy = Join-Path $kept ("$($runs.Count)-" + (Split-Path $binary.executable -Leaf))
            Copy-Item -LiteralPath $binary.executable -Destination $copy
            $runs += [pscustomobject]@{ Binary = $copy; Folder = (Split-Path $binary.manifest_path -Parent) }
        }
        $taskset = if ($IsLinux) { (Get-Command 'taskset' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source } else { $null }
        $cpu = Get-OneProcessor
        $what = if ($Name.Count) { "the Rust tests named $($Name -join ', ')" } else { "every Rust test in $($runs.Count) test binaries" }
        $where = if ($null -ne $cpu) { "on processor $cpu" } else { 'on every processor (this system says of none which this process may use)' }
        Write-Host "Stressing $what, three copies at once $where, $Repeat times." -ForegroundColor Cyan
        $failures = [ordered]@{}
        $unkept = 0
        for ($round = 1; $round -le $Repeat; $round++) {
            foreach ($run in $runs) {
                $copies = @(1..3 | ForEach-Object { Start-OnOneProcessor $run.Binary $run.Folder $Name $taskset $cpu })
                foreach ($copy in $copies) {
                    if (-not $copy.Applied) { $unkept++ }
                    $copy.Process.WaitForExit()
                    $text = $copy.Output.Result + $copy.Errors.Result
                    $failed = @([regex]::Matches($text, '(?m)^test (\S+) \.\.\. FAILED\r?$') | ForEach-Object { $_.Groups[1].Value })
                    # (A binary that ended badly with no test failing, such as one that crashed)
                    if ($copy.Process.ExitCode -ne 0 -and -not $failed.Count) { $failed = @("$(Split-Path $run.Binary -Leaf) (ended with code $($copy.Process.ExitCode))") }
                    foreach ($test in $failed) { $failures[$test] = 1 + [int]$failures[$test] }
                }
            }
            Write-Host "  Round $round of $Repeat done$(if ($failures.Count) { ", $($failures.Count) tests have failed" })."
        }
        if ($unkept) {
            Write-Host "$unkept of $($Repeat * 3 * $runs.Count) copies couldn't be kept to one processor, so they ran on every processor: a pass is weaker evidence than on one." -ForegroundColor Yellow
        }
        if ($failures.Count) {
            Write-Host 'Some Rust tests failed under load. Each is a timing race to fix: wait for what an action started to land (settle) rather than for a number of frames or a time.' -ForegroundColor Red
            foreach ($test in $failures.Keys) { Write-Host "  $test failed $($failures[$test]) of $($Repeat * 3) runs" -ForegroundColor Red }
            return $false
        }
        Write-Host "Every Rust test passed $($Repeat * 3) times under load." -ForegroundColor Green
        $true
    }
    finally {
        Remove-Item -LiteralPath $kept -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# (Back with Set-Location -LiteralPath: Pop-Location reads [ ] in the folder it returns to as a wildcard, 2026-12-10)
$startedIn = (Get-Location).ProviderPath
Set-Location -LiteralPath (Split-Path $PSScriptRoot -Parent)
try {
    $ui = Test-Path 'package.json'
    $rust = Test-Path 'Cargo.toml'
    if (-not $ui -and -not $rust) {
        Write-Host 'This project has no tests to stress.'
        return
    }

    $changed = @()
    if (-not $All -and -not $Name.Count) {
        $since = "$Days days ago"
        $changed = @(git log --since="$since" --name-only --pretty=format: 2>$null) + @(git status --porcelain 2>$null | ForEach-Object { $_.Substring(3) -replace '^.* -> ', '' })
        $changed = @($changed | Where-Object { $_ } | ForEach-Object { $_.Trim().Trim('"') -replace '\\', '/' } | Sort-Object -Unique)
        if (-not $changed.Count) {
            Write-Host "Nothing changed in the last $Days days, so there is nothing to stress." -ForegroundColor Green
            return
        }
    }

    $passed = $true
    # (-Name picks Rust tests only)
    if ($ui -and -not $Name.Count) { $passed = (Invoke-UiStress $changed) -and $passed }
    if ($rust) { $passed = (Invoke-RustStress $changed) -and $passed }
    if (-not $passed) { exit 1 }
}
finally {
    Set-Location -LiteralPath $startedIn
}
