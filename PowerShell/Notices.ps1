<#
.SYNOPSIS
Writes native/THIRD-PARTY-NOTICES.txt: the licences and notices of everything Task Proxy's bundles hold that others
wrote, which every bundle ships beside the app.

.DESCRIPTION
The Rust crates are read from `cargo metadata`: every crate the app (native/) depends on to run (not those only for building or testing), on every platform, with the licence
files each crate ships, and the licence files of others' work a crate bundles, which a NOTICES.md at its top or one
folder down names in a table of `| what | its licence file |` (fabric_syntax's syntaxes/NOTICES.md: bat's syntaxes). A crate that ships none gets the standard text of each licence it names, from
tools/notices/licenses. Each text is written once, at the end, and referred to by number, since many crates share one.

Publish.ps1 runs this, and CI's tests run it with -Check, which fails when the file isn't what this would write (after
a dependency changed, for one).

.PARAMETER Check
Write nothing: fail if the file isn't what this would write.
#>
[CmdletBinding()]
param(
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'native/THIRD-PARTY-NOTICES.txt'
$standard = Join-Path $root 'tools/notices/licenses'

# What ships: its manifest, and the package it starts from
$shipping = @(
    @{ Manifest = 'native/Cargo.toml'; Package = 'taskproxy-native' }
) | Where-Object { Test-Path -LiteralPath (Join-Path $root $_.Manifest) }
# Task Proxy's own crates, which aren't others' work
$own = @('taskproxy', 'taskproxy-native', 'taskproxy-items')

# Licence and notice files a crate ships at its top
$licenceFile = '^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)'

function Get-Text([string]$Path) {
    $lines = (Get-Content -LiteralPath $Path -Raw) -replace "`r`n?", "`n" -split "`n" | ForEach-Object { $_.TrimEnd() }
    ($lines -join "`n").Trim("`n")
}

# Each distinct text once, numbered as first met
$texts = [System.Collections.Generic.List[string]]::new()
$numbers = @{}
function Get-Number([string]$Text) {
    if (-not $numbers.ContainsKey($Text)) {
        $texts.Add($Text)
        $numbers[$Text] = $texts.Count
    }
    $numbers[$Text]
}

# A standard licence's text, by its SPDX id (null when there's none here)
function Get-Standard([string]$Id) {
    $path = Join-Path $standard "$Id.txt"
    if (Test-Path -LiteralPath $path) { Get-Text $path }
}

# The SPDX ids in a licence expression (old crates write "MIT/Apache-2.0")
function Get-Ids([string]$Expression) {
    @([regex]::Matches($Expression, '[A-Za-z0-9.+-]+') | ForEach-Object Value | Where-Object { $_ -notin @('OR', 'AND', 'WITH') })
}

# Every crate each one runs with: its dependencies that aren't only for building or tests, on any platform
$packages = @{}
$shipped = [System.Collections.Generic.HashSet[string]]::new()
foreach ($s in $shipping) {
    $manifest = Join-Path $root $s.Manifest
    # A check is locked, so it reads what the project's Cargo.lock holds (one for the workspace, the native app's included)
    $cargoArgs = @('metadata', '--format-version', '1', '--manifest-path', $manifest)
    if ($Check -and (Test-Path -LiteralPath (Join-Path $root 'Cargo.lock'))) { $cargoArgs += '--locked' }
    # From outside the project, where cargo doesn't find its .cargo/config.toml (local patches, such as the Fabric
    # checkouts): the bundles ship the crates on crates.io, which can hold other files than the checkouts (2026-12-13)
    # (Back to the folder as it is: one named with [ ] is never read as a wildcard)
    $startedIn = (Get-Location).ProviderPath; Set-Location -LiteralPath ([System.IO.Path]::GetTempPath())
    try { $metadata = cargo @cargoArgs }
    finally { Set-Location -LiteralPath $startedIn }
    if ($LASTEXITCODE) { throw "cargo metadata for $($s.Manifest) failed with exit code $LASTEXITCODE." }
    $metadata = $metadata | ConvertFrom-Json -Depth 100 -AsHashtable
    foreach ($p in $metadata.packages) { $packages[$p.id] = $p }
    $nodes = @{}
    foreach ($n in $metadata.resolve.nodes) { $nodes[$n.id] = $n }
    $start = ($metadata.packages | Where-Object { $_.name -eq $s.Package -and $_.id -in @($metadata.workspace_members) }).id
    $todo = [System.Collections.Generic.Stack[string]]::new()
    $todo.Push($start)
    $seen = [System.Collections.Generic.HashSet[string]]::new()
    while ($todo.Count) {
        $id = $todo.Pop()
        if (-not $seen.Add($id)) { continue }
        [void]$shipped.Add($id)
        foreach ($dep in $nodes[$id].deps) {
            if (@($dep.dep_kinds | Where-Object { $null -eq $_.kind }).Count) { $todo.Push($dep.pkg) }
        }
    }
}

# By name, every version of a crate together (no versions are written: the file then never holds Task Proxy's own,
# which IncrementVersion.ps1 would take it for)
$crates = [ordered]@{}
# (By name, then version, so a crate's versions, and the texts they bring, are always in the same order, whatever
# order the dependency graph was walked in)
foreach ($id in ($shipped | Where-Object { $packages[$_].name -notin $own } | Sort-Object { $packages[$_].name }, { $packages[$_].version }, { $_ } -Culture '')) {
    $p = $packages[$id]
    if (-not $crates.Contains($p.name)) {
        $crates[$p.name] = @{ Licences = [System.Collections.Generic.List[string]]::new(); Authors = [System.Collections.Generic.List[string]]::new(); Sources = [System.Collections.Generic.List[string]]::new(); Texts = [ordered]@{} }
    }
    $c = $crates[$p.name]
    $licence = if ($p.license) { $p.license } else { 'see its licence file' }
    if ($licence -notin $c.Licences) { $c.Licences.Add($licence) }
    foreach ($a in @($p.authors)) { if ($a -and $a -notin $c.Authors) { $c.Authors.Add($a) } }
    if ($p.repository -and $p.repository -notin $c.Sources) { $c.Sources.Add($p.repository) }
    $dir = Split-Path $p.manifest_path -Parent
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -match $licenceFile } | Sort-Object Name -Culture '')
    if ($p.license_file) { $files += Get-Item -LiteralPath (Join-Path $dir $p.license_file) }
    foreach ($f in $files) {
        $text = Get-Text $f.FullName
        if ($text) { $c.Texts["[$(Get-Number $text)] $($f.Name)"] = $true }
    }
    # Others' work the crate bundles, each under its own licence, named in a NOTICES.md table
    foreach ($notices in @(Get-ChildItem -LiteralPath $dir -File -Filter 'NOTICES.md' -Depth 1 -Recurse | Sort-Object FullName -Culture '')) {
        $folder = Split-Path $notices.FullName -Parent
        foreach ($line in Get-Content -LiteralPath $notices.FullName) {
            if ($line -notmatch '^\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|\s*$') { continue }
            $file = Join-Path $folder $Matches[2]
            if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
            $text = Get-Text $file
            $relative = [System.IO.Path]::GetRelativePath($dir, $file).Replace('\', '/')
            if ($text) { $c.Texts["[$(Get-Number $text)] $relative"] = $true }
        }
    }
    if (-not $files.Count) {
        $found = $false
        foreach ($idName in Get-Ids $licence) {
            $text = Get-Standard $idName
            if ($text) {
                $c.Texts["[$(Get-Number $text)] the standard $idName text"] = $true
                $found = $true
            }
        }
        if (-not $found) { throw "$($p.name) $($p.version) ships no licence file, and tools/notices/licenses has none of its licences ($licence): add one there." }
    }
}

