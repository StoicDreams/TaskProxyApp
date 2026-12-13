# UpdateIcons.ps1, which bundles every Web UI icon from the CDN with the app (Publish.ps1 runs it), against a stand-in
# CDN on this computer. It writes only to a temporary folder.

BeforeAll {
    . (Join-Path $PSScriptRoot 'Support.ps1')
    <# A stand-in for cdn.myfi.ws/icons/, answering with these files by name (404 for anything else), on its own thread. #>
    function Start-Cdn([hashtable]$Files) {
        for ($try = 1; ; $try++) {
            # A free port, which another program could take before the listener does, so a taken one is tried again.
            $probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
            $probe.Start()
            $port = $probe.LocalEndpoint.Port
            $probe.Stop()
            $listener = [System.Net.HttpListener]::new()
            $listener.Prefixes.Add("http://127.0.0.1:$port/")
            try { $listener.Start(); break }
            catch { $listener.Close(); if ($try -ge 10) { throw } }
        }
        $server = [powershell]::Create()
        [void]$server.AddScript({
                param($Listener, $Files)
                while ($Listener.IsListening) {
                    try { $context = $Listener.GetContext() } catch { break }
                    $name = [uri]::UnescapeDataString(($context.Request.Url.AbsolutePath -replace '^/icons/', ''))
                    if ($Files.ContainsKey($name)) {
                        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Files[$name])
                        $context.Response.ContentType = 'text/plain'
                        $context.Response.OutputStream.Write($bytes, 0, $bytes.Length)
                    }
                    else { $context.Response.StatusCode = 404 }
                    $context.Response.Close()
                }
            }).AddArgument($listener).AddArgument($Files)
        $running = $server.BeginInvoke()
        [pscustomobject]@{ Root = "http://127.0.0.1:$port/icons/"; Listener = $listener; Server = $server; Running = $running }
    }
    function Stop-Cdn($Cdn) {
        $Cdn.Listener.Stop()
        $Cdn.Listener.Close()
        [void]$Cdn.Server.EndInvoke($Cdn.Running)
        $Cdn.Server.Dispose()
    }
    function Invoke-UpdateIcons($Cdn, [string]$Output) {
        Invoke-Script $Root (Join-Path $Scripts 'UpdateIcons.ps1') @('-Root', $Cdn.Root, '-Output', $Output)
    }
    function New-BundlePath([string]$Folder = 'resources') { Join-Path (New-TempFolder 'update-icons-') $Folder 'icons' 'webui-icons.json' }
    $list = @(@{ name = 'bell'; tags = 'alert ring' }, @{ name = 'anchor'; tags = 'ship' }, @{ name = '../secret'; tags = '' }) | ConvertTo-Json -Compress
}

AfterAll { Remove-TestTemps }

Describe 'UpdateIcons.ps1' {
    It 'bundles every listed icon by name, leaves out names that are not icon names, and rewrites nothing unchanged' {
        $cdn = Start-Cdn @{ 'all.json' = $list; 'bell.webui' = "WEBUI-ICON-BELL`r`nM0 0"; 'anchor.webui' = "WEBUI-ICON-ANCHOR`nM1 1" }
        $output = New-BundlePath
        try {
            $result = Invoke-UpdateIcons $cdn $output
            $result.Code | Should -Be 0 -Because $result.Output
            $bundle = Get-Content $output -Raw | ConvertFrom-Json
            ($bundle.list | ForEach-Object { "$($_.name): $($_.tags)" }) -join ', ' | Should -BeExactly 'anchor: ship, bell: alert ring'
            $bundle.icons.PSObject.Properties.Name -join ', ' | Should -BeExactly 'anchor, bell'
            $bundle.icons.anchor | Should -BeExactly "WEBUI-ICON-ANCHOR`nM1 1"
            $bundle.icons.bell | Should -BeExactly "WEBUI-ICON-BELL`nM0 0"
            $written = (Get-Item $output).LastWriteTimeUtc
            $again = Invoke-UpdateIcons $cdn $output
            $again.Code | Should -Be 0 -Because $again.Output
            $again.Output | Should -MatchExactly (Text 'up to date')
            (Get-Item $output).LastWriteTimeUtc | Should -Be $written
        }
        finally {
            Stop-Cdn $cdn
        }
    }

    It 'a bundle under a folder whose name has [ ] in it is kept when the CDN cannot be read, and left alone when unchanged' {
        # (The folder was read as a wildcard, so the bundle there was taken for missing: the script failed offline, and
        # rewrote an unchanged bundle)
        $cdn = Start-Cdn @{ 'all.json' = $list; 'bell.webui' = "WEBUI-ICON-BELL`nM0 0" }
        $output = New-BundlePath 'app [old]'
        try {
            Write-File (Split-Path $output -Parent) (Split-Path $output -Leaf) "{`"list`":[],`"icons`":{}}`n"
            $kept = Invoke-UpdateIcons $cdn $output
            $kept.Code | Should -Be 0 -Because $kept.Output
            $kept.Output | Should -MatchExactly (Text 'bundled ones are kept')
        }
        finally {
            Stop-Cdn $cdn
        }
        $cdn = Start-Cdn @{ 'all.json' = $list; 'bell.webui' = "WEBUI-ICON-BELL`nM0 0"; 'anchor.webui' = "WEBUI-ICON-ANCHOR`nM1 1" }
        try {
            (Invoke-UpdateIcons $cdn $output).Code | Should -Be 0
            $again = Invoke-UpdateIcons $cdn $output
            $again.Code | Should -Be 0 -Because $again.Output
            $again.Output | Should -MatchExactly (Text 'up to date')
        }
        finally {
            Stop-Cdn $cdn
        }
    }

    It 'keeps the bundle it has when the CDN cannot be read, and fails when there is none' {
        # One icon listed but missing, as a CDN mid-deploy might be
        $cdn = Start-Cdn @{ 'all.json' = $list; 'bell.webui' = "WEBUI-ICON-BELL`nM0 0" }
        $output = New-BundlePath
        try {
            $none = Invoke-UpdateIcons $cdn $output
            $none.Code | Should -Not -Be 0
            Test-Path $output | Should -BeFalse
            Write-File (Split-Path $output -Parent) (Split-Path $output -Leaf) "{`"list`":[],`"icons`":{}}`n"
            $kept = Invoke-UpdateIcons $cdn $output
            $kept.Code | Should -Be 0 -Because $kept.Output
            $kept.Output | Should -MatchExactly (Text 'bundled ones are kept')
            [System.IO.File]::ReadAllText($output) | Should -BeExactly "{`"list`":[],`"icons`":{}}`n"
        }
        finally {
            Stop-Cdn $cdn
        }
    }
}
