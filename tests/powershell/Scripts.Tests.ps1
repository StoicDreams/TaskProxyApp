# The PowerShell scripts in every site, the CDN, and Task Proxy, so change this file in all of them at once. Which of
# Publish.ps1's steps are tested follows what this project's Publish.ps1 does. Run with PowerShell/TestScripts.ps1.
# Each test runs a script in a temporary folder, never in this repo.

BeforeDiscovery {
    $root = $PSScriptRoot
    while (-not (Test-Path -LiteralPath (Join-Path $root 'PowerShell' 'Publish.ps1'))) {
        $parent = Split-Path $root -Parent
        if (-not $parent -or $parent -eq $root) { throw 'No PowerShell/Publish.ps1 above this file.' }
        $root = $parent
    }
    $publishText = Get-Content -LiteralPath (Join-Path $root 'PowerShell' 'Publish.ps1') -Raw
    $hasSiteMap = $publishText.Contains('SkipSiteMap')
    # The steps the project's Publish.ps1 has, so each site's own are tested and Task Proxy's are not asked of a site.
    $hasNative = $publishText.Contains('native/Cargo.toml')
    $hasSiteScreenshots = $publishText.Contains("'Update the screenshots'")
    $hasWorker = $publishText.Contains('wasm-pack')
    $hasPrerender = $publishText.Contains('webapp_post_build')
    $hasSearch = $publishText.Contains('BuildSearch.ps1')
    $checksPublished = $publishText.Contains('function Test-PublishedCrates')
    $skipCases = @(@('Minify') + @(if ($hasSiteMap) { 'BuildSiteMap' }) + 'IncrementVersion' | ForEach-Object {
            @{ Step = $_; Skip = @{ IncrementVersion = '-SkipIncrementVersion'; Minify = '-SkipMinify'; BuildSiteMap = '-SkipSiteMap' }[$_] }
        })
}

