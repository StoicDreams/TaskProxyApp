# native/packaging/linuxdeploy-plugin-webkit.sh, which readies an AppImage's web view. It runs on a stand-in AppDir in a
# temporary folder, with stand-ins for pkg-config and ldd, so nothing of this computer's GLib is read.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    $Plugin = Join-Path $Root 'native/packaging/linuxdeploy-plugin-webkit.sh'

    <# A folder with an AppDir whose WebKit already finds its helpers inside it, a computer's libraries (`system`), and
    the programs that say where they are. #>
    function New-Build([string[]]$Libraries) {
        $dir = New-TempFolder 'webkit-plugin-'
        Write-File $dir 'app/usr/lib/libwebkit2gtk-4.1.so.0' "`0././/lib/webkit2gtk-4.1`0"
        Write-File $dir 'app/usr/lib/libidn2.so.0' 'already there'
        foreach ($name in $Libraries) { Write-File $dir "system/$name" $name }
        Write-File $dir 'bin/pkg-config' "#!/bin/sh`necho '$dir/system/modules'`n"
        $line = { param($name) "	$name => $dir/system/$name (0x00007f0000000000)" }
        $gio = (& $line 'libffi.so.8')
        $all = @('libgio-2.0.so.0', 'libffi.so.8', 'libgnutls.so.30', 'libnettle.so.9', 'libidn2.so.0', 'libp11-kit.so.0' | ForEach-Object { & $line $_ }) -join "`n"
        Write-File $dir 'bin/ldd' "#!/bin/sh`ncase `"`$1`" in`n*/libgiognutls.so) cat <<'END'`n	linux-vdso.so.1 (0x00007f0000000000)`n$all`nEND`n;;`n*) cat <<'END'`n$gio`nEND`n;;`nesac`n"
        chmod +x (Join-Path $dir 'bin/pkg-config') (Join-Path $dir 'bin/ldd')
        $dir
    }
    function Invoke-Plugin([string]$Dir) {
        Invoke-Program 'bash' @($Plugin, '--appdir', (Join-Path $Dir 'app')) $Dir @{ PATH = "$(Join-Path $Dir 'bin'):$env:PATH" }
    }
}

AfterAll { Remove-TestTemps }

Describe 'linuxdeploy-plugin-webkit.sh' {
    # (AppImages are only made on Linux)
    if ($IsLinux) {
        It "GLib's TLS module goes into the AppImage with the libraries only it needs" {
            $dir = New-Build 'modules/libgiognutls.so', 'libgio-2.0.so.0', 'libffi.so.8', 'libgnutls.so.30', 'libnettle.so.9', 'libidn2.so.0', 'libp11-kit.so.0'
            $result = Invoke-Plugin $dir
            $result.Code | Should -Be 0 -Because $result.Output
            $lib = Join-Path $dir 'app/usr/lib'
            Join-Path $lib 'gio/modules/libgiognutls.so' | Should -Exist
            Join-Path $lib 'libgnutls.so.30' | Should -Exist
            Join-Path $lib 'libnettle.so.9' | Should -Exist
            # What's there stays, what GLib needs was linuxdeploy's to choose, and p11-kit is the computer's own
            [System.IO.File]::ReadAllText((Join-Path $lib 'libidn2.so.0')) | Should -Be 'already there'
            Join-Path $lib 'libffi.so.8' | Should -Not -Exist
            Join-Path $lib 'libp11-kit.so.0' | Should -Not -Exist
        }

        It 'no AppImage is made without the module, which no https site loads without' {
            $dir = New-Build 'libgio-2.0.so.0'
            $result = Invoke-Plugin $dir
            $result.Code | Should -Not -Be 0
            $result.Output | Should -MatchExactly 'glib-networking'
        }
    }
}
