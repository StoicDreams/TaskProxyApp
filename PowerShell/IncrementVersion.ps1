# This script is used to update the Patch version number
Param (
    [Switch]$major,
    [Switch]$minor
)

$sharedFunctionsPath = Join-Path -Path $PSScriptRoot -ChildPath “SharedMethods.ps1"

. $sharedFunctionsPath

$version = $null
$vmajor = 0
$vminor = 0
$vpatch = 0

# The app's own version, the [package] version at the start of a line in native/Cargo.toml, the app's. Its crates take
# the same version. Other Cargo.toml files in the repo, such as a spike's, have versions of their own and of what they
# depend on, which are never changed here.
$rgxTargetGetVersion = '(?m)^version = "([0-9]+)\.([0-9]+)\.([0-9]+)"'
# (Paths as they are: a folder named with [ ] is never read as a wildcard)
$projectRoot = Resolve-Path -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath "..")
$manifests = @('native/Cargo.toml', 'services/Cargo.toml') | ForEach-Object { Join-Path $projectRoot $_ } | Where-Object { Test-Path -LiteralPath $_ }

$result = Select-String -LiteralPath (Join-Path $projectRoot 'native/Cargo.toml') -Pattern $rgxTargetGetVersion
if ($result.Matches.Count -gt 0) {
    $vmajor = [int]$result.Matches[0].Groups[1].Value
    $vminor = [int]$result.Matches[0].Groups[2].Value
    $vpatch = [int]$result.Matches[0].Groups[3].Value
    if ($major) {
        $vmajor = $vmajor + 1;
        $vminor = 0;
        $vpatch = 0;
    }
    elseif ($minor) {
        $vminor = $vminor + 1;
        $vpatch = 0;
    }
    else {
        $vpatch = $vpatch + 1;
    }
    $version = "$vmajor.$vminor.$vpatch"
}
else {
    Write-Host "Source Not Found" -ForegroundColor Red
}

Write-Host "Found version $version";

if ($null -ne $version) {
    Write-Host Found Version: $version -ForegroundColor Green
    $rootpath = Get-Location
    $rootpath = $rootpath.ToString().ToLower()
    Write-Host Path: "Root Path Start: $rootpath"

    foreach ($manifest in $manifests) {
        # (Only the first, the [package]'s, as read above)
        UpdateProjectVersion $manifest $version '(?m)^version = "([0-9\.]+)"' "version = ""$version""" 1
    }
    FilteredFileUpdate "$projectRoot/Docs" README.md '\[Version: ([0-9\.]+)\]' "[Version: $version]"
    # (The workflows' folder alone, not the whole project with its build output)
    $workflows = Join-Path $projectRoot '.github' 'workflows'
    FilteredFileUpdate $workflows deploy.yml ' VERSION: ([0-9\.]+)' " VERSION: $version"
    FilteredFileUpdate $workflows deploy.yml ' if: (false|true)' " if: true"
}
else {
    Write-Host Current version was not found -ForegroundColor Red
    exit 1
}