BeforeAll {
    $root = $PSScriptRoot
    while (-not (Test-Path -LiteralPath (Join-Path $root 'PowerShell' 'Publish.ps1'))) { $root = Split-Path $root -Parent }
    $scripts = Join-Path $root 'PowerShell'
    $publishHasSiteMap = (Get-Content -LiteralPath (Join-Path $scripts 'Publish.ps1') -Raw).Contains('SkipSiteMap')
    $temps = [System.Collections.Generic.List[string]]::new()

    # Programs these tests start get the same environment wherever the tests run: the run's own settings, such as CI's
    # and Publish's, are left out, so a script never behaves differently on CI, in a full run, or beside other tests.
    $RunSettings = @('CI', 'GITHUB_ACTIONS', 'PW_NO_CACHE', 'PW_WORKERS', 'PW_NICE', 'PW_TEST_CACHE_ROOT', 'LIVE_CDN_CACHE', 'WEBUI_CDN_ROOT', 'TASKPROXY_CDN', 'ESBUILD_BINARY_PATH')

    <# Output with PowerShell's error lines that wrap (`     | …` after the first) joined to the line before, so a message is
    matched whole however wide the terminal running the tests is (2026-12-11: one split across two lines in a narrow
    one), and without colors, whose codes PowerShell writes before a wrapped line's indent (2026-12-15). #>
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
    <# A temporary folder with a PowerShell folder in it; with -Name, a folder of that name inside one. #>
    function New-TempFolder([string]$Name) {
        $dir = [System.IO.Directory]::CreateTempSubdirectory('scripts-tests-').FullName
        # The real path, as the scripts see their folder (macOS's temporary folder is behind a link).
        if (-not $IsWindows) { $dir = (& realpath $dir) }
        $temps.Add($dir)
        if ($Name) { $dir = (New-Item -ItemType Directory -Path (Join-Path $dir $Name)).FullName }
        New-Item -ItemType Directory -Path (Join-Path $dir 'PowerShell') | Out-Null
        $dir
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
    <# A folder of stand-in programs (a shell script and a .cmd for each), and the PATH that finds them first. #>
    function New-Bin([hashtable]$Programs) {
        $bin = Join-Path (New-TempFolder) 'bin'
        foreach ($name in $Programs.Keys) {
            Write-File $bin $name $Programs[$name].Sh
            if (-not $IsWindows) { [System.IO.File]::SetUnixFileMode((Join-Path $bin $name), [System.IO.UnixFileMode]'UserRead, UserWrite, UserExecute') }
            Write-File $bin "$name.cmd" $Programs[$name].Cmd
        }
        @{ PATH = "$bin$([System.IO.Path]::PathSeparator)$env:PATH" }
    }
    function Join-Env([hashtable[]]$Parts) {
        $all = @{}
        foreach ($part in $Parts) { foreach ($key in $part.Keys) { $all[$key] = $part[$key] } }
        $all
    }
    function Text([string]$Value) { [regex]::Escape($Value) }
}

AfterAll {
    foreach ($dir in $temps) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
}

Describe 'Publish.ps1' {
    BeforeAll {
        # Stand-ins for the real steps, which write what they were asked to do to a log.
        function Get-Stub([string]$Name) {
            @'
param([switch]$major, [switch]$minor)
"{name} major=$major minor=$minor in=$((Get-Location).Path)" | Add-Content -LiteralPath $env:PUBLISH_LOG
if ($env:PUBLISH_SAY -eq '{name}') { & (Get-Process -Id $PID).Path -NoProfile -Command "'{name} printed this'" }
if ($env:PUBLISH_FAIL -eq '{name}') { exit 3 }
if ($env:PUBLISH_THROW -eq '{name}') { throw '{name} broke' }
# (Waits for another step to start, so it passes only beside it)
if ($env:PUBLISH_MEET -eq '{name}') {
    $until = (Get-Date).AddSeconds(60)
    while (-not ((Get-Content -LiteralPath $env:PUBLISH_LOG -Raw) -match "(?m)^$env:PUBLISH_MEET_WITH") -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 50 }
    if (-not ((Get-Content -LiteralPath $env:PUBLISH_LOG -Raw) -match "(?m)^$env:PUBLISH_MEET_WITH")) { exit 4 }
}
'@.Replace('{name}', $Name)
        }
        # What builds the files the tests check, then the version, which changes only once everything has passed.
        $before = @('Minify') + @(if ($publishHasSiteMap) { 'BuildSiteMap' })
        $steps = $before + 'IncrementVersion'
        function Get-VersionLine($Result) { $Result.Lines | Where-Object { $_.StartsWith('IncrementVersion') } | Select-Object -First 1 }
        # The temporary folder has no Cargo.toml, package.json, or tests/powershell unless a test adds one, so no real
        # tests run.
        function Invoke-Publish([string[]]$Arguments = @(), [hashtable]$Environment = @{}, [hashtable]$Files = @{}) {
            $dir = New-TempFolder
            Copy-Item -LiteralPath (Join-Path $scripts 'Publish.ps1') -Destination (Join-Path $dir 'PowerShell' 'Publish.ps1')
            foreach ($step in 'IncrementVersion', 'Minify', 'BuildSiteMap', 'TestScripts') { Write-File $dir "PowerShell/$step.ps1" (Get-Stub $step) }
            foreach ($path in $Files.Keys) { Write-File $dir $path $Files[$path] }
            $log = Join-Path $dir 'publish.log'
            # Run from another folder, to show the steps still run from the project root.
            $result = Invoke-Script (Join-Path $dir 'PowerShell') (Join-Path $dir 'PowerShell' 'Publish.ps1') $Arguments (Join-Env @{ PUBLISH_LOG = $log }, $Environment)
            $lines = Read-Lines $log
            [pscustomobject]@{ Code = $result.Code; Output = $result.Output; Dir = $dir; Lines = $lines; Ran = @($lines | ForEach-Object { ($_ -split ' ')[0] }) }
        }
        # A package.json whose test scripts only write to the log, or fail.
        function Get-LogLine([string]$Name) { "node -e `"require('fs').appendFileSync(process.env.PUBLISH_LOG, '$Name' + require('os').EOL)`"" }
        # One that logs its name, then waits for another's to be logged (failing after a minute without it), so it
        # passes only when the two run at once.
        function Get-MeetLine([string]$Name, [string]$Other) {
            "node -e `"const fs = require('fs'); fs.appendFileSync(process.env.PUBLISH_LOG, '$Name' + require('os').EOL); const until = Date.now() + 60000; (function wait() { if (new RegExp('^$Other', 'm').test(fs.readFileSync(process.env.PUBLISH_LOG, 'utf8'))) return; if (Date.now() > until) process.exit(5); setTimeout(wait, 50); })();`""
        }
        # The order the steps ran in, those run at once (`$Together`) in name order where they come
        function Get-Order([string[]]$Ran, [string[]]$Together) {
            $first = [Array]::FindIndex([string[]]$Ran, [Predicate[string]] { param($r) $Together -contains $r })
            if ($first -lt 0) { return $Ran -join ', ' }
            $group = @($Ran[$first..($first + $Together.Count - 1)] | Sort-Object)
            (@($Ran | Select-Object -First $first) + $group + @($Ran | Select-Object -Skip ($first + $Together.Count))) -join ', '
        }
        function Get-PackageJson([hashtable]$Commands) { @{ 'package.json' = (@{ name = 'publish-tests'; private = $true; scripts = $Commands } | ConvertTo-Json) } }
        $scriptTests = @{ 'tests/powershell/Example.Tests.ps1' = '' }
        # A site that captures screenshots has PowerShell/screenshots.ps1, and Publish runs it to update them.
        $screenshots = @{ 'PowerShell/screenshots.ps1' = (Get-Stub 'screenshots') }
    }

    It 'runs every step in order from the project root, then says it is ready' {
        $result = Invoke-Publish
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be ($steps -join ', ')
        foreach ($line in $result.Lines) { $line | Should -MatchExactly (Text "in=$($result.Dir)") }
        Get-VersionLine $result | Should -MatchExactly (Text 'major=False minor=False')
        $result.Output | Should -MatchExactly (Text 'Ready to commit.')
    }

    # (2026-12-13: the committed Cargo.lock held the local checkouts of .cargo/config.toml, which cargo reads from the
    # folder it runs in, so CI's --locked refused it)
    It 'writes Cargo.lock from outside the project, with the dependencies first and the version last' {
        $bin = New-Bin @{ cargo = @{
                Sh  = "#!/bin/sh`necho `"cargo `$* in=`$PWD`" >> `"`$PUBLISH_LOG`"`n"
                Cmd = "@echo cargo %* in=%CD%>> `"%PUBLISH_LOG%`"`r`n"
            }
        }
        $files = @{ 'Cargo.toml' = "[package]`nname = `"app`"`n" }
        $result = Invoke-Publish '-SkipTests' $bin $files
        $result.Code | Should -Be 0 -Because $result.Output
        $manifest = Join-Path $result.Dir 'Cargo.toml'
        $updates = @($result.Lines | Where-Object { $_.StartsWith('cargo') })
        $updates.Count | Should -Be 3
        $updates[0] | Should -Be "cargo update in=$($result.Dir)"
        $updates[1] | Should -MatchExactly ('^' + (Text "cargo update --manifest-path $manifest in="))
        $updates[2] | Should -MatchExactly ('^' + (Text "cargo update --workspace --manifest-path $manifest in="))
        $updates[1..2] | ForEach-Object { $_ | Should -Not -MatchExactly (Text "in=$($result.Dir)") }
        $result.Ran[-1] | Should -Be 'cargo' -Because 'the version is in Cargo.lock too'
        # The other steps still run in the project
        Get-VersionLine $result | Should -MatchExactly (Text "in=$($result.Dir)")
        # The lock is written for crates.io whatever is skipped
        $skipped = Invoke-Publish '-SkipTests', '-SkipCargoUpdate', '-SkipIncrementVersion' $bin $files
        $skipped.Lines | Where-Object { $_.StartsWith('cargo') } | Should -MatchExactly '^cargo update --workspace --manifest-path '
    }

    # (2026-12-13: the app used what the local FabricUI had and the published one didn't: every test here passed, and only
    # the release's build failed)
    It 'a project built with local crates is checked with the published ones, from outside it, and a failure stops Publish' -Skip:(-not $checksPublished) {
        $cargo = {
            param([int]$Fail)
            New-Bin @{ cargo = @{
                    Sh  = "#!/bin/sh`necho `"cargo `$* in=`$PWD`" >> `"`$PUBLISH_LOG`"`n[ `"`$1`" = check ] && exit $Fail`nexit 0`n"
                    Cmd = "@echo cargo %* in=%CD%>> `"%PUBLISH_LOG%`"`r`n@if `"%1`"==`"check`" exit /b $Fail`r`n@exit /b 0`r`n"
                }
            }
        }
        $files = @{ 'Cargo.toml' = "[workspace]`n"; 'native/Cargo.toml' = "[package]`n"; '.cargo/config.toml' = "[patch.crates-io]`n" }
        $passed = Invoke-Publish -Environment (& $cargo 0) -Files $files
        $passed.Code | Should -Be 0 -Because $passed.Output
        $check = @($passed.Lines | Where-Object { $_.StartsWith('cargo check') })
        $check.Count | Should -Be 1
        $check[0] | Should -MatchExactly (Text 'cargo check --locked -p taskproxy-native --features web-view --manifest-path')
        $check[0] | Should -Not -MatchExactly (Text "in=$($passed.Dir)") -Because '.cargo/config.toml is read from the folder cargo runs in'
        $failed = Invoke-Publish -Environment (& $cargo 101) -Files $files
        $failed.Code | Should -Not -Be 0
        $failed.Output | Should -Match 'published\s+crates\s+failed'
        @($failed.Lines | Where-Object { $_.StartsWith('cargo test') }) | Should -BeNullOrEmpty
        # Without local crates, the tests build with the published ones already
        $files.Remove('.cargo/config.toml')
        $without = Invoke-Publish -Environment (& $cargo 0) -Files $files
        @($without.Lines | Where-Object { $_.StartsWith('cargo check') }) | Should -BeNullOrEmpty
    }

    It '-Version minor and -Version major are passed to IncrementVersion' {
        Get-VersionLine (Invoke-Publish '-Version', 'minor') | Should -MatchExactly (Text 'major=False minor=True')
        Get-VersionLine (Invoke-Publish '-Version', 'major') | Should -MatchExactly (Text 'major=True minor=False')
    }

    It 'an unknown -Version is refused before anything runs' {
        $result = Invoke-Publish '-Version', 'huge'
        $result.Code | Should -Not -Be 0
        $result.Ran -join ', ' | Should -Be ''
    }

    It '<Skip> leaves out <Step>' -ForEach $skipCases {
        $result = Invoke-Publish $Skip
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be (($steps | Where-Object { $_ -ne $Step }) -join ', ')
    }

    It 'a step that exits with an error stops Publish, and Publish fails, leaving the version alone' {
        $result = Invoke-Publish -Environment @{ PUBLISH_FAIL = 'Minify' }
        $result.Code | Should -Not -Be 0
        $result.Ran -join ', ' | Should -Be 'Minify'
        $result.Output | Should -MatchExactly (Text 'exit code 3')
        $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
    }

    It 'a step that throws stops Publish, and Publish fails' {
        $result = Invoke-Publish -Environment @{ PUBLISH_THROW = 'IncrementVersion' }
        $result.Code | Should -Not -Be 0
        $result.Ran -join ', ' | Should -Be ($steps -join ', ')
        $result.Output | Should -MatchExactly (Text 'IncrementVersion broke')
    }

    It 'a failed Publish leaves what it printed, and why it failed, in .logs' {
        $result = Invoke-Publish -Environment @{ PUBLISH_SAY = 'Minify'; PUBLISH_FAIL = 'Minify' }
        $result.Code | Should -Not -Be 0
        $logs = @(Get-ChildItem -LiteralPath (Join-Path $result.Dir '.logs') -Filter 'publish-*.log')
        $logs.Count | Should -Be 1
        $text = Get-Content -LiteralPath $logs[0].FullName -Raw
        # What a program it ran printed, and the error that stopped it
        $text | Should -MatchExactly (Text 'Minify printed this')
        $text | Should -MatchExactly (Text 'exit code 3')
        $result.Output | Should -MatchExactly (Text "What it printed is in $($logs[0].FullName)")
    }

    It 'a Publish that passes leaves no log, and each Publish first clears the logs before it' {
        $result = Invoke-Publish -Files @{ '.logs/publish-before.log' = 'an earlier failure'; '.logs/other.log' = 'another' }
        $result.Code | Should -Be 0 -Because $result.Output
        @(Get-ChildItem -LiteralPath (Join-Path $result.Dir '.logs') -Force).Count | Should -Be 0
    }

    It 'the project keeps .logs out of git' {
        $ignored = Get-Content -LiteralPath (Join-Path $Root '.gitignore')
        $ignored | Should -Contain '/.logs/'
    }

    It "runs the scripts' tests and the UI tests at once, once the files they test are ready, and before the version changes" {
        $result = Invoke-Publish -Environment @{ PUBLISH_MEET = 'TestScripts'; PUBLISH_MEET_WITH = 'npm-test' } -Files (Join-Env $scriptTests, (Get-PackageJson @{ test = (Get-MeetLine 'npm-test' 'TestScripts') }))
        $result.Code | Should -Be 0 -Because $result.Output
        Get-Order $result.Ran @('TestScripts', 'npm-test') | Should -Be (($before + 'npm-test', 'TestScripts', 'IncrementVersion') -join ', ')
        $result.Lines | Where-Object { $_.StartsWith('TestScripts') } | Should -MatchExactly (Text "in=$($result.Dir)")
    }

    It 'runs the unit tests and the browser tests at once when the tests are the one then the other' {
        $unit = Get-MeetLine 'unit' 'browser'
        $browser = Get-MeetLine 'browser' 'unit'
        $result = Invoke-Publish -Files (Get-PackageJson @{ test = "$unit && $browser"; 'test:unit' = $unit; 'test:browser' = $browser })
        $result.Code | Should -Be 0 -Because $result.Output
        Get-Order $result.Ran @('unit', 'browser') | Should -Be (($before + 'browser', 'unit', 'IncrementVersion') -join ', ')
        $result.Output | Should -MatchExactly (Text '== Run the unit tests')
        $result.Output | Should -MatchExactly (Text '== Run the browser tests')
    }

    It 'every check that failed is named, the others still run, and the version is left alone' {
        $result = Invoke-Publish -Environment @{ PUBLISH_FAIL = 'TestScripts' } -Files (Join-Env $scriptTests, (Get-PackageJson @{ test = "$(Get-LogLine 'npm-test') && node -e `"process.exit(2)`"" }))
        $result.Code | Should -Not -Be 0
        $result.Ran | Should -Contain 'npm-test'
        $result.Ran | Should -Not -Contain 'IncrementVersion'
        $result.Output | Should -MatchExactly (Text "Run the scripts' tests failed with exit code 3.")
        $result.Output | Should -MatchExactly (Text 'Run the UI tests failed with exit code 2.')
    }

    It "failing scripts' tests make Publish fail, before the version" {
        $result = Invoke-Publish -Environment @{ PUBLISH_FAIL = 'TestScripts' } -Files $scriptTests
        $result.Code | Should -Not -Be 0
        $result.Ran -join ', ' | Should -Be (($before + 'TestScripts') -join ', ')
        $result.Output | Should -MatchExactly (Text "Run the scripts' tests failed")
        $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
    }

    It 'runs the UI tests once the files they test are ready, and before the version changes' {
        $result = Invoke-Publish -Files (Get-PackageJson @{ test = (Get-LogLine 'npm-test') })
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be (($before + 'npm-test', 'IncrementVersion') -join ', ')
        $result.Output | Should -MatchExactly (Text 'Ready to commit.')
    }

    It 'runs test:min instead when the project has it, as its CI does' {
        $result = Invoke-Publish -Files (Get-PackageJson @{ test = (Get-LogLine 'npm-test'); 'test:min' = (Get-LogLine 'npm-test-min') })
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be (($before + 'npm-test-min', 'IncrementVersion') -join ', ')
    }

    It 'failing tests make Publish fail, and leave the version alone so running it again bumps it once' {
        $result = Invoke-Publish -Files (Get-PackageJson @{ test = 'node -e "process.exit(1)"' })
        $result.Code | Should -Not -Be 0
        $result.Ran -join ', ' | Should -Be ($before -join ', ')
        $result.Output | Should -MatchExactly (Text 'Run the UI tests failed')
        $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
    }

    It "a failed check's log holds each line its program printed once, its errors too" {
        $result = Invoke-Publish -Files (Get-PackageJson @{ test = 'node -e "console.log(''to stdout once''); console.error(''to stderr once''); process.exit(1)"' })
        $result.Code | Should -Not -Be 0
        $logs = @(Get-ChildItem -LiteralPath (Join-Path $result.Dir '.logs') -Filter 'publish-*.log')
        $lines = @(Get-Content -LiteralPath $logs[0].FullName)
        @($lines | Where-Object { $_ -ceq 'to stdout once' }).Count | Should -Be 1
        @($lines | Where-Object { $_ -ceq 'to stderr once' }).Count | Should -Be 1
    }

    if ($hasNative) {
        It "the native app's tests run when it has one, and their failing stops Publish before the version" {
            # A stand-in cargo first on the PATH that logs what it was asked to run, or fails.
            $cargo = {
                param([bool]$Fail)
                New-Bin @{ cargo = @{
                        Sh  = "#!/bin/sh`necho `"cargo `$*`" >> `"`$PUBLISH_LOG`"`nexit $([int]$Fail)`n"
                        Cmd = "@echo cargo %*>> `"%PUBLISH_LOG%`"`r`n@exit /b $([int]$Fail)`r`n"
                    }
                }
            }
            $files = @{ 'native/Cargo.toml' = "[package]`nname = `"native`"`n" }
            $passed = Invoke-Publish -Environment (& $cargo $false) -Files $files
            $passed.Code | Should -Be 0 -Because $passed.Output
            $passed.Lines | Should -Contain 'cargo test -p taskproxy-native --no-default-features --features record'
            $failed = Invoke-Publish -Environment (& $cargo $true) -Files $files
            $failed.Code | Should -Not -Be 0
            $failed.Output | Should -MatchExactly (Text "Run the native app's tests failed")
            # (The Rust tests run at once, so each of them ran, and failed)
            @($failed.Ran | Select-Object -Skip $before.Count | Select-Object -Unique) | Should -Be @('cargo')
            ($failed.Ran | Select-Object -First $before.Count) -join ', ' | Should -Be ($before -join ', ')
        }
    }

    It '-SkipTests leaves out the tests' {
        $result = Invoke-Publish '-SkipTests' -Files (Join-Env $scriptTests, (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }))
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be ($steps -join ', ')
    }

    if ($hasSiteScreenshots) {
        It 'runs screenshots.ps1 after the other steps and before the tests, from the project root' {
            $result = Invoke-Publish -Files (Join-Env $screenshots, (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }))
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ', ' | Should -Be (($before + 'screenshots', 'npm-test', 'IncrementVersion') -join ', ')
            $result.Lines | Where-Object { $_.StartsWith('screenshots') } | Should -MatchExactly (Text "in=$($result.Dir)")
            $result.Output | Should -MatchExactly (Text 'Update the screenshots')
        }

        It '-SkipScreenshots leaves out screenshots.ps1' {
            $result = Invoke-Publish '-SkipScreenshots' -Files $screenshots
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ', ' | Should -Be ($steps -join ', ')
        }

        It 'a failing screenshots.ps1 stops Publish before the tests' {
            $result = Invoke-Publish -Environment @{ PUBLISH_FAIL = 'screenshots' } -Files (Join-Env $screenshots, (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }))
            $result.Code | Should -Not -Be 0
            $result.Ran -join ', ' | Should -Be (($before + 'screenshots') -join ', ')
            $result.Output | Should -MatchExactly (Text 'Update the screenshots failed')
            $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
        }
    }

    if ($hasWorker) {
        Context 'with components that call webui.worker' {
            BeforeAll {
                # A stand-in wasm-pack, first on the PATH, that logs its arguments and folder, or fails.
                $wasmPack = New-Bin @{ 'wasm-pack' = @{
                        Sh  = "#!/bin/sh`necho `"wasm-pack `$* in=`$(pwd)`" >> `"`$PUBLISH_LOG`"`n[ `"`$PUBLISH_FAIL`" = `"wasm-pack`" ] && exit 4`nexit 0`n"
                        Cmd = "@echo wasm-pack %* in=%CD%>> `"%PUBLISH_LOG%`"`r`n@if `"%PUBLISH_FAIL%`"==`"wasm-pack`" exit /b 4`r`n@exit /b 0`r`n"
                    }
                }
                $workerTool = @{ 'webapp/wc/tool.js' = 'webui.worker.run_tool();' }
            }

            It 'builds webapp/pkg with wasm-pack before the UI tests when a component calls webui.worker' {
                $result = Invoke-Publish -Environment $wasmPack -Files (Join-Env (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }), $workerTool)
                $result.Code | Should -Be 0 -Because $result.Output
                $result.Ran -join ', ' | Should -Be (($before + 'wasm-pack', 'npm-test', 'IncrementVersion') -join ', ')
                $build = $result.Lines | Where-Object { $_.StartsWith('wasm-pack') }
                $build | Should -MatchExactly (Text 'build --target web --out-dir pkg')
                $build | Should -MatchExactly (Text "in=$(Join-Path $result.Dir 'webapp')")
            }

            It 'does not build webapp/pkg when only min files, or no components, call webui.worker' {
                $minOnly = Invoke-Publish -Environment $wasmPack -Files (Join-Env (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }), @{
                        'webapp/wc/tool.js'    = 'webui.alert("no worker here");'
                        'webapp/wc/old.min.js' = 'webui.worker.run_tool();'
                    })
                $minOnly.Code | Should -Be 0 -Because $minOnly.Output
                $minOnly.Ran -join ', ' | Should -Be (($before + 'npm-test', 'IncrementVersion') -join ', ')
                $noComponents = Invoke-Publish -Environment $wasmPack -Files (Get-PackageJson @{ test = (Get-LogLine 'npm-test') })
                $noComponents.Ran -join ', ' | Should -Be (($before + 'npm-test', 'IncrementVersion') -join ', ')
            }

            It 'a failed worker build stops Publish before the UI tests' {
                $result = Invoke-Publish -Environment (Join-Env $wasmPack, @{ PUBLISH_FAIL = 'wasm-pack' }) -Files (Join-Env (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }), $workerTool)
                $result.Code | Should -Not -Be 0
                $result.Ran -join ', ' | Should -Be (($before + 'wasm-pack') -join ', ')
                $result.Output | Should -MatchExactly (Text 'Build the Rust worker for the UI tests failed')
                $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
            }
        }
    }

    if ($hasPrerender) {
        Context 'with pages to prerender' {
            BeforeAll {
                # A stand-in webapp_post_build, first on the PATH, that logs its arguments and folder, or fails.
                $postBuild = New-Bin @{ webapp_post_build = @{
                        Sh  = "#!/bin/sh`necho `"webapp_post_build `$* in=`$(pwd)`" >> `"`$PUBLISH_LOG`"`n[ `"`$PUBLISH_FAIL`" = `"webapp_post_build`" ] && exit 5`nexit 0`n"
                        Cmd = "@echo webapp_post_build %* in=%CD%>> `"%PUBLISH_LOG%`"`r`n@if `"%PUBLISH_FAIL%`"==`"webapp_post_build`" exit /b 5`r`n@exit /b 0`r`n"
                    }
                }
                $sitePages = @{ 'webapp/d/root.md' = '# Home' }
                function Get-PostBuild($Result) { @($Result.Lines | Where-Object { $_.StartsWith('webapp_post_build') }) }
            }

            It 'prerenders the pages in webapp after the other steps and before the screenshots and tests' {
                $result = Invoke-Publish -Environment $postBuild -Files (Join-Env $sitePages, $screenshots, (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }))
                $result.Code | Should -Be 0 -Because $result.Output
                $result.Ran -join ', ' | Should -Be (($before + 'webapp_post_build', 'screenshots', 'npm-test', 'IncrementVersion') -join ', ')
                $prerender = @(Get-PostBuild $result)[0]
                $prerender | Should -MatchExactly (Text 'webapp_post_build prerender in=')
                $prerender | Should -MatchExactly (Text "in=$(Join-Path $result.Dir 'webapp')")
                $result.Output | Should -MatchExactly (Text 'Prerender the pages')
            }

            It 'builds the search index after prerendering when the site shell has webui-site-search' {
                $shell = @{ 'webapp/index.html' = '<header slot="header"><webui-site-search></webui-site-search></header>' }
                $result = Invoke-Publish -Environment $postBuild -Files (Join-Env $sitePages, $shell)
                $result.Code | Should -Be 0 -Because $result.Output
                $postBuildLines = @(Get-PostBuild $result)
                ($postBuildLines | ForEach-Object { ($_ -split ' ')[1] }) -join ', ' | Should -Be 'prerender, search-index'
                $postBuildLines[1] | Should -MatchExactly (Text "in=$(Join-Path $result.Dir 'webapp')")
                $result.Output | Should -MatchExactly (Text 'Build the search index')
            }

            It 'builds no search index for a site without webui-site-search, or without an index.html' {
                foreach ($files in (Join-Env $sitePages, @{ 'webapp/index.html' = '<header slot="header"></header>' }), $sitePages) {
                    $result = Invoke-Publish -Environment $postBuild -Files $files
                    $result.Code | Should -Be 0 -Because $result.Output
                    ((Get-PostBuild $result) | ForEach-Object { ($_ -split ' ')[1] }) -join ', ' | Should -Be 'prerender'
                }
            }

            It 'does not prerender when the project has no pages in webapp/d' {
                $result = Invoke-Publish -Environment $postBuild
                $result.Code | Should -Be 0 -Because $result.Output
                $result.Ran -join ', ' | Should -Be ($steps -join ', ')
            }

            It '-SkipPrerender leaves out the prerendered pages' {
                $result = Invoke-Publish '-SkipPrerender' -Environment $postBuild -Files $sitePages
                $result.Code | Should -Be 0 -Because $result.Output
                $result.Ran -join ', ' | Should -Be ($steps -join ', ')
            }

            It 'a failed prerender stops Publish before the screenshots and tests' {
                $result = Invoke-Publish -Environment (Join-Env $postBuild, @{ PUBLISH_FAIL = 'webapp_post_build' }) -Files (Join-Env $sitePages, $screenshots, (Get-PackageJson @{ test = (Get-LogLine 'npm-test') }))
                $result.Code | Should -Not -Be 0
                $result.Ran -join ', ' | Should -Be (($before + 'webapp_post_build') -join ', ')
                $result.Output | Should -MatchExactly (Text 'Prerender the pages failed with exit code 5')
                $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
            }
        }
    }

    if ($hasSearch) {
        It 'builds the search engine before minifying when the project has PowerShell/BuildSearch.ps1' {
            $result = Invoke-Publish -Files @{ 'PowerShell/BuildSearch.ps1' = (Get-Stub 'BuildSearch') }
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ', ' | Should -Be ((@('BuildSearch') + $steps) -join ', ')
            $result.Lines[0] | Should -MatchExactly (Text "in=$($result.Dir)")
        }
    }
}

