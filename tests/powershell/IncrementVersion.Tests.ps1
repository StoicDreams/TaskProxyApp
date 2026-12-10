# Task Proxy's own IncrementVersion.ps1, which the shared Scripts.Tests.ps1 checks only for the files that hold the version.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    function Get-Manifest([string]$Name, [string]$Version) { "[package]`nname = `"$Name`"`nversion = `"$Version`"`n`n[dependencies]`nserde = { version = `"1.0`" }`n" }
    <# A project with the version scripts and SharedMethods.ps1 they load, and these files. #>
    function New-VersionProject([hashtable]$Files) {
        $dir = New-TempFolder 'increment-version-'
        New-Item -ItemType Directory -Path (Join-Path $dir 'PowerShell') | Out-Null
        foreach ($name in 'IncrementVersion.ps1', 'BuildSetup.ps1', 'SharedMethods.ps1') { Copy-Item (Join-Path $Scripts $name) (Join-Path $dir 'PowerShell' $name) }
        foreach ($path in $Files.Keys) { Write-File $dir $path $Files[$path] }
        $dir
    }
    # The deploy workflow's version and build jobs' switches, some on and some off
    function Get-Deploy([string]$Version, [string[]]$Ifs) {
        "env:`n  VERSION: $Version`njobs:`n" + (($Ifs | ForEach-Object -Begin { $i = 0 } -Process { $i++; "  job$($i):`n    if: $_`n" }) -join '')
    }
}

AfterAll { Remove-TestTemps }

