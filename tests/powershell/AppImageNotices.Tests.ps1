# PowerShell/AppImageNotices.ps1, which writes the notices of the system libraries the AppImage bundles from the
# packages of the machine that built it (dpkg or pacman). It reads a stand-in unpacked AppImage of libraries every Linux
# system has, in a temporary folder.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    function New-AppDir([string[]]$Files) {
        $dir = New-TempFolder 'appimage-notices-'
        foreach ($path in $Files) { Write-File (Join-Path $dir 'squashfs-root') $path '' }
        $dir
    }
    function Invoke-Notices([string]$Dir) {
        $out = Join-Path $Dir 'notices.txt'
        $result = Invoke-Script $Dir (Join-Path $Scripts 'AppImageNotices.ps1') @('-AppDir', (Join-Path $Dir 'squashfs-root'), '-Out', $out)
        $result | Add-Member -NotePropertyName Out -NotePropertyValue $out -PassThru
    }
}

AfterAll { Remove-TestTemps }

Describe 'AppImageNotices.ps1' {
    # The script reads a Linux system's packages (dpkg or pacman), where the AppImage is built: there is nothing of it
    # to run on Windows or macOS.
    if ($IsLinux) {
        It 'each library the AppImage holds is listed under its package, with its source and licence texts' {
            $dir = New-AppDir 'usr/lib/libc.so.6', 'usr/lib/libz.so.1', 'usr/bin/task-proxy', 'usr/lib/Task Proxy/THIRD-PARTY-NOTICES.txt'
            $result = Invoke-Notices $dir
            $result.Code | Should -Be 0 -Because $result.Output
            $text = [System.IO.File]::ReadAllText($result.Out)
            foreach ($file in 'usr/lib/libc.so.6', 'usr/lib/libz.so.1') {
                $entry = $text -split "`n`n" | Where-Object { $_.Contains("  Files: $file") } | Select-Object -First 1
                $entry | Should -MatchExactly '\n {2}Source: .+\n {2}Texts: \[\d+\] /usr/share/\S+' -Because $file
            }
            # Each text written once, at the end
            $numbers = @([regex]::Matches($text, '(?m)^---- \[(\d+)\] ----$') | ForEach-Object { [int]$_.Groups[1].Value })
            $numbers.Count | Should -BeGreaterThan 0
            $numbers -join ', ' | Should -Be ((1..$numbers.Count) -join ', ')
            # Not the app, nor its resources
            $text | Should -Not -MatchExactly (Text 'task-proxy')
            $text | Should -Not -MatchExactly (Text 'THIRD-PARTY-NOTICES.txt,')
        }

        It "a library whose package can't be found stops it, naming the library" {
            $dir = New-AppDir 'usr/lib/libc.so.6', 'usr/lib/libnot-a-real-library.so.1'
            $result = Invoke-Notices $dir
            $result.Code | Should -Not -Be 0
            $result.Output | Should -MatchExactly (Text 'usr/lib/libnot-a-real-library.so.1')
        }
    }
}