Describe 'Minify.ps1' {
    BeforeAll {
        # A stand-in esbuild, so these tests need no network or Node: it says its version, notes each call's arguments in
        # calls.txt beside it, and writes each file's .min copy, failing on a file that says it cannot be parsed.
        $standIn = @'
if ($args[0] -eq '--version') { 'stand-in'; exit 0 }
Add-Content -LiteralPath (Join-Path $PSScriptRoot 'calls.txt') -Value ($args -join ' ')
foreach ($file in $args | Where-Object { -not $_.StartsWith('--') }) {
    $full = [System.IO.Path]::GetFullPath($file, (Get-Location).ProviderPath)
    $text = [System.IO.File]::ReadAllText($full)
    if ($text.Contains('cannot be parsed')) { [Console]::Error.WriteLine("$file cannot be parsed"); exit 1 }
    [System.IO.File]::WriteAllText(($full -replace '\.(js|css)$', '.min.$1'), "minified $text")
}
exit 0
'@
        $flags = '--minify --outdir=. --outbase=. --out-extension:.js=.min.js --out-extension:.css=.min.css --log-level=warning'
        function Invoke-Minify([hashtable]$Files, [string[]]$Arguments = @()) {
            $dir = New-TempFolder
            Copy-Item -LiteralPath (Join-Path $scripts 'Minify.ps1') -Destination (Join-Path $dir 'PowerShell' 'Minify.ps1')
            foreach ($path in $Files.Keys) { Write-File $dir $path $Files[$path] }
            $bin = New-TempFolder
            Write-File $bin 'esbuild.ps1' $standIn
            $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'Minify.ps1') $Arguments @{ ESBUILD_BINARY_PATH = (Join-Path $bin 'esbuild.ps1') }
            $result | Add-Member -NotePropertyName Dir -NotePropertyValue $dir
            $result | Add-Member -NotePropertyName Calls -NotePropertyValue (Read-Lines (Join-Path $bin 'calls.txt')) -PassThru
        }
        function Test-Has($Result, [string]$Path) { Test-Path -LiteralPath (Join-Path $Result.Dir $Path) }
    }

    It 'a site has its components, root files, and CSS minified, and nothing else' {
        $result = Invoke-Minify @{
            'webapp/wc/sum.js'                  = 'sum'
            'webapp/root_files/start.js'        = 'start'
            'webapp/css/app.css'                = 'app'
            'webapp/wc/vendor/library.js'       = 'library'
            'webapp/wc/node_modules/package.js' = 'package'
            'webapp/wc/done.min.js'             = 'kept'
            'webapp/d/notes.js'                 = 'notes'
        }
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Minified 3 files with esbuild stand-in.')
        $result.Calls | Should -Be @("webapp/css/app.css webapp/root_files/start.js webapp/wc/sum.js $flags")
        Read-File $result.Dir 'webapp/wc/sum.min.js' | Should -Be 'minified sum'
        Read-File $result.Dir 'webapp/css/app.min.css' | Should -Be 'minified app'
        Read-File $result.Dir 'webapp/wc/done.min.js' | Should -Be 'kept'
    }

    It 'without a webapp folder, wc, root_files, and css are minified, leaving out the component template' {
        $result = Invoke-Minify @{ 'wc/sum.js' = 'sum'; 'wc/template.js' = 'template'; 'css/app.css' = 'app'; 'lib/other.js' = 'other' }
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Calls | Should -Be @("css/app.css wc/sum.js $flags")
    }

    It 'the CDN has its cdn folder minified' {
        $result = Invoke-Minify @{ 'cdn/webui/sum.js' = 'sum'; 'wc/other.js' = 'other' }
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Calls | Should -Be @("cdn/webui/sum.js $flags")
    }

    It '-Path and -Exclude choose the files' {
        $result = Invoke-Minify @{ 'lib/sum.js' = 'sum'; 'lib/skip.js' = 'skip'; 'wc/other.js' = 'other' } '-Path', 'lib', '-Exclude', 'lib/skip.js'
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Calls | Should -Be @("lib/sum.js $flags")
    }

    It 'more than 50 files are given to esbuild 50 at a time' {
        $files = @{}
        foreach ($i in 1..51) { $files['wc/f{0:d2}.js' -f $i] = "$i" }
        $result = Invoke-Minify $files
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Minified 51 files with esbuild stand-in.')
        $result.Calls | Should -Be @(
            ((1..50 | ForEach-Object { 'wc/f{0:d2}.js' -f $_ }) -join ' ') + " $flags"
            "wc/f51.js $flags"
        )
    }

    It 'a file esbuild cannot parse makes Minify fail' {
        $result = Invoke-Minify @{ 'wc/broken.js' = 'cannot be parsed' }
        $result.Code | Should -Not -Be 0
        $result.Output | Should -MatchExactly (Text 'wc/broken.js cannot be parsed')
        $result.Output | Should -MatchExactly (Text 'esbuild could not minify the files (exit code 1).')
    }

    It 'with nothing to minify it says so, without starting esbuild' {
        $result = Invoke-Minify @{ 'wc/readme.txt' = 'x' }
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'No CSS or JavaScript files to minify')
        $result.Calls.Count | Should -Be 0
    }

    It 'an ESBUILD_BINARY_PATH that is not a file makes Minify fail, saying so' {
        $dir = New-TempFolder
        Copy-Item -LiteralPath (Join-Path $scripts 'Minify.ps1') -Destination (Join-Path $dir 'PowerShell' 'Minify.ps1')
        Write-File $dir 'wc/sum.js' 'sum'
        $missing = Join-Path $dir 'no-esbuild'
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'Minify.ps1') @() @{ ESBUILD_BINARY_PATH = $missing }
        $result.Code | Should -Not -Be 0
        # (The error view wraps long lines, so the message is checked in its parts.)
        $result.Output | Should -MatchExactly (Text 'ESBUILD_BINARY_PATH is set to')
        $result.Output | Should -MatchExactly (Text 'not a file.')
        Test-Path -LiteralPath (Join-Path $dir 'wc/sum.min.js') | Should -BeFalse
    }

    It 'a site in a folder named with [ ] in it is found as a site, its folders never read as wildcards' {
        # (2026-12-10: Test-Path read the folder's [ ] as a wildcard, found no webapp folder, and looked in the wrong ones)
        $dir = New-TempFolder -Name 'a [b] c'
        Copy-Item -LiteralPath (Join-Path $scripts 'Minify.ps1') -Destination (Join-Path $dir 'PowerShell' 'Minify.ps1')
        Write-File $dir 'webapp/wc/readme.txt' 'x'
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'Minify.ps1')
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'No CSS or JavaScript files to minify in webapp/wc, webapp/root_files, webapp/css.')
    }
}