Describe 'IncrementVersion.ps1' {
    It "only the app's own manifests change, from the native app's version, and never another crate's dependencies" {
        $dir = New-TempFolder 'increment-version-'
        New-Item -ItemType Directory -Path (Join-Path $dir 'PowerShell') | Out-Null
        foreach ($name in 'IncrementVersion.ps1', 'SharedMethods.ps1') { Copy-Item (Join-Path $Scripts $name) (Join-Path $dir 'PowerShell' $name) }
        # The root is a workspace with no version of its own
        $workspace = "[workspace]`nmembers = [`"services`"]`n"
        Write-File $dir 'Cargo.toml' $workspace
        Write-File $dir 'services/Cargo.toml' (Get-Manifest 'taskproxy' '2.3.4')
        Write-File $dir 'native/Cargo.toml' (Get-Manifest 'taskproxy-native' '2.3.4')
        # A spike with no version of its own, depending on a crate at the app's version, and one whose own version is
        # higher, as Cargo.toml files beside the app's can be. Before, the first was bumped with every release and the
        # second could be taken for the app's version.
        $spike = "[package]`nname = `"spike`"`n`n[dependencies]`nfabric_ui = { version = `"2.3.4`", features = [`"intl`"] }`n"
        Write-File $dir 'spikes/a/Cargo.toml' $spike
        Write-File $dir 'spikes/z/Cargo.toml' (Get-Manifest 'later' '9.0.0')
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'IncrementVersion.ps1')
        $result.Code | Should -Be 0 -Because $result.Output
        (Read-File $dir 'services/Cargo.toml').Trim() | Should -BeExactly (Get-Manifest 'taskproxy' '2.3.5').Trim()
        (Read-File $dir 'native/Cargo.toml').Trim() | Should -BeExactly (Get-Manifest 'taskproxy-native' '2.3.5').Trim()
        Read-File $dir 'Cargo.toml' | Should -BeExactly $workspace
        Read-File $dir 'spikes/a/Cargo.toml' | Should -BeExactly $spike
        Read-File $dir 'spikes/z/Cargo.toml' | Should -BeExactly (Get-Manifest 'later' '9.0.0')
    }

    It "a dependency of the app's manifest at the app's own version is left as it is" {
        $native = (Get-Manifest 'taskproxy-native' '2.3.4') + "taskproxy = { path = `"../services`", version = `"2.3.4`" }`n"
        $dir = New-VersionProject @{ 'native/Cargo.toml' = $native; 'services/Cargo.toml' = (Get-Manifest 'taskproxy' '2.3.4') }
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'IncrementVersion.ps1')
        $result.Code | Should -Be 0 -Because $result.Output
        (Read-File $dir 'native/Cargo.toml').Trim() | Should -BeExactly ((Get-Manifest 'taskproxy-native' '2.3.5') + "taskproxy = { path = `"../services`", version = `"2.3.4`" }").Trim()
    }

    It "turns every one of the deploy workflow's build jobs on, and BuildSetup.ps1 every one off, whichever each was" {
        $dir = New-VersionProject @{
            'native/Cargo.toml'            = (Get-Manifest 'taskproxy-native' '2.3.4')
            '.github/workflows/deploy.yml' = (Get-Deploy '2.3.4' 'true', 'false', 'true')
        }
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'IncrementVersion.ps1')
        $result.Code | Should -Be 0 -Because $result.Output
        (Read-File $dir '.github/workflows/deploy.yml').Trim() | Should -BeExactly (Get-Deploy '2.3.5' 'true', 'true', 'true').Trim()
        Write-File $dir '.github/workflows/deploy.yml' (Get-Deploy '2.3.5' 'false', 'true', 'false')
        $setup = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'BuildSetup.ps1')
        $setup.Code | Should -Be 0 -Because $setup.Output
        (Read-File $dir '.github/workflows/deploy.yml').Trim() | Should -BeExactly (Get-Deploy '2.3.5' 'false', 'false', 'false').Trim()
    }

    It "updates a project whose folder's name has [ ] in it, and leaves a deploy.yml outside the workflows' folder" {
        # (2026-12-09: the paths were read as wildcards, and every folder of the project, build output too, was searched)
        $dir = Join-Path (New-TempFolder 'increment-version-') 'app [old]'
        foreach ($folder in 'PowerShell', 'native', 'Docs', '.github/workflows', 'target/debug') { [void][System.IO.Directory]::CreateDirectory((Join-Path $dir $folder)) }
        foreach ($name in 'IncrementVersion.ps1', 'BuildSetup.ps1', 'SharedMethods.ps1') { [System.IO.File]::Copy((Join-Path $Scripts $name), (Join-Path $dir 'PowerShell' $name)) }
        $write = { param([string]$Path, [string]$Text) [System.IO.File]::WriteAllText((Join-Path $dir $Path), $Text) }
        & $write 'native/Cargo.toml' (Get-Manifest 'taskproxy-native' '2.3.4')
        & $write 'Docs/README.md' '[Version: 2.3.4]'
        & $write '.github/workflows/deploy.yml' (Get-Deploy '2.3.4' 'false')
        & $write 'target/debug/deploy.yml' (Get-Deploy '2.3.4' 'false')
        $result = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'IncrementVersion.ps1')
        $result.Code | Should -Be 0 -Because $result.Output
        (Read-File $dir 'native/Cargo.toml').Trim() | Should -BeExactly (Get-Manifest 'taskproxy-native' '2.3.5').Trim()
        (Read-File $dir 'Docs/README.md').Trim() | Should -BeExactly '[Version: 2.3.5]'
        (Read-File $dir '.github/workflows/deploy.yml').Trim() | Should -BeExactly (Get-Deploy '2.3.5' 'true').Trim()
        Read-File $dir 'target/debug/deploy.yml' | Should -BeExactly (Get-Deploy '2.3.4' 'false')
        $setup = Invoke-Script $dir (Join-Path $dir 'PowerShell' 'BuildSetup.ps1')
        $setup.Code | Should -Be 0 -Because $setup.Output
        (Read-File $dir '.github/workflows/deploy.yml').Trim() | Should -BeExactly (Get-Deploy '2.3.5' 'false').Trim()
        Read-File $dir 'target/debug/deploy.yml' | Should -BeExactly (Get-Deploy '2.3.4' 'false')
    }
}
