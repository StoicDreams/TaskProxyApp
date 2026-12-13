<#
.SYNOPSIS
Downloads every Web UI icon from the CDN into the bundle the app is built with, so its icons show with no network.

.DESCRIPTION
Reads the CDN's icon list (icons/all.json) and each icon's .webui file, and writes them as one file,
services/resources/icons/webui-icons.json: the list, with each icon's name and words, and each icon's definition by
name. The app reads its icons from this bundle, and from the CDN only for an icon added after it was built. Publish.ps1
runs this before every commit.

The bundle is written only when something changed, in name order, so an unchanged CDN leaves the file as it is. When the
CDN can't be reached, the bundle there is kept, with a warning, so a commit can still be made offline; with no bundle
yet, it fails.

.PARAMETER Root
Where the icons are: https://cdn.myfi.ws/icons/ unless given (a MyFiCDN checkout's local server, for one).

.PARAMETER Output
The bundle's path. services/resources/icons/webui-icons.json in this project unless given.
#>
[CmdletBinding()]
param(
    [string]$Root = 'https://cdn.myfi.ws/icons/',
    [string]$Output
)
$ErrorActionPreference = 'Stop'
if (-not $Root.EndsWith('/')) { $Root += '/' }
if (-not $Output) { $Output = Join-Path (Split-Path $PSScriptRoot -Parent) 'services/resources/icons/webui-icons.json' }

function Get-Text([string]$Url) {
    $response = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec 30
    if ($response.Content -is [byte[]]) { return [System.Text.Encoding]::UTF8.GetString($response.Content) }
    return [string]$response.Content
}

try {
    $list = Get-Text "${Root}all.json" | ConvertFrom-Json
    # Names as the app accepts them: letters, digits, - and _ only
    $icons = @($list | Where-Object { $_.name -match '^[A-Za-z0-9_-]{1,80}$' } | Sort-Object name -Unique)
    if (-not $icons.Count) { throw "The icon list at ${Root}all.json names no icons." }
    $definitions = [ordered]@{}
    $read = $icons | ForEach-Object -ThrottleLimit 16 -Parallel {
        $name = $_.name
        $response = Invoke-WebRequest -Uri "$($using:Root)$name.webui" -UseBasicParsing -TimeoutSec 30
        $text = if ($response.Content -is [byte[]]) { [System.Text.Encoding]::UTF8.GetString($response.Content) } else { [string]$response.Content }
        [pscustomobject]@{ name = $name; text = $text.Replace("`r", '') }
    }
    foreach ($icon in ($read | Sort-Object name)) {
        if (-not $icon.text.StartsWith('WEBUI-ICON-')) { throw "Icon $($icon.name) on the CDN isn't a Web UI icon." }
        $definitions[$icon.name] = $icon.text
    }
}
catch {
    if (Test-Path -LiteralPath $Output) {
        Write-Warning "The icons couldn't be read from $Root, so the bundled ones are kept as they are: $($_.Exception.Message)"
        exit 0
    }
    throw "The icons couldn't be read from $Root, and there is no bundle yet: $($_.Exception.Message)"
}

$bundle = [ordered]@{
    list  = @($icons | ForEach-Object { [ordered]@{ name = $_.name; tags = [string]$_.tags } })
    icons = $definitions
}
$json = ($bundle | ConvertTo-Json -Depth 5 -Compress) + "`n"
$old = if (Test-Path -LiteralPath $Output) { [System.IO.File]::ReadAllText($Output) } else { '' }
if ($old -eq $json) {
    Write-Host "The $($definitions.Count) bundled icons are up to date."
    exit 0
}
New-Item -ItemType Directory -Force -Path (Split-Path $Output -Parent) | Out-Null
[System.IO.File]::WriteAllText($Output, $json, [System.Text.UTF8Encoding]::new($false))
Write-Host "Bundled $($definitions.Count) icons in $Output."