Describe 'IncrementVersion.ps1' {
    BeforeAll {
        # The version is in the service worker, or for an app with none, its native/Cargo.toml (Task Proxy). The files
        # that hold it are found with git, so this works the same in every repo without listing each one's files here.
        $worker = 'webapp/root_files/service-worker.js', 'cdn/service-worker.js', 'root_files/service-worker.js' |
            Where-Object { Test-Path -LiteralPath (Join-Path $root $_) } | Select-Object -First 1
        $current = if ($worker) {
            [regex]::Match((Read-File $root $worker), "currentVersion = '([^']+)'").Groups[1].Value
        }
        else {
            [regex]::Match((Read-File $root 'native/Cargo.toml'), '(?m)^version = "([^"]+)"').Groups[1].Value
        }
        $found = Invoke-Program 'git' @('grep', '--untracked', '-lF', $current, '--', '.', ':!*.lock', ':!package-lock.json', ':!*.spec.mjs', ':!*.Tests.ps1') $root
        $versionFiles = @($found.Output.Trim() -split '\r?\n' | Where-Object { $_ })
        function New-VersionFolder {
            $dir = New-TempFolder
            # Some versions of it load helper scripts from beside it.
            Get-ChildItem -LiteralPath $scripts -Filter '*.ps1' | ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $dir 'PowerShell' $_.Name) }
            $dir
        }
    }

    It 'finds the files that hold the version' {
        $current | Should -Match '^\d+\.\d+\.\d+$'
        $versionFiles.Count | Should -BeGreaterThan 0 -Because $found.Output
    }

    It 'with no version to find, it fails so Publish stops' {
        $dir = New-VersionFolder
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'IncrementVersion.ps1')
        $result.Code | Should -Not -Be 0 -Because $result.Output
    }
}

