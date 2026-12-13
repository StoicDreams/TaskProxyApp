# PowerShell/Notices.ps1, which writes the third-party notices every bundle ships. It runs in a temporary project of
# crates on disk, never in this repo, and needs cargo.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    function Get-Crate([string]$Name, [string]$Licence, [string]$Deps = '') {
        "[package]`nname = `"$Name`"`nversion = `"2.3.4`"`nedition = `"2021`"`nlicense = `"$Licence`"`nauthors = [`"$Name author`"]`n`n$Deps"
    }
    function Invoke-Notices([string]$Dir, [string[]]$Arguments = @()) { Invoke-Script $Dir (Join-Path $Dir 'PowerShell' 'Notices.ps1') $Arguments }

    # The app (taskproxy-native, in the project's workspace with the services) uses crate a, which ships its licence, b,
    # which ships none, and the services (taskproxy), which use e; c is only for its tests, and d only builds a. g is a
    # local copy the project's .cargo/config.toml patches in, as it does the Fabric checkouts, which the notices never read.
    function New-Project([string]$Folder) {
        $dir = New-TempFolder 'notices-'
        if ($Folder) { $dir = Join-Path $dir $Folder }
        New-Item -ItemType Directory -Path (Join-Path $dir 'PowerShell') -Force | Out-Null
        Copy-Item (Join-Path $Scripts 'Notices.ps1') (Join-Path $dir 'PowerShell' 'Notices.ps1')
        New-Item -ItemType Directory -Path (Join-Path $dir 'tools') | Out-Null
        Copy-Item (Join-Path $Root 'tools' 'notices') (Join-Path $dir 'tools' 'notices') -Recurse
        Write-File $dir 'Docs/LICENSE-MIT' "MIT License`n`nCopyright (c) Stoic Dreams`n"
        Write-File $dir 'Docs/LICENSE-APACHE' (Read-File $Root 'Docs/LICENSE-APACHE')
        Write-File $dir 'Cargo.toml' "[workspace]`nmembers = [`"services`", `"native`"]`nresolver = `"2`"`n"
        Write-File $dir 'services/Cargo.toml' (Get-Crate 'taskproxy' 'MIT OR Apache-2.0' "[dependencies]`ne = { path = `"../deps/e`" }`n")
        Write-File $dir 'native/Cargo.toml' (Get-Crate 'taskproxy-native' 'MIT OR Apache-2.0' "[dependencies]`ntaskproxy = { path = `"../services`" }`na = { path = `"../deps/a`" }`nb = { path = `"../deps/b`" }`n`n[dev-dependencies]`nc = { path = `"../deps/c`" }`n")
        Write-File $dir 'deps/a/Cargo.toml' (Get-Crate 'a' 'MIT' "[build-dependencies]`nd = { path = `"../d`" }`n")
        Write-File $dir 'deps/a/LICENSE-MIT' "Copyright (c) the a authors`r`nPermission is granted.   `r`n"
        Write-File $dir 'deps/b/Cargo.toml' (Get-Crate 'b' 'Zlib')
        Write-File $dir 'deps/c/Cargo.toml' (Get-Crate 'c' 'MIT')
        Write-File $dir 'deps/c/LICENSE' "c licence text`n"
        Write-File $dir 'deps/d/Cargo.toml' (Get-Crate 'd' 'MIT')
        Write-File $dir 'deps/d/LICENSE' "d licence text`n"
        Write-File $dir '.cargo/config.toml' "[patch.crates-io]`ng = { path = `"deps/g`" }`n"
        Write-File $dir 'deps/g/Cargo.toml' (Get-Crate 'g' 'MIT').Replace('version = "2.3.4"', 'version = "1.0.0"')
        Write-File $dir 'deps/g/LICENSE' "g licence text`n"
        Write-File $dir 'deps/e/Cargo.toml' (Get-Crate 'e' 'MIT')
        Write-File $dir 'deps/e/LICENSE' "e licence text`n"
        foreach ($path in @('services', 'native') + ('a', 'b', 'c', 'd', 'e', 'g' | ForEach-Object { "deps/$_" })) { Write-File $dir "$path/src/lib.rs" '' }
        $lock = Invoke-Program 'cargo' @('generate-lockfile', '--offline') $dir
        $lock.Code | Should -Be 0 -Because $lock.Output
        $dir
    }
}

AfterAll { Remove-TestTemps }

Describe 'Notices.ps1' {
    It 'lists the crates the app runs with and their licence texts, each text once' {
        $dir = New-Project
        $result = Invoke-Notices $dir
        $result.Code | Should -Be 0 -Because $result.Output
        $text = Read-File $dir 'native/THIRD-PARTY-NOTICES.txt'
        # Crate a with its own file, line endings and trailing spaces made plain; b with the standard Zlib text
        $text | Should -MatchExactly '\na\n {2}Licence: MIT\n {2}By: a author\n {2}Texts: \[(\d+)\] LICENSE-MIT\n'
        $text | Should -MatchExactly (Text "Copyright (c) the a authors`nPermission is granted.`n")
        $text | Should -MatchExactly '\nb\n {2}Licence: Zlib\n {2}By: b author\n {2}Texts: \[\d+\] the standard Zlib text\n'
        $text | Should -MatchExactly (Text (Read-File $Root 'tools/notices/licenses/Zlib.txt').Trim())
        # The services' crates
        $text | Should -MatchExactly (Text 'e licence text')
        # Not the app's own crates, nor what only tests it or builds a crate
        $text | Should -Not -MatchExactly '\n(taskproxy|taskproxy-native|c|d)\n {2}Licence'
        $text | Should -Not -MatchExactly (Text 'c licence text')
        $text | Should -Not -MatchExactly (Text 'd licence text')
        # The app's own licence, the Apache text written once
        [regex]::Matches($text, (Text 'TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION')).Count | Should -Be 1
        $text | Should -MatchExactly (Text 'Copyright (c) Stoic Dreams')
        # No version, so the file never holds the app's
        $text | Should -Not -MatchExactly (Text '2.3.4')
    }

    It 'writes the notices of a project whose folder name has [ ] in it, and checks them' {
        # (The folder was read as a wildcard: no app was found to list, and cargo was never asked)
        $dir = New-Project 'App [old]'
        $result = Invoke-Notices $dir
        $result.Code | Should -Be 0 -Because $result.Output
        Read-File $dir 'native/THIRD-PARTY-NOTICES.txt' | Should -MatchExactly (Text 'e licence text')
        $check = Invoke-Notices $dir '-Check'
        $check.Code | Should -Be 0 -Because $check.Output
    }

    It 'lists two versions of one crate, and their texts, in version order whatever order they are depended on' {
        $dir = New-Project
        foreach ($v in '1', '2') {
            Write-File $dir "deps/h$v/Cargo.toml" (Get-Crate 'h' 'MIT').Replace('version = "2.3.4"', "version = `"$v.0.0`"")
            Write-File $dir "deps/h$v/LICENSE" "h $v licence text`n"
            Write-File $dir "deps/h$v/src/lib.rs" ''
        }
        # (The newer named first)
        $native = (Read-File $dir 'native/Cargo.toml').Replace("[dependencies]`n", "[dependencies]`nh2 = { package = `"h`", path = `"../deps/h2`" }`nh1 = { package = `"h`", path = `"../deps/h1`" }`n")
        Write-File $dir 'native/Cargo.toml' $native
        # (Kept out of the workspace, which can't hold two crates of one name)
        Write-File $dir 'Cargo.toml' ((Read-File $dir 'Cargo.toml') + "exclude = [`"deps/h1`", `"deps/h2`"]`n")
        $lock = Invoke-Program 'cargo' @('generate-lockfile', '--offline') $dir
        $lock.Code | Should -Be 0 -Because $lock.Output
        $result = Invoke-Notices $dir
        $result.Code | Should -Be 0 -Because $result.Output
        $text = Read-File $dir 'native/THIRD-PARTY-NOTICES.txt'
        $found = [regex]::Match($text, '\nh\n {2}Licence: MIT\n {2}By: h author\n {2}Texts: \[(\d+)\] LICENSE, \[(\d+)\] LICENSE\n')
        $found.Success | Should -BeTrue -Because $text
        $one = [regex]::Match($text, "---- \[(\d+)\] ----\n\nh 1 licence text").Groups[1].Value
        $two = [regex]::Match($text, "---- \[(\d+)\] ----\n\nh 2 licence text").Groups[1].Value
        @($found.Groups[1].Value, $found.Groups[2].Value) | Should -Be @($one, $two)
    }

    It "lists the licences of others' work a crate bundles, which its NOTICES.md names" {
        $dir = New-Project
        Write-File $dir 'deps/e/syntaxes/NOTICES.md' "# Notices`n`n| Package | Licence |`n| --- | --- |`n| One | One/LICENSE.txt |`n| Two | Two/COPYING |`n| Gone | Gone/LICENSE |`n"
        Write-File $dir 'deps/e/syntaxes/One/LICENSE.txt' "one bundled licence`n"
        Write-File $dir 'deps/e/syntaxes/Two/COPYING' "two bundled licence`n"
        $result = Invoke-Notices $dir
        $result.Code | Should -Be 0 -Because $result.Output
        $text = Read-File $dir 'native/THIRD-PARTY-NOTICES.txt'
        $text | Should -MatchExactly '
e
 {2}Licence: MIT
 {2}By: e author
 {2}Texts: \[\d+\] LICENSE, \[\d+\] syntaxes/One/LICENSE\.txt, \[\d+\] syntaxes/Two/COPYING\n'
        $text | Should -MatchExactly (Text 'one bundled licence')
        $text | Should -MatchExactly (Text 'two bundled licence')
    }

    # (2026-12-13: notices written from the checkouts differed from those of the crates on crates.io, which CI reads)
    It 'reads the crates without the local patches of .cargo/config.toml, which never reach Cargo.lock' {
        $dir = New-Project
        # (As a local build leaves it)
        Read-File $dir 'Cargo.lock' | Should -MatchExactly (Text 'patch.unused')
        $result = Invoke-Notices $dir
        $result.Code | Should -Be 0 -Because $result.Output
        Read-File $dir 'native/THIRD-PARTY-NOTICES.txt' | Should -Not -MatchExactly (Text 'g licence text')
        Read-File $dir 'Cargo.lock' | Should -Not -MatchExactly (Text 'patch.unused')
    }

    It '-Check passes on the file it writes, and fails on one that differs, writing nothing' {
        $dir = New-Project
        (Invoke-Notices $dir).Code | Should -Be 0
        $check = Invoke-Notices $dir '-Check'
        $check.Code | Should -Be 0 -Because $check.Output
        Write-File $dir 'native/THIRD-PARTY-NOTICES.txt' (Read-File $dir 'native/THIRD-PARTY-NOTICES.txt').Replace('Licence: Zlib', 'Licence: MIT')
        $stale = Invoke-Notices $dir '-Check'
        $stale.Code | Should -Not -Be 0
        $stale.Output | Should -MatchExactly (Text "isn't what PowerShell/Notices.ps1 writes")
        Read-File $dir 'native/THIRD-PARTY-NOTICES.txt' | Should -MatchExactly (Text "`nb`n  Licence: MIT`n")
    }

    It 'a crate that ships no licence file, under a licence with no standard text here, stops it' {
        $dir = New-Project
        Write-File $dir 'deps/b/Cargo.toml' (Get-Crate 'b' 'Made-Up-1.0')
        $result = Invoke-Notices $dir
        $result.Code | Should -Not -Be 0
        $result.Output | Should -MatchExactly (Text 'b 2.3.4 ships no licence file')
    }
}
