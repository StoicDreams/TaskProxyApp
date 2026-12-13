# Task Proxy's own screenshots.ps1, and how Publish.ps1 runs it. The shared script tests are in Scripts.Tests.ps1.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    <# A temporary parent folder, holding a project folder with these files, so the website's place beside it can be tested. #>
    function New-Project([hashtable]$Files, [string]$Folder = 'TaskProxyApp') {
        $parent = New-TempFolder 'screenshots-tests-'
        $dir = Join-Path $parent 'Desktop' $Folder
        foreach ($path in $Files.Keys) { Write-File $dir $path $Files[$path] }
        [pscustomobject]@{ Parent = $parent; Dir = $dir }
    }
}

AfterAll { Remove-TestTemps }

Describe 'screenshots.ps1' {
    BeforeAll {
        # A stand-in cargo on PATH, and a stand-in recorder where cargo builds it, each logging what it was asked to do
        # and ending with the code given. (They are shell scripts.)
        function Get-Sh([string]$Name, [int]$Code) { "#!/bin/sh`necho `"$Name `$*`" >> `"`$SPEC_LOG`"`nexit $Code`n" }
        function Invoke-Screenshots($Project, [string[]]$Arguments = @(), [int]$Cargo = 0, [int]$Record = 0) {
            $log = Join-Path $Project.Parent 'spec.log'
            Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue
            $bin = Join-Path $Project.Parent 'bin'
            $recorder = Join-Path $Project.Dir 'target' 'debug' 'taskproxy-native'
            Write-File $bin 'cargo' (Get-Sh 'cargo' $Cargo)
            Write-File (Split-Path $recorder -Parent) 'taskproxy-native' (Get-Sh 'record' $Record)
            foreach ($file in (Join-Path $bin 'cargo'), $recorder) { [System.IO.File]::SetUnixFileMode($file, [System.IO.UnixFileMode]'UserRead, UserWrite, UserExecute') }
            Copy-Item (Join-Path $Scripts 'screenshots.ps1') (Join-Path $Project.Dir 'PowerShell' 'screenshots.ps1')
            # Run from another folder, to show it runs from the project root.
            $result = Invoke-Script $Project.Parent (Join-Path $Project.Dir 'PowerShell' 'screenshots.ps1') $Arguments @{ SPEC_LOG = $log; PATH = "$bin$([System.IO.Path]::PathSeparator)$env:PATH" }
            $result | Add-Member -NotePropertyName Ran -NotePropertyValue (Read-Lines $log) -PassThru
        }
        $native = @{ 'PowerShell/.keep' = ''; 'native/Cargo.toml' = "[package]`nname = `"native`"`n" }
        function Get-Recorded([string]$Out) {
            @('cargo build -p taskproxy-native --features record', "record --record $(Join-Path $Out 'video' 'loops') --videos $(Join-Path $Out 'video')")
        }
    }

    # The stand-ins are shell scripts.
    if (-not $IsWindows) {
        It 'the native app records every loop and video, into the TaskProxy website beside this repo' {
            $project = New-Project (Join-Env $native, @{ '../../Websites/TaskProxy/webapp/root_files/.keep' = '' })
            $result = Invoke-Screenshots $project
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ' | ' | Should -BeExactly ((Get-Recorded (Join-Path $project.Parent 'Websites' 'TaskProxy' 'webapp' 'root_files')) -join ' | ')
            $result.Output | Should -MatchExactly (Text 'Commit them')
        }

        It 'without the website checkout it fails and says where it looked, before recording anything' {
            $result = Invoke-Screenshots (New-Project $native)
            $result.Code | Should -Not -Be 0
            $result.Output | Should -MatchExactly (Text 'TaskProxy website checkout was not found')
            $result.Ran -join ' | ' | Should -Be ''
        }

        It '-OutputPath writes somewhere else, with no website needed' {
            $project = New-Project $native
            $result = Invoke-Screenshots $project '-OutputPath', (Join-Path $project.Parent 'media')
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ' | ' | Should -BeExactly ((Get-Recorded (Join-Path $project.Parent 'media')) -join ' | ')
        }

        It 'records from a project whose folder name has [ ] in it, into a folder named so too' {
            # (The folders were read as wildcards, which no folder matched)
            $project = New-Project $native 'App [old]'
            $media = Join-Path $project.Parent 'media [new]'
            $result = Invoke-Screenshots $project '-OutputPath', $media
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ' | ' | Should -BeExactly ((Get-Recorded $media) -join ' | ')
        }

        It 'finds the website beside a project under a folder whose name has [ ] in it' {
            $parent = Join-Path (New-TempFolder 'screenshots-tests-') 'Git [hub]'
            $dir = Join-Path $parent 'Desktop' 'TaskProxyApp'
            $files = Join-Env $native, @{ '../../Websites/TaskProxy/webapp/root_files/.keep' = '' }
            foreach ($path in $files.Keys) { Write-File $dir $path $files[$path] }
            $result = Invoke-Screenshots ([pscustomobject]@{ Parent = $parent; Dir = $dir })
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ' | ' | Should -BeExactly ((Get-Recorded (Join-Path $parent 'Websites' 'TaskProxy' 'webapp' 'root_files')) -join ' | ')
        }

        It '-Only records just that loop or video' {
            $project = New-Project $native
            $media = Join-Path $project.Parent 'media'
            $result = Invoke-Screenshots $project '-OutputPath', $media, '-Only', 'jira/issue'
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran[1] | Should -BeExactly "$((Get-Recorded $media)[1]) --only jira/issue"
        }

        It '-Only given empty fails before building or recording anything, rather than recording everything' {
            $project = New-Project $native
            $result = Invoke-Screenshots $project '-OutputPath', (Join-Path $project.Parent 'media'), '-Only', ' '
            $result.Code | Should -Not -Be 0
            $result.Output | Should -MatchExactly (Text '-Only needs the name of a loop or video.')
            $result.Ran -join ' | ' | Should -Be ''
        }

        It 'a recorder that fails to build or to record makes the script fail' {
            $project = New-Project $native
            $media = '-OutputPath', (Join-Path $project.Parent 'media')
            $unbuilt = Invoke-Screenshots $project $media -Cargo 1
            $unbuilt.Code | Should -Not -Be 0
            $unbuilt.Output | Should -MatchExactly (Text 'Building the native recorder failed')
            $unbuilt.Ran -join ' | ' | Should -BeExactly (Get-Recorded (Join-Path $project.Parent 'media'))[0]
            $failed = Invoke-Screenshots $project $media -Record 1
            $failed.Code | Should -Not -Be 0
            $failed.Output | Should -MatchExactly (Text 'Recording the loops and videos failed')
        }

        It 'without the native app it fails and says so' {
            $project = New-Project @{ 'PowerShell/.keep' = '' }
            $result = Invoke-Screenshots $project '-OutputPath', (Join-Path $project.Parent 'media')
            $result.Code | Should -Not -Be 0
            $result.Output | Should -MatchExactly (Text 'native app')
            $result.Ran -join ' | ' | Should -Be ''
        }
    }
}

Describe 'Publish.ps1 with screenshots.ps1' {
    BeforeAll {
        # PUBLISH_GATE makes the screenshots wait until that file is there, to show Publish doesn't wait for them. (A
        # minute at most, so one a failed test never opens still ends.)
        function Get-Stub([string]$Name) {
            @'
if ('{name}' -eq 'screenshots' -and $env:PUBLISH_GATE) {
    $deadline = [DateTime]::UtcNow.AddMinutes(1)
    while (-not (Test-Path -LiteralPath $env:PUBLISH_GATE) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 20 }
}
"{name}" | Add-Content -Path $env:PUBLISH_LOG
if ($env:PUBLISH_FAIL -eq '{name}') { exit 3 }
'@.Replace('{name}', $Name)
        }
        # A TaskProxy module, as Task Proxy gives the scripts it runs, that logs the terminal it was asked to open.
        $fakeModule = @'
function Test-TaskProxy { $true }
function Start-TaskProxyTerminal { param($Name, $Command, $WorkingDirectory, [switch]$Replace)
    "terminal $Name replace=$([bool]$Replace) $Command" | Add-Content -Path $env:PUBLISH_LOG }
Export-ModuleMember -Function Test-TaskProxy, Start-TaskProxyTerminal
'@
        function Invoke-Publish([string[]]$Arguments = @(), [hashtable]$Environment = @{}, [bool]$WithScreenshots = $true, [switch]$InTaskProxy, [string]$Folder = 'TaskProxyApp') {
            $files = @{}
            foreach ($step in @('Minify', 'IncrementVersion') + @(if ($WithScreenshots) { 'screenshots' })) { $files["PowerShell/$step.ps1"] = Get-Stub $step }
            $project = New-Project $files $Folder
            Copy-Item (Join-Path $Scripts 'Publish.ps1') (Join-Path $project.Dir 'PowerShell' 'Publish.ps1')
            $log = Join-Path $project.Parent 'publish.log'
            $modules = Join-Path $project.Parent 'modules'
            if ($InTaskProxy) { Write-File $modules 'TaskProxy/TaskProxy.psm1' $fakeModule }
            # These tests can themselves run inside Task Proxy, whose real terminals they must never open.
            # The background recording writes its own log to the temporary folder, so each test has its own.
            $temp = Join-Path $project.Parent 'temp'
            New-Item -ItemType Directory -Path $temp | Out-Null
            $settings = @{ PUBLISH_LOG = $log; TASKPROXY_URL = ''; TASKPROXY_RUN = ''; TMPDIR = $temp; TEMP = $temp; TMP = $temp }
            if ($InTaskProxy) { $settings.PSModulePath = $modules }
            $result = Invoke-Script $project.Dir (Join-Path $project.Dir 'PowerShell' 'Publish.ps1') $Arguments (Join-Env $settings, $Environment)
            [pscustomobject]@{ Code = $result.Code; Output = $result.Output; Log = $log; Ran = (Read-Lines $log); Project = $project; MediaLog = (Join-Path $temp 'taskproxy-website-media.log') }
        }
    }

    It 'records the screenshots last, once everything else has passed, without Publish waiting for them' {
        $gate = Join-Path (New-TempFolder 'screenshots-gate-') 'open'
        $result = Invoke-Publish -Environment @{ PUBLISH_GATE = $gate }
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be 'Minify, IncrementVersion' -Because 'Publish ended before the screenshots did'
        $result.Output | Should -MatchExactly (Text 'Recording in the background.')
        $result.Output | Should -MatchExactly (Text 'Ready to commit.')
        # The background recording finishes only once let go, after Publish, so its line is waited for.
        Write-File (Split-Path $gate -Parent) 'open' ''
        Wait-Until { ((Read-Lines $result.Log) -join ', ') -eq 'Minify, IncrementVersion, screenshots' } 'the screenshots were recorded after Publish'
    }

    It "a project in a folder whose name has spaces still records them in the background" {
        $result = Invoke-Publish -Folder "Task Proxy's App"
        $result.Code | Should -Be 0 -Because $result.Output
        Wait-Until { ((Read-Lines $result.Log) -join ', ') -eq 'Minify, IncrementVersion, screenshots' } "the screenshots were recorded from the folder with spaces: $(Get-Content -Raw -LiteralPath "$($result.MediaLog).errors" -ErrorAction SilentlyContinue)"
    }

    It 'a project in a folder whose name has [ ] in it runs every step, and records them in the background or when waited for' {
        # (The project's folder was read as a wildcard: Publish stopped before its first step)
        $result = Invoke-Publish -Folder 'App [old]'
        $result.Code | Should -Be 0 -Because $result.Output
        Wait-Until { ((Read-Lines $result.Log) -join ', ') -eq 'Minify, IncrementVersion, screenshots' } "the screenshots were recorded from the folder with [ ]: $(Get-Content -Raw -LiteralPath "$($result.MediaLog).errors" -ErrorAction SilentlyContinue)"
        $waited = Invoke-Publish '-WaitForScreenshots' -Folder 'App [old]'
        $waited.Code | Should -Be 0 -Because $waited.Output
        $waited.Ran -join ', ' | Should -Be 'Minify, IncrementVersion, screenshots'
    }

    It 'run by Task Proxy, they record in its Website media terminal, replacing one still running' {
        $result = Invoke-Publish -InTaskProxy
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ' | ' | Should -BeExactly ((
                'Minify', 'IncrementVersion',
                "terminal Website media replace=True & '$(Join-Path $result.Project.Dir 'PowerShell' 'screenshots.ps1')'"
            ) -join ' | ')
        $result.Output | Should -MatchExactly (Text "'Website media' terminal")
    }

    It '-WaitForScreenshots records them before Publish ends' {
        $result = Invoke-Publish '-WaitForScreenshots'
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be 'Minify, IncrementVersion, screenshots'
        $result.Output | Should -MatchExactly (Text 'Ready to commit.')
    }

    It '-SkipScreenshots, or -SkipMedia, leaves them out' {
        foreach ($flag in '-SkipScreenshots', '-SkipMedia') {
            $result = Invoke-Publish $flag
            $result.Code | Should -Be 0 -Because $result.Output
            $result.Ran -join ', ' | Should -Be 'Minify, IncrementVersion' -Because $flag
        }
    }

    It 'a failed step before them means no screenshots are taken' {
        $result = Invoke-Publish -Environment @{ PUBLISH_FAIL = 'Minify' }
        $result.Code | Should -Not -Be 0
        $result.Output | Should -Not -MatchExactly 'Recording'
        # Publish has ended, and it started no recording to run on after it: starting one creates its log.
        Test-Path $result.MediaLog | Should -BeFalse
        # The version is left alone too, so running Publish again bumps it once.
        $result.Ran -join ', ' | Should -Be 'Minify'
    }

    It 'with -WaitForScreenshots, failed screenshots make Publish fail' {
        $result = Invoke-Publish '-WaitForScreenshots' -Environment @{ PUBLISH_FAIL = 'screenshots' }
        $result.Code | Should -Not -Be 0
        $result.Output | Should -MatchExactly (Text 'Update the website images and videos failed')
        $result.Output | Should -Not -MatchExactly (Text 'Ready to commit.')
    }

    It 'a project without screenshots.ps1 publishes as before' {
        $result = Invoke-Publish -WithScreenshots $false
        $result.Code | Should -Be 0 -Because $result.Output
        $result.Ran -join ', ' | Should -Be 'Minify, IncrementVersion'
    }
}