Describe 'TestScripts.ps1' {
    It 'runs the tests from a folder named with [ ] in it, which is never read as a wildcard' {
        # (2026-12-10: Push-Location read the folder's [ ] as a wildcard, found no such folder, and no test ran)
        $dir = New-TempFolder -Name 'a [b] c'
        Copy-Item -LiteralPath (Join-Path $scripts 'TestScripts.ps1') -Destination (Join-Path $dir 'PowerShell' 'TestScripts.ps1')
        Write-File $dir 'tests/powershell/One.Tests.ps1' "Describe 'one' { It 'passes' { 1 | Should -Be 1 } }`n"
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'TestScripts.ps1')
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Tests Passed: 1,')
    }

    It 'shares the tests out into parts that run at once, each in a PowerShell of its own' {
        $dir = New-TempFolder
        Copy-Item -LiteralPath (Join-Path $scripts 'TestScripts.ps1') -Destination (Join-Path $dir 'PowerShell' 'TestScripts.ps1')
        # (Each test waits for the other to start, so they pass only when they run at the same time)
        $meet = Join-Path $dir 'meet'
        New-Item -ItemType Directory -Path $meet | Out-Null
        foreach ($name in 'One', 'Two') {
            $other = if ($name -eq 'One') { 'Two' } else { 'One' }
            Write-File $dir "tests/powershell/$name.Tests.ps1" @"
Describe '$name' {
    It 'runs beside the other' {
        Set-Content -LiteralPath '$meet/$name' -Value `$PID
        `$until = (Get-Date).AddSeconds(60)
        while (-not (Test-Path -LiteralPath '$meet/$other') -and (Get-Date) -lt `$until) { Start-Sleep -Milliseconds 50 }
        Test-Path -LiteralPath '$meet/$other' | Should -BeTrue
    }
}
"@
        }
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'TestScripts.ps1') @('-Parts', '2')
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Tests Passed: 2, Failed: 0, Skipped: 0, in 2 parts')
        (Get-Content -LiteralPath "$meet/One") | Should -Not -Be (Get-Content -LiteralPath "$meet/Two")
    }

    It 'a failing test fails the run, and the other parts still run and are shown' {
        $dir = New-TempFolder
        Copy-Item -LiteralPath (Join-Path $scripts 'TestScripts.ps1') -Destination (Join-Path $dir 'PowerShell' 'TestScripts.ps1')
        Write-File $dir 'tests/powershell/Good.Tests.ps1' "Describe 'good' { It 'passes' { 1 | Should -Be 1 } }`n"
        Write-File $dir 'tests/powershell/Bad.Tests.ps1' "Describe 'bad' { It 'fails' { 1 | Should -Be 2 } }`n"
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'TestScripts.ps1') @('-Parts', '2')
        $result.Code | Should -Not -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Tests Passed: 1, Failed: 1, Skipped: 0, in 2 parts')
        $result.Output | Should -MatchExactly (Text '[+] passes')
    }

    It "a file whose tests can't be found fails the run with its error" {
        $dir = New-TempFolder
        Copy-Item -LiteralPath (Join-Path $scripts 'TestScripts.ps1') -Destination (Join-Path $dir 'PowerShell' 'TestScripts.ps1')
        Write-File $dir 'tests/powershell/Good.Tests.ps1' "Describe 'good' { It 'passes' { 1 | Should -Be 1 } }`n"
        Write-File $dir 'tests/powershell/Broken.Tests.ps1' "Describe 'broken' { throw 'cannot set up' }`n"
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'TestScripts.ps1')
        $result.Code | Should -Not -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'cannot set up')
    }
}