$body = [System.Text.StringBuilder]::new()
function Add-Line([string]$Line = '') { [void]$body.Append($Line).Append("`n") }

Add-Line 'THIRD-PARTY NOTICES FOR TASK PROXY'
Add-Line
Add-Line 'Task Proxy is Copyright Stoic Dreams, licensed under the MIT License or the Apache License 2.0, at your'
Add-Line "option (texts [$(Get-Number (Get-Text (Join-Path $root 'Docs/LICENSE-MIT')))] and [$(Get-Number (Get-Text (Join-Path $root 'Docs/LICENSE-APACHE')))] at the end)."
Add-Line
Add-Line 'It includes the software below, written by others, each under its own licence. Each entry names its licence and'
Add-Line 'the licence and notice texts that come with it, which are written at the end, each once, by number. Where a crate'
Add-Line 'offers a choice of licences, Task Proxy takes it under any one of them.'
Add-Line
Add-Line 'Generated by PowerShell/Notices.ps1. Do not edit by hand.'
Add-Line
Add-Line '== Rust crates =='
foreach ($name in $crates.Keys) {
    $c = $crates[$name]
    Add-Line
    Add-Line $name
    Add-Line "  Licence: $($c.Licences -join '; ')"
    if ($c.Authors.Count) { Add-Line "  By: $($c.Authors -join ', ')" }
    if ($c.Sources.Count) { Add-Line "  Source: $($c.Sources -join ', ')" }
    Add-Line "  Texts: $($c.Texts.Keys -join ', ')"
}
Add-Line
Add-Line '== Licence and notice texts =='
for ($i = 0; $i -lt $texts.Count; $i++) {
    Add-Line
    Add-Line "---- [$($i + 1)] ----"
    Add-Line
    Add-Line $texts[$i]
}
$content = $body.ToString()

if ($Check) {
    $current = if (Test-Path -LiteralPath $out) { (Get-Content -LiteralPath $out -Raw) -replace "`r`n", "`n" } else { '' }
    if ($current -ne $content) {
        [Console]::Error.WriteLine("native/THIRD-PARTY-NOTICES.txt isn't what PowerShell/Notices.ps1 writes: run it, and commit the file.")
        exit 1
    }
    Write-Host "native/THIRD-PARTY-NOTICES.txt is current: $($crates.Count) crates, $($texts.Count) texts."
    exit 0
}
[System.IO.File]::WriteAllText($out, $content, [System.Text.UTF8Encoding]::new($false))
Write-Host "Wrote native/THIRD-PARTY-NOTICES.txt: $($crates.Count) crates, $($texts.Count) texts."
