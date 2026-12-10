
function UpdateProjectVersion {
    Param (
        [string] $projectPath,
        [string] $version,
        [string] $rgxTargetXML,
        [string] $newXML,
        # How many matches to change, from the start: all of them unless given. Only the matches change, never other
        # text that happens to read the same (a dependency at the app's own version).
        [int] $count = -1
    )

    # (Paths as they are: a folder named with [ ] is never read as a wildcard)
    if (!(Test-Path -LiteralPath $projectPath)) {
        Write-Host "Not found - $projectPath" -BackgroundColor Red -ForegroundColor White
        return;
    }
    $content = Get-Content -LiteralPath $projectPath -Encoding UTF8 -Raw
    $pattern = [regex]::new($rgxTargetXML)
    if (-not $pattern.IsMatch($content)) { return; }
    Write-Host "Matches '$($pattern.Match($content).Value)'";
    $newContent = $pattern.Replace($content, $newXML.Replace('$', '$$'), $count)
    if ($newContent -eq $content) {
        Write-Host "Already up to date - $projectPath - $newXML" -ForegroundColor Cyan
        return;
    }
    $newContent.Trim() | Set-Content -LiteralPath $projectPath -Encoding UTF8
    Write-Host "Updated - $projectPath" -ForegroundColor Green
}

function FilteredFileUpdate {
    Param (
        [string] $path,
        [string] $filter,
        [string] $rgxTargetXML,
        [string] $newXML
    )
    $count = 0
    if (Test-Path -LiteralPath $path) {
        Get-ChildItem -LiteralPath $path -Filter $filter -Recurse -File -Force | ForEach-Object {
            $count += 1
            UpdateProjectVersion $_.FullName $version $rgxTargetXML $newXML
        }
    }
    if ($count -eq 0) {
        Write-Host "Filter not matched $path -> $filter" -ForegroundColor Red
    }
}