Describe 'StressTests.ps1' {
    BeforeAll {
        # A project in a git repo, with a stand-in npx first on the PATH that logs what it was asked to run, or fails.
        function New-Project([hashtable]$Files = @{}, [hashtable]$OldFiles = @{}, [hashtable]$Commands = @{ test = 'playwright test --project=live-cdn' }, [string]$Name) {
            $dir = New-TempFolder -Name $Name
            Copy-Item -LiteralPath (Join-Path $scripts 'StressTests.ps1') -Destination (Join-Path $dir 'PowerShell' 'StressTests.ps1')
            Write-File $dir 'package.json' (@{ name = 'stress-tests'; private = $true; scripts = $Commands } | ConvertTo-Json)
            $git = {
                param([string[]]$Arguments, [hashtable]$Environment = @{})
                $run = Invoke-Program 'git' $Arguments $dir $Environment
                if ($run.Code) { throw "git $($Arguments -join ' ') failed: $($run.Output)" }
            }
            & $git @('init', '-q')
            & $git @('config', 'user.email', 'tests@example.com')
            & $git @('config', 'user.name', 'Tests')
            & $git @('config', 'commit.gpgsign', 'false')
            # Files committed 30 days ago, which a week's changes leave out.
            $old = [DateTime]::UtcNow.AddDays(-30).ToString('o')
            $initial = Join-Env @{ 'tests/a.spec.mjs' = ''; 'tests/b.spec.mjs' = '' }, $OldFiles
            foreach ($path in $initial.Keys) { Write-File $dir $path $initial[$path] }
            & $git @('add', '-A')
            & $git @('commit', '-q', '-m', 'old') @{ GIT_AUTHOR_DATE = $old; GIT_COMMITTER_DATE = $old }
            foreach ($path in $Files.Keys) { Write-File $dir $path $Files[$path] }
            if ($Files.Count) {
                & $git @('add', '-A')
                & $git @('commit', '-q', '-m', 'this week')
            }
            $path = New-Bin @{ npx = @{
                    Sh  = "#!/bin/sh`necho `"npx `$* nocache=`$PW_NO_CACHE`" >> `"`$STRESS_LOG`"`n[ -n `"`$STRESS_FAIL`" ] && exit 1`nexit 0`n"
                    Cmd = "@echo npx %* nocache=%PW_NO_CACHE%>> `"%STRESS_LOG%`"`r`n@if not `"%STRESS_FAIL%`"==`"`" exit /b 1`r`n@exit /b 0`r`n"
                }
            }
            [pscustomobject]@{ Dir = $dir; Path = $path; Log = (Join-Path $dir 'stress.log') }
        }
        function Invoke-Stress($Project, [string[]]$Arguments = @(), [hashtable]$Environment = @{}) {
            $result = Invoke-Script $Project.Dir (Join-Path $Project.Dir 'PowerShell' 'StressTests.ps1') $Arguments (Join-Env $Project.Path, @{ STRESS_LOG = $Project.Log; PW_NO_CACHE = '' }, $Environment)
            $result | Add-Member -NotePropertyName Ran -NotePropertyValue (Read-Lines $Project.Log) -PassThru
        }
        # A test cache entry, as tests/support/test-cache.mjs writes one, for a test in the spec that used these files.
        function Get-Entry([string]$Spec, [string[]]$Used) {
            $deps = [ordered]@{}
            foreach ($file in $Used) { $deps["file:$file"] = 'x' }
            @{ id = "min > $Spec > a test"; deps = $deps } | ConvertTo-Json -Compress
        }
    }

    It 'with nothing changed in the last week it says so and runs nothing' {
        $result = Invoke-Stress (New-Project)
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Nothing changed in the last 7 days')
        $result.Ran -join ', ' | Should -Be ''
    }

    It 'a change this week stresses every spec without a cache, many times, under load, with no retries or cache' {
        $result = Invoke-Stress (New-Project -Files @{ 'webapp/page.md' = 'new' })
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be 'npx playwright test --repeat-each=10 --workers=150% --retries=0 --timeout=60000 --reporter=dot --project=live-cdn nocache=1'
        $result.Output | Should -MatchExactly (Text 'Every test passed 10 times under load.')
    }

    It 'runs from a folder named with [ ] in it, which is never read as a wildcard' {
        # (2026-12-10: Push-Location read the folder's [ ] as a wildcard, found no such folder, and the script stopped)
        $result = Invoke-Stress (New-Project -Files @{ 'webapp/page.md' = 'new' } -Name 'a [b] c')
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran.Count | Should -Be 1
    }

    It 'work not committed yet counts as a change' {
        $project = New-Project
        Write-File $project.Dir 'webapp/new.md' 'not committed'
        (Invoke-Stress $project).Ran.Count | Should -Be 1
    }

    It 'with the test cache, only the specs whose tests used a changed file are stressed' {
        $project = New-Project -Files @{ 'wc/changed.js' = 'new' } -Commands @{ test = 'playwright test'; 'test:min' = 'playwright test --project=min' }
        Write-File $project.Dir '.test-cache/1.json' (Get-Entry 'tests/a.spec.mjs' 'wc/changed.js', 'index.html')
        Write-File $project.Dir '.test-cache/2.json' (Get-Entry 'tests/b.spec.mjs' 'wc/other.js', 'index.html')
        $result = Invoke-Stress $project
        $result.Code | Should -Be 0 -Because $result.Output
        # The files CI tests: the minified ones, for a project with test:min.
        $result.Ran -join ', ' | Should -Be 'npx playwright test tests/a.spec.mjs --repeat-each=10 --workers=150% --retries=0 --timeout=60000 --reporter=dot --project=min nocache=1'
    }

    It 'with the test cache, a change nothing uses stresses nothing' {
        $project = New-Project -Files @{ 'Docs/notes.md' = 'new' }
        Write-File $project.Dir '.test-cache/1.json' (Get-Entry 'tests/a.spec.mjs' 'wc/a.js')
        $result = Invoke-Stress $project
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Nothing the UI tests use changed')
        $result.Ran -join ', ' | Should -Be ''
    }

    It 'a changed test setup stresses every spec, even with the cache' {
        $project = New-Project -Files @{ 'tests/support/helpers.mjs' = 'new' }
        Write-File $project.Dir '.test-cache/1.json' (Get-Entry 'tests/a.spec.mjs' 'wc/a.js')
        (Invoke-Stress $project).Ran[0] | Should -MatchExactly '^npx playwright test --repeat-each=10'
    }

    It '-Days, -Repeat, and -All choose what runs and how often' {
        $project = New-Project
        (Invoke-Stress $project '-Days', '60').Ran.Count | Should -Be 1
        (Invoke-Stress $project '-All', '-Repeat', '3').Ran[-1] | Should -MatchExactly (Text '--repeat-each=3')
    }

    It 'a test that fails under load makes the script fail' {
        $result = Invoke-Stress (New-Project -Files @{ 'webapp/page.md' = 'new' }) -Environment @{ STRESS_FAIL = '1' }
        $result.Code | Should -Not -Be 0
        $result.Output | Should -MatchExactly (Text 'Some tests failed under load.')
    }
}

