<#
.SYNOPSIS
Writes the notices of the system libraries a Linux AppImage of Task Proxy bundles (WebKitGTK, GTK and the rest), from
the packages of the machine that built it.

.DESCRIPTION
The AppImage carries the build machine's libraries, many under the LGPL, and their notices come from that machine, not
from Cargo, so THIRD-PARTY-NOTICES.txt can't list them. This reads every library and program the AppImage holds, finds
the package each came from (dpkg on Debian and Ubuntu, as CI builds; pacman on Arch), and writes each package's
copyright and licence files, and where its source is, to native/LINUX-LIBRARY-NOTICES.txt. Each text is written
once, at the end, and referred to by number.

The release is to build the bundles, run this on the AppImage, then bundle the AppImage again with the file (the .deb
uses the system's libraries, so it doesn't hold it); the deploy workflow doesn't run it yet. It fails when a library's
package can't be found, so no AppImage ships a library without its notice.

.PARAMETER AppImage
The AppImage to read. It's unpacked into a temporary folder.

.PARAMETER AppDir
An unpacked AppImage (its squashfs-root) to read instead.

.PARAMETER Out
Where to write the notices. By default native/LINUX-LIBRARY-NOTICES.txt.
#>
[CmdletBinding()]
param(
    [string]$AppImage,
    [string]$AppDir,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (-not $Out) { $Out = Join-Path $root 'native/LINUX-LIBRARY-NOTICES.txt' }
if (-not $AppImage -and -not $AppDir) { throw 'Name the AppImage (-AppImage) or an unpacked one (-AppDir).' }

$temp = $null
try {
    if ($AppImage) {
        $temp = Join-Path ([System.IO.Path]::GetTempPath()) "appimage-notices-$([guid]::NewGuid())"
        New-Item -ItemType Directory -Path $temp | Out-Null
        $copy = Join-Path $temp 'app.AppImage'
        Copy-Item -LiteralPath $AppImage -Destination $copy
        chmod +x $copy
        $startedIn = (Get-Location).ProviderPath; Set-Location -LiteralPath $temp
        try { & $copy --appimage-extract | Out-Null } finally { Set-Location -LiteralPath $startedIn }
        if ($LASTEXITCODE) { throw "Unpacking $AppImage failed with exit code $LASTEXITCODE." }
        $AppDir = Join-Path $temp 'squashfs-root'
    }
    $AppDir = (Resolve-Path -LiteralPath $AppDir).Path

    $dpkg = [bool](Get-Command dpkg-query -ErrorAction SilentlyContinue)
    $pacman = -not $dpkg -and [bool](Get-Command pacman -ErrorAction SilentlyContinue)
    if (-not $dpkg -and -not $pacman) { throw 'Neither dpkg nor pacman is here to say which package each library came from.' }
    $machine = (uname -m).Trim()
    $multiarch = if (Get-Command dpkg-architecture -ErrorAction SilentlyContinue) { (dpkg-architecture -qDEB_HOST_MULTIARCH).Trim() } else { "$machine-linux-gnu" }
    $libDirs = @("/usr/lib/$multiarch", "/lib/$multiarch", '/usr/lib64', '/usr/lib', '/lib64', '/lib')

    # Every library and program the AppImage holds under usr/ (but the app itself, its resources and its desktop files)
    $files = @(Get-ChildItem -LiteralPath (Join-Path $AppDir 'usr') -Recurse -File -ErrorAction SilentlyContinue | Where-Object {
            $rel = [System.IO.Path]::GetRelativePath($AppDir, $_.FullName) -replace '\\', '/'
            $isLibrary = $_.Name -match '\.so(\.[0-9.]+)?$'
            $isProgram = $rel -match '^usr/(lib|libexec)/' -and ($_.UnixFileMode -band [System.IO.UnixFileMode]::UserExecute) -and $_.Name -notmatch '\.(txt|json|cache|xml)$'
            ($isLibrary -or $isProgram) -and $rel -notmatch '^usr/bin/' -and $rel -notmatch '^usr/lib/Task Proxy/'
        } | Sort-Object FullName -Culture '')

    # The system file a bundled one was copied from: the same path under a library folder, or the same name in one
    function Find-System([string]$Rel, [string]$Name) {
        $under = $Rel -replace '^usr/lib(64)?/', '' -replace "^$([regex]::Escape($multiarch))/", ''
        foreach ($dir in $libDirs) {
            foreach ($candidate in @((Join-Path $dir $under), (Join-Path $dir $Name))) {
                if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
            }
        }
        foreach ($dir in $libDirs) {
            if (-not (Test-Path -LiteralPath $dir)) { continue }
            $found = Get-ChildItem -LiteralPath $dir -Recurse -Filter $Name -File -Depth 3 -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($found) { return $found.FullName }
        }
    }

    # The package that installed a file (tried at its own path and at the path its links lead to, and with /usr/lib and
    # /lib swapped, for systems that merged them)
    function Find-Package([string]$Path) {
        $real = (Get-Item -LiteralPath $Path).ResolvedTarget
        if (-not $real) { $real = $Path }
        $tries = @($Path, $real) | ForEach-Object { $_; $_ -replace '^/usr/lib/', '/lib/'; $_ -replace '^/lib/', '/usr/lib/' } | Select-Object -Unique
        foreach ($try in $tries) {
            if ($dpkg) {
                # "package:arch: path" (or "package: path"); a file several packages share lists them with commas
                $owner = dpkg-query -S $try 2>$null | Where-Object { $_ -notmatch '^diversion ' } | Select-Object -First 1
                if ($LASTEXITCODE -eq 0 -and $owner) { return (($owner -split ': ', 2)[0] -split ',')[0].Trim() }
            }
            else {
                $owner = pacman -Qqo $try 2>$null | Select-Object -First 1
                if ($LASTEXITCODE -eq 0 -and $owner) { return $owner.Trim() }
            }
        }
        $global:LASTEXITCODE = 0
    }

    function Get-Text([string]$Path) {
        $lines = (Get-Content -LiteralPath $Path -Raw) -replace "`r`n?", "`n" -split "`n" | ForEach-Object { $_.TrimEnd() }
        ($lines -join "`n").Trim("`n")
    }

    # Each package: what it is, where its source is, and its copyright and licence files
    function Get-PackageInfo([string]$Name) {
        if ($dpkg) {
            # $Name keeps its architecture (libc6:amd64), so one package answers
            $fields = (dpkg-query -W -f '${Version}\t${source:Package}\t${source:Version}' $Name) -split "`t"
            $docs = @("/usr/share/doc/$(($Name -split ':')[0])/copyright")
            $info = @{ Version = $fields[0]; Source = "the $($fields[1]) $($fields[2]) source package, in the distribution's archive (apt-get source $($fields[1])=$($fields[2]))" }
        }
        else {
            $version = ((pacman -Q $Name) -split ' ')[1]
            $licences = (((pacman -Qi $Name | Where-Object { $_ -match '^Licenses\s*:' }) -replace '^Licenses\s*:\s*', '').Trim() -split '\s{2,}') -join ', '
            $docs = @(Get-ChildItem -LiteralPath "/usr/share/licenses/$Name" -File -ErrorAction SilentlyContinue | ForEach-Object FullName)
            foreach ($id in @($licences -split '\s+' | Where-Object { $_ -and $_ -notin @('AND', 'OR', 'WITH') } | ForEach-Object { $_.Trim('(),') })) {
                $common = "/usr/share/licenses/spdx/$id.txt"
                if (Test-Path -LiteralPath $common) { $docs += $common }
            }
            $info = @{ Version = $version; Licence = $licences; Source = "the Arch Linux package $Name $version, from its sources (pkgctl repo clone $Name)" }
        }
        $info.Texts = @($docs | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | ForEach-Object { @{ Name = $_; Text = Get-Text $_ } } | Where-Object { $_.Text })
        $info
    }

    $packages = [ordered]@{}
    $missing = [System.Collections.Generic.List[string]]::new()
    foreach ($f in $files) {
        $rel = [System.IO.Path]::GetRelativePath($AppDir, $f.FullName) -replace '\\', '/'
        $system = Find-System $rel $f.Name
        $package = if ($system) { Find-Package $system }
        if (-not $package) { $missing.Add($rel); continue }
        if (-not $packages.Contains($package)) { $packages[$package] = [System.Collections.Generic.List[string]]::new() }
        $packages[$package].Add($rel)
    }
    if ($missing.Count) { throw "No package is known for these files the AppImage holds, so their notices can't be written:`n  $($missing -join "`n  ")" }

    $texts = [System.Collections.Generic.List[string]]::new()
    $numbers = @{}
    function Get-Number([string]$Text) {
        if (-not $numbers.ContainsKey($Text)) {
            $texts.Add($Text)
            $numbers[$Text] = $texts.Count
        }
        $numbers[$Text]
    }

    $body = [System.Text.StringBuilder]::new()
    function Add-Line([string]$Line = '') { [void]$body.Append($Line).Append("`n") }
    Add-Line 'NOTICES FOR THE LIBRARIES TASK PROXY''S APPIMAGE BUNDLES'
    Add-Line
    Add-Line 'The AppImage of Task Proxy carries these libraries and programs, copied unchanged from the packages of the Linux'
    Add-Line 'system it was built on, each under its own licence (THIRD-PARTY-NOTICES.txt lists the rest of what Task Proxy'
    Add-Line 'includes). Each entry names the package, the files taken from it, where its source is, and its copyright and'
    Add-Line 'licence texts, which are written at the end, each once, by number. The libraries are linked dynamically: each'
    Add-Line 'can be replaced with another build of it in an unpacked AppImage (run it with --appimage-extract).'
    Add-Line
    Add-Line 'Generated by PowerShell/AppImageNotices.ps1 when the AppImage was built.'
    foreach ($name in ($packages.Keys | Sort-Object -Culture '')) {
        $info = Get-PackageInfo $name
        if (-not $info.Texts.Count) { throw "The package $name has no copyright or licence file here to write." }
        Add-Line
        Add-Line "$name $($info.Version)"
        if ($info.Licence) { Add-Line "  Licence: $($info.Licence)" }
        Add-Line "  Files: $($packages[$name] -join ', ')"
        Add-Line "  Source: $($info.Source)"
        Add-Line "  Texts: $(($info.Texts | ForEach-Object { "[$(Get-Number $_.Text)] $($_.Name)" }) -join ', ')"
    }
    Add-Line
    Add-Line '== Copyright and licence texts =='
    for ($i = 0; $i -lt $texts.Count; $i++) {
        Add-Line
        Add-Line "---- [$($i + 1)] ----"
        Add-Line
        Add-Line $texts[$i]
    }
    [System.IO.File]::WriteAllText($Out, $body.ToString(), [System.Text.UTF8Encoding]::new($false))
    Write-Host "Wrote $Out`: $($packages.Count) packages, $($files.Count) files, $($texts.Count) texts."
}
finally {
    if ($temp) { Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue }
}
