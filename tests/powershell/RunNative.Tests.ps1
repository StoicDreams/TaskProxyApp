# RunNative.ps1's own parts, taken from the script (run whole, it builds and watches until stopped).

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    # Its functions tested here, defined here from the script's text
    $ast = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $Scripts 'RunNative.ps1'), [ref]$null, [ref]$null)
    foreach ($name in 'Write-Step', 'Invoke-Program', 'Get-Latest', 'Build-Latest', 'Get-Runnable', 'Start-App') {
        $function = $ast.Find({ param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true)
        . ([scriptblock]::Create($function.Extent.Text))
    }
    <# Whether the process with this id still runs (one ended but not yet reaped by its new parent counts as ended). #>
    function Test-Running([int]$Id) {
        if (-not (Get-Process -Id $Id -ErrorAction SilentlyContinue)) { return $false }
        if ($IsLinux) {
            $stat = Get-Content -LiteralPath "/proc/$Id/stat" -Raw -ErrorAction SilentlyContinue
            if (-not $stat -or $stat -match '\) Z ') { return $false }
        }
        $true
    }
}

AfterAll { Remove-TestTemps }

Describe 'RunNative.ps1' {
    It 'runs a program in a folder whose name has [ ] in it' {
        # (The folder was read as a wildcard, which no folder matched, so nothing started)
        $dir = Join-Path (New-TempFolder 'run-native-') 'App [old]'
        [void][System.IO.Directory]::CreateDirectory($dir)
        $pwsh = (Get-Process -Id $PID).Path
        $said = Join-Path $dir 'ran.txt'
        $result = Invoke-Program $pwsh @('-NoProfile', '-Command', "[System.IO.File]::WriteAllText('ran.txt', (Get-Location).ProviderPath)") $dir
        $result | Should -Be 'ok'
        [System.IO.File]::ReadAllText($said) | Should -BeExactly $dir
    }

    # (2026-12-23: the app started was a build of a change half made: files changed during the first build were missed)
    It 'builds again when a file changes during the build, and not when none does' {
        $file = Join-Path (New-TempFolder 'run-native-') 'main.rs'
        Set-Content -LiteralPath $file -Value 'half'
        $script:rustSources = @($file)
        $script:built = @()
        function Build-Native {
            $script:built += (Get-Content -LiteralPath $file -Raw).Trim()
            if ($script:built.Count -eq 1) {
                Set-Content -LiteralPath $file -Value 'whole'
                [System.IO.File]::SetLastWriteTimeUtc($file, [datetime]::UtcNow.AddSeconds(5))
            }
            $true
        }
        Build-Latest | Should -BeTrue
        $script:built | Should -Be @('half', 'whole')
        Build-Latest | Should -BeTrue
        $script:built | Should -Be @('half', 'whole', 'whole') -Because 'nothing changed during that one'
        # A build that fails isn't made again: watching waits for the next change
        function Build-Native { $script:built += 'failed'; $false }
        Build-Latest | Should -BeFalse
        $script:built[-2..-1] | Should -Be @('whole', 'failed')
    }

    # (2026-12-28: the app running had to be closed by hand first, or the new one only showed its window)
    It 'opens the app built in place of the one running' {
        $dir = New-TempFolder 'run-native-'
        $script:root = $dir
        $script:native = $dir
        $script:Backend = 'winit'
        Mock Get-Runnable { $binary }
        Mock Start-Process {
            $script:asked = $ArgumentList
            $done = [pscustomobject]@{ Handle = 0; ExitCode = 0 }
            $done | Add-Member -MemberType ScriptMethod -Name WaitForExit -Value { param($wait) $true } -PassThru
        }
        Start-App
        $script:asked | Should -Be @('--replace', '--backend', 'winit')
    }

    It 'runs a copy where a running program cannot be written over, another when that one is running' {
        $dir = New-TempFolder 'run-native-'
        $binary = Join-Path $dir 'app.exe'
        Set-Content -LiteralPath $binary -Value 'new' -NoNewline
        Get-Runnable $binary $false | Should -BeExactly $binary
        $first = Get-Runnable $binary $true
        $first | Should -BeExactly (Join-Path $dir 'app-run1.exe')
        # (Held open, as a running program's file is)
        $held = [System.IO.File]::Open($first, 'Open', 'ReadWrite', 'None')
        try { $second = Get-Runnable $binary $true } finally { $held.Dispose() }
        $second | Should -BeExactly (Join-Path $dir 'app-run2.exe')
        [System.IO.File]::ReadAllText($second) | Should -BeExactly 'new'
    }

    # (2026-12-09: a stuck build stopped every rust-lld and ld.lld on the computer, other projects' builds included)
    It "a stuck build is stopped with what it started, leaving another build's linker running" {
        $dir = New-TempFolder 'run-native-'
        # A program that waits until stopped, named as a linker
        $pwsh = (Get-Process -Id $PID).Path
        $wait = Join-Path $dir 'wait.ps1'
        Set-Content -LiteralPath $wait -Value 'while ($true) { Start-Sleep -Seconds 1 }'
        $linker = Join-Path $dir 'rust-lld'
        # (A link to PowerShell, which finds its own files from where it really is)
        New-Item -ItemType SymbolicLink -Path $linker -Target $pwsh | Out-Null
        # The build: it starts its own linker, says which it is, and never ends
        $build = Join-Path $dir 'build.ps1'
        $pidFile = Join-Path $dir 'linker.pid'
        Set-Content -LiteralPath $build -Value @"
`$linker = Start-Process -FilePath '$linker' -ArgumentList @('-NoProfile', '-File', '$wait') -PassThru
Set-Content -LiteralPath '$pidFile.part' -Value `$linker.Id
Move-Item -LiteralPath '$pidFile.part' -Destination '$pidFile'
while (`$true) { Start-Sleep -Seconds 1 }
"@
        # Another build's linker, which this build didn't start
        $other = Start-Process -FilePath $linker -ArgumentList @('-NoProfile', '-File', $wait) -PassThru
        # The build's time starts only once its linker runs, however long PowerShell takes to start on a busy computer.
        # (The cmdlet itself, taken before the mock: under Pester 5 a module-qualified call inside the mock reaches the
        # mock again, until the call depth overflows)
        $realStart = Get-Command -Name 'Start-Process' -CommandType Cmdlet
        Mock Start-Process {
            $started = & $realStart -FilePath $FilePath -ArgumentList $ArgumentList -WorkingDirectory $WorkingDirectory -NoNewWindow -PassThru
            $said = Join-Path $WorkingDirectory 'linker.pid'
            $deadline = [DateTime]::UtcNow.AddSeconds(60)
            while (-not (Test-Path -LiteralPath $said) -and -not $started.HasExited) {
                if ([DateTime]::UtcNow -gt $deadline) { throw 'The stand-in linker never said it was running.' }
                Start-Sleep -Milliseconds 20
            }
            $started
        }
        $own = $null
        try {
            $result = Invoke-Program $pwsh @('-NoProfile', '-File', $build) $dir ([TimeSpan]::FromSeconds(1))
            $result | Should -Be 'stuck'
            Test-Path -LiteralPath $pidFile | Should -BeTrue -Because 'the build started its linker before it was stopped'
            $own = [int](Get-Content -LiteralPath $pidFile -Raw).Trim()
            Wait-Until { -not (Test-Running $own) } "the build's own linker was stopped with it"
            $other.HasExited | Should -BeFalse -Because "another build's linker isn't this build's to stop"
        }
        finally {
            if (-not $other.HasExited) { $other.Kill() }
            if ($own -and (Test-Running $own)) { Stop-Process -Id $own -Force -ErrorAction SilentlyContinue }
        }
    }
}