Describe 'StressTests.ps1 with Rust tests' {
    BeforeAll {
        # A Rust project in a git repo, with a stand-in cargo first on the PATH that says it built one test binary: a
        # stand-in that logs what it was asked and where, and says a test failed when asked to.
        function New-RustProject([hashtable]$Files = @{}) {
            $dir = New-TempFolder
            Copy-Item -LiteralPath (Join-Path $scripts 'StressTests.ps1') -Destination (Join-Path $dir 'PowerShell' 'StressTests.ps1')
            Write-File $dir 'Cargo.toml' "[workspace]`nmembers = [`"app`"]`n"
            $git = {
                param([string[]]$Arguments, [hashtable]$Environment = @{})
                $run = Invoke-Program 'git' $Arguments $dir $Environment
                if ($run.Code) { throw "git $($Arguments -join ' ') failed: $($run.Output)" }
            }
            & $git @('init', '-q')
            & $git @('config', 'user.email', 'tests@example.com')
            & $git @('config', 'user.name', 'Tests')
            & $git @('config', 'commit.gpgsign', 'false')
            $old = [DateTime]::UtcNow.AddDays(-30).ToString('o')
            Write-File $dir 'app/Cargo.toml' "[package]`nname = `"app`"`n"
            Write-File $dir 'app/src/lib.rs' ''
            & $git @('add', '-A')
            & $git @('commit', '-q', '-m', 'old') @{ GIT_AUTHOR_DATE = $old; GIT_COMMITTER_DATE = $old }
            foreach ($path in $Files.Keys) { Write-File $dir $path $Files[$path] }
            if ($Files.Count) {
                & $git @('add', '-A')
                & $git @('commit', '-q', '-m', 'this week')
            }
            $tests = New-Bin @{ 'app-tests' = @{
                    Sh  = "#!/bin/sh`necho `"ran `$* in `$(pwd)`" >> `"`$STRESS_LOG`"`nif [ -n `"`$STRESS_CPUS`" ]; then grep Cpus_allowed_list /proc/self/status >> `"`$STRESS_CPUS`"; fi`nif [ -n `"`$STRESS_RUST_FAIL`" ]; then echo `"test app::tests::flaky ... FAILED`"; exit 101; fi`necho `"test app::tests::steady ... ok`"`n"
                    Cmd = "@echo ran %* in %CD%>> `"%STRESS_LOG%`"`r`n@if not `"%STRESS_RUST_FAIL%`"==`"`" (echo test app::tests::flaky ... FAILED& exit /b 101)`r`n@echo test app::tests::steady ... ok`r`n"
                }
            }
            $bin = ($tests.PATH -split [regex]::Escape([string][System.IO.Path]::PathSeparator))[0]
            $binary = if ($IsWindows) { Join-Path $bin 'app-tests.cmd' } else { Join-Path $bin 'app-tests' }
            $built = @{ reason = 'compiler-artifact'; executable = $binary; profile = @{ test = $true }; manifest_path = (Join-Path $dir 'app' 'Cargo.toml') } | ConvertTo-Json -Compress
            Write-File $dir 'built.json' "{`"reason`":`"build-finished`"}`n$built`n"
            $path = New-Bin @{ cargo = @{
                    Sh  = "#!/bin/sh`necho `"cargo `$*`" >> `"`$STRESS_LOG`"`ncat `"`$STRESS_BUILT`"`n"
                    Cmd = "@echo cargo %*>> `"%STRESS_LOG%`"`r`n@type `"%STRESS_BUILT%`"`r`n"
                }
            }
            [pscustomobject]@{ Dir = $dir; Path = $path; Log = (Join-Path $dir 'stress.log'); Built = (Join-Path $dir 'built.json') }
        }
        function Invoke-RustStress($Project, [string[]]$Arguments = @(), [hashtable]$Environment = @{}) {
            $result = Invoke-Script $Project.Dir (Join-Path $Project.Dir 'PowerShell' 'StressTests.ps1') $Arguments (Join-Env $Project.Path, @{ STRESS_LOG = $Project.Log; STRESS_BUILT = $Project.Built }, $Environment)
            $result | Add-Member -NotePropertyName Ran -NotePropertyValue (Read-Lines $Project.Log) -PassThru
        }
    }

    It 'a Rust change builds the tests once and runs three copies of each binary from its package, each round' {
        $project = New-RustProject -Files @{ 'app/src/lib.rs' = 'pub fn new() {}' }
        $result = Invoke-RustStress $project '-Repeat', '2'
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran[0] | Should -Be 'cargo test --no-run --message-format=json'
        $runs = @($result.Ran | Select-Object -Skip 1)
        $runs.Count | Should -Be 6
        $runs | ForEach-Object { $_ | Should -MatchExactly ((Text 'in ') + '.*' + (Text 'app') + '$') }
        $result.Output | Should -MatchExactly (Text 'Every Rust test passed 6 times under load.')
    }

    It 'a change no Rust test uses stresses none' {
        $result = Invoke-RustStress (New-RustProject -Files @{ 'Docs/notes.md' = 'new' })
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Output | Should -MatchExactly (Text 'Nothing the Rust tests use changed')
        $result.Ran -join ', ' | Should -Be ''
    }

    It '-Name stresses only the tests named, whatever changed' {
        $result = Invoke-RustStress (New-RustProject) '-Name', 'app::tests::steady', '-Repeat', '2'
        $result.Code | Should -Be 0 -Because $result.Output
        @($result.Ran | Select-Object -Skip 1 | Where-Object { $_ -match '^ran app::tests::steady in ' }).Count | Should -Be 6
    }

    It 'copies are kept to the first processor the script may run on, which need not be the first of the computer' {
        $project = New-RustProject -Files @{ 'app/src/lib.rs' = 'pub fn new() {}' }
        if ($IsLinux) {
            # (The kernel's list, as taskset reads it: .NET's mask holds only the first 64 processors, and is empty when
            # every one allowed is past them)
            $list = (@(Get-Content -LiteralPath '/proc/self/status' | Where-Object { $_ -like 'Cpus_allowed_list:*' })[0] -split ':\s*')[1]
            $allowed = @($list -split ',' | ForEach-Object { $from, $to = $_ -split '-'; if ($to) { ([int]$from)..([int]$to) } else { [int]$from } })
            $allowed.Count | Should -BeGreaterThan 0 -Because "the kernel names the processors allowed: $list"
        }
        else {
            $mask = try { [long][System.Diagnostics.Process]::GetCurrentProcess().ProcessorAffinity } catch { [long]0 }
            $allowed = @(0..63 | Where-Object { $mask -band ([long]1 -shl $_) })
        }
        $cpus = Join-Path $project.Dir 'cpus.log'
        $environment = Join-Env $project.Path, @{ STRESS_LOG = $project.Log; STRESS_BUILT = $project.Built; STRESS_CPUS = $cpus }
        $script = @('-NoProfile', '-NonInteractive', '-File', (Join-Path $project.Dir 'PowerShell' 'StressTests.ps1'), '-Repeat', '2')
        if ($IsLinux) {
            # Allowed only the last processor allowed here, as a container or CI runner may allow only some
            $cpu = $allowed[-1]
            $result = Invoke-Program 'taskset' (@('-c', [string]$cpu, 'pwsh') + $script) $project.Dir $environment
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Output | Should -MatchExactly (Text "three copies at once on processor $cpu, 2 times.")
            $kept = Read-Lines $cpus
            $kept.Count | Should -Be 6
            $kept | ForEach-Object { $_ | Should -MatchExactly ('^Cpus_allowed_list:\s+' + $cpu + '$') }
        }
        else {
            $result = Invoke-Program 'pwsh' $script $project.Dir $environment
            $result.Code | Should -Be 0 -Because $result.Output
            if ($allowed.Count) { $result.Output | Should -MatchExactly (Text "three copies at once on processor $($allowed[0]), 2 times.") }
            else { $result.Output | Should -MatchExactly (Text "couldn't be kept to one processor, so they ran on every processor") }
        }
        $result.Output | Should -Not -MatchExactly (Text 'ended with code')
    }

    It 'copies started where only Windows can keep a running process to one processor are said not kept elsewhere' {
        # (Linux keeps only a running process's first thread to the processor given, so without taskset a copy isn't
        # kept to one, and isn't said to be)
        $project = New-RustProject -Files @{ 'app/src/lib.rs' = 'pub fn new() {}' }
        $environment = Join-Env $project.Path, @{ STRESS_LOG = $project.Log; STRESS_BUILT = $project.Built }
        if ($IsLinux) {
            # Only the programs the stand-ins use are found: no taskset
            $tools = Join-Path (New-TempFolder) 'tools'
            New-Item -ItemType Directory -Path $tools | Out-Null
            foreach ($tool in @('cat', 'grep')) {
                New-Item -ItemType SymbolicLink -Path (Join-Path $tools $tool) -Target (Get-Command $tool -CommandType Application | Select-Object -First 1).Source | Out-Null
            }
            $cargo = ($project.Path.PATH -split [regex]::Escape([string][System.IO.Path]::PathSeparator))[0]
            $environment.PATH = "$cargo$([System.IO.Path]::PathSeparator)$tools"
        }
        $result = Invoke-Program 'pwsh' @('-NoProfile', '-NonInteractive', '-File', (Join-Path $project.Dir 'PowerShell' 'StressTests.ps1'), '-All', '-Repeat', '2') $project.Dir $environment
        $result.Code | Should -Be 0 -Because $result.Output
        (Read-Lines $project.Log).Count | Should -Be 7 -Because 'the build, then three copies each of two rounds ran'
        if ($IsWindows) { $result.Output | Should -Not -MatchExactly (Text "couldn't be kept to one processor") }
        else { $result.Output | Should -MatchExactly (Text "6 of 6 copies couldn't be kept to one processor, so they ran on every processor") }
    }

    It 'a Rust test failing under load is named with how often, and the script fails' {
        $result = Invoke-RustStress (New-RustProject) '-All', '-Repeat', '2' -Environment @{ STRESS_RUST_FAIL = '1' }
        $result.Code | Should -Not -Be 0
        $result.Output | Should -MatchExactly (Text 'Some Rust tests failed under load.')
        $result.Output | Should -MatchExactly (Text 'app::tests::flaky failed 6 of 6 runs')
    }
}

Describe "The tests' own helpers" {
    It "joins PowerShell's wrapped error lines, so a message is matched whole whatever the terminal's width" {
        $esc = [char]27
        # (As PowerShell writes it, the color codes before each wrapped line's indent included)
        $wrapped = "$esc[31;1mException: $esc[0m/tmp/x/Minify.ps1:45`n$esc[36;1mLine |$esc[0m`n$esc[36;1m$esc[31;1m$esc[36;1m     | $esc[31;1mESBUILD_BINARY_PATH is set to$esc[0m`n$esc[36;1m$esc[31;1m$esc[36;1m     | $esc[31;1m/tmp/scripts-tests-zw7hrW/no-esbuild, which is not a$esc[0m`n$esc[36;1m$esc[31;1m$esc[36;1m     | $esc[31;1mfile.$esc[0m`nnext line`n"
        $joined = Join-Wrapped $wrapped
        $joined | Should -MatchExactly (Text 'ESBUILD_BINARY_PATH is set to /tmp/scripts-tests-zw7hrW/no-esbuild, which is not a file.')
        $joined | Should -MatchExactly "(?m)^next line$"
        Join-Wrapped "a | b`nc" | Should -BeExactly "a | b`nc"
    }
}
