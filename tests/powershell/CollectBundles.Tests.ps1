# native/packaging/collect.ps1, which the release workflow runs after cargo-packager: it places and names the bundles as
# the Tauri app's were, so the CDN's catalog lists them and Tauri installs update to them. It runs on bundles made up in
# a temporary folder, never in this repo.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    function Invoke-Collect([string[]]$Arguments = @()) {
        $dir = New-TempFolder 'collect-'
        # What cargo-packager makes on each platform; each platform collects its own
        $packages = Join-Path $dir 'packages'
        foreach ($path in 'appimage/task-proxy_2.3.4_x86_64.AppImage', 'deb/task-proxy_2.3.4_amd64.deb', 'nsis/task-proxy_2.3.4_x64-setup.exe', 'wix/task-proxy_2.3.4_x64_en-US.msi',
            'app/Task Proxy.app/Contents/Info.plist', 'dmg/task-proxy_2.3.4_aarch64.dmg') {
            Write-File $packages $path $path
        }
        $result = Invoke-Script $dir (Join-Path $Root 'native' 'packaging' 'collect.ps1') (@('-Version', '2.3.4', '-Out', (Join-Path $dir 'bundle'), '-Packages', $packages) + $Arguments) @{ UPDATE_SIGNING_KEY = '' }
        $result | Add-Member -NotePropertyName Dir -NotePropertyValue $dir -PassThru
    }
}

AfterAll { Remove-TestTemps }

Describe 'collect.ps1' {
    It "this platform's bundles are placed and named as the Tauri app's were" {
        $result = Invoke-Collect '-NoSign'
        $result.Code | Should -Be 0 -Because $result.Output
        $bundle = Join-Path $result.Dir 'bundle'
        $expected = if ($IsLinux) {
            @{ 'appimage/Task Proxy_2.3.4_amd64.AppImage' = 'appimage/task-proxy_2.3.4_x86_64.AppImage'; 'deb/Task Proxy_2.3.4_amd64.deb' = 'deb/task-proxy_2.3.4_amd64.deb' }
        }
        elseif ($IsWindows) { @{ 'nsis/Task Proxy_2.3.4_x64-setup.exe' = 'nsis/task-proxy_2.3.4_x64-setup.exe'; 'msi/Task Proxy_2.3.4_x64_en-US.msi' = 'wix/task-proxy_2.3.4_x64_en-US.msi' } }
        else { @{ 'dmg/Task Proxy_2.3.4_aarch64.dmg' = 'dmg/task-proxy_2.3.4_aarch64.dmg' } }
        foreach ($path in $expected.Keys) { Read-File $bundle $path | Should -BeExactly $expected[$path] }
        # The .app packed for the updater, on a Mac
        Test-Path (Join-Path $bundle 'macos' 'Task Proxy.app.tar.gz') | Should -Be ([bool]$IsMacOS)
    }

    It 'without the signing key it stops rather than publish updates no one can install' {
        $result = Invoke-Collect
        $result.Code | Should -Not -Be 0
        $result.Output | Should -MatchExactly (Text 'UPDATE_SIGNING_KEY is needed')
        Test-Path (Join-Path $result.Dir 'bundle' 'appimage' 'Task Proxy_2.3.4_amd64.AppImage.sig') | Should -BeFalse
    }
}
