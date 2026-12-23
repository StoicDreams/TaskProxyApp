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

    It 'runs actions of others only by their commit' {
        # (A tag can be moved to other code, which would then run with the release's keys and the upload's password)
        $used = @([regex]::Matches($workflow, '(?m)\buses: ([^\s@]+)@(\S+)') | Where-Object { $_.Groups[1].Value -notlike 'actions/*' })
        $used | Should -Not -BeNullOrEmpty
        foreach ($action in $used) { $action.Groups[2].Value | Should -Match '^[0-9a-f]{40}$' -Because "$($action.Groups[1].Value) is another's" }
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

    It 'makes on Windows every installer that collect.ps1 collects' {
        # (cargo-packager makes only the NSIS installer on Windows unless the formats are named, so the MSI collect.ps1
        # looks for was never made and the Windows build failed)
        $job = [regex]::Match($workflow, '(?ms)^  build-windows:\n(.*?)(?=^  [a-z-]+:\n)').Groups[1].Value
        $packager = [regex]::Match($job, '(?m)^ +run: cargo packager (.+)$')
        $packager.Success | Should -BeTrue -Because 'the Windows build makes its bundles with cargo-packager'
        $formats = [regex]::Match($packager.Groups[1].Value, '--formats ([a-z,]+)')
        $formats.Success | Should -BeTrue -Because 'cargo-packager makes only its default formats unless they are named'
        $named = @($formats.Groups[1].Value -split ',')
        $collect = (Read-File $Root 'native/packaging/collect.ps1') -replace "`r`n", "`n"
        $windows = [regex]::Match($collect, '(?ms)^elseif \(\$IsWindows\) \{\n(.*?)^\}').Groups[1].Value
        $kinds = @{ '*.exe' = 'nsis'; '*.msi' = 'wix' }
        $wanted = @([regex]::Matches($windows, "Find-Bundle '([^']+)'") | ForEach-Object { $_.Groups[1].Value })
        $wanted | Should -Not -BeNullOrEmpty
        foreach ($bundle in $wanted) {
            $kinds.Keys | Should -Contain $bundle -Because "collect.ps1 collects $bundle"
            $named | Should -Contain $kinds[$bundle] -Because "collect.ps1 collects $bundle, which $($kinds[$bundle]) makes"
        }
    }
}
