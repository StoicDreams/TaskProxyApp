# The deploy workflow (.github/workflows/deploy.yml), read as text: what its jobs may do with the repository.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    $workflow = (Read-File $Root '.github/workflows/deploy.yml') -replace "`r`n", "`n"
}

Describe 'deploy.yml' {
    It 'gives every job read access to the repository and nothing more, unless a job asks for it' {
        # (Without this, the test, publish and catalog jobs ran with whatever the repository's default token allows,
        # which can be writing to it)
        $top = [regex]::Match($workflow, '(?m)^permissions:\n((?: +.+\n)+)')
        $top.Success | Should -BeTrue -Because 'the workflow sets its permissions before its jobs'
        $top.Index | Should -BeLessThan $workflow.IndexOf("`njobs:")
        @($top.Groups[1].Value.Trim() -split "\n" | ForEach-Object { $_.Trim() }) | Should -Be @('contents: read')
        # No job asks for more
        @([regex]::Matches($workflow, '(?m)^ +[a-z-]+: write\b')).Count | Should -Be 0
    }

    It 'builds, signs and publishes a platform only after every test job passes' {
        # (The builds sign and notarize what they build, which nothing is unless every test passed)
        $jobs = [ordered]@{}
        $body = $workflow.Substring($workflow.IndexOf("`njobs:") + 1)
        foreach ($match in [regex]::Matches($body, '(?m)^  ([a-z-]+):\n((?:(?:    .*|\s*|  #.*)\n)*)')) {
            $needs = [regex]::Match($match.Groups[2].Value, '(?m)^    needs: (?:\[(.+)\]|(.+))$')
            $names = if ($needs.Success) { @("$($needs.Groups[1].Value)$($needs.Groups[2].Value)" -split ',' | ForEach-Object { $_.Trim() }) } else { @() }
            $jobs[$match.Groups[1].Value] = $names
        }
        $tests = @($jobs.Keys | Where-Object { $_ -like 'test-*' -or $_ -like 'check-*' })
        $tests | Should -Not -BeNullOrEmpty
        foreach ($name in $jobs.Keys) {
            foreach ($need in $jobs[$name]) { $jobs.Keys | Should -Contain $need -Because "$name needs $need" }
        }
        $builds = @($jobs.Keys | Where-Object { $_ -like 'build-*' })
        $builds | Should -Not -BeNullOrEmpty
        foreach ($build in $builds) {
            foreach ($test in $tests) { $jobs[$build] | Should -Contain $test -Because "$build signs only what $test passed" }
        }
        $publishes = @($jobs.Keys | Where-Object { $_ -like 'publish-*' })
        $publishes | Should -Not -BeNullOrEmpty
        foreach ($publish in $publishes) {
            $jobs[$publish] | Should -Contain ($publish -replace '^publish-', 'build-')
            foreach ($test in $tests) { $jobs[$publish] | Should -Contain $test -Because "$publish ships only what $test passed" }
        }
    }
}
