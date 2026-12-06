# Turns off the deploy workflow's build jobs (each `if: true` in deploy.yml becomes `if: false`), so a push to main runs
# the tests without building or publishing a release. IncrementVersion.ps1 turns them back on.
$sharedFunctionsPath = Join-Path -Path $PSScriptRoot -ChildPath "SharedMethods.ps1"

. $sharedFunctionsPath

$projectRoot = Resolve-Path (Join-Path -Path $PSScriptRoot -ChildPath "..")

FilteredFileUpdate $projectRoot deploy.yml ' if: (false|true)' " if: false"
