# Native Windows release verifier for office_mode.
# Usage: pwsh -NoProfile -File scripts/verify_release_win.ps1 -Tag <tag> -BundleDir <dir> [-BootstrapPinnedScoop]
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [Parameter(Mandatory = $true)][string]$BundleDir,
    [switch]$BootstrapPinnedScoop
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if ($Tag -notmatch '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$') {
    throw "Invalid tag: $Tag"
}
$Ver = $Tag.TrimStart('v')
$Target = "x86_64-pc-windows-msvc"
$ArchiveName = "office_mode-$Tag-$Target.zip"

$BundlePath = (Resolve-Path -LiteralPath $BundleDir).Path
$ArchivePath = Join-Path $BundlePath $ArchiveName
$SumsPath = Join-Path $BundlePath "SHA256SUMS.txt"

if (-not (Test-Path -LiteralPath $ArchivePath -PathType Leaf)) {
    throw "Archive not found: $ArchivePath"
}
if (-not (Test-Path -LiteralPath $SumsPath -PathType Leaf)) {
    throw "SHA256SUMS.txt not found: $SumsPath"
}

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent $ScriptDir
$InstallPs1 = Join-Path $ScriptDir "install.ps1"
$ScoopBuilder = Join-Path $ScriptDir "build_scoop_manifest.py"
$ScoopTemplate = Join-Path $RepoRoot "packaging\scoop\office_mode.json"

foreach ($reqPath in @($InstallPs1, $ScoopBuilder, $ScoopTemplate)) {
    if (-not (Test-Path -LiteralPath $reqPath -PathType Leaf)) {
        throw "Required file not found: $reqPath"
    }
}

$PythonCmd = Get-Command python3 -ErrorAction SilentlyContinue
if (-not $PythonCmd) {
    $PythonCmd = Get-Command python -ErrorAction SilentlyContinue
}
if (-not $PythonCmd) {
    throw "Python executable (python3 or python) not found on PATH."
}
$PythonExe = $PythonCmd.Source

function Assert-Exact {
    param(
        [string]$Actual,
        [string]$Expected,
        [string]$Label
    )
    if ($Actual -ne $Expected) {
        throw "${Label}: expected '$Expected', got '$Actual'"
    }
}

Write-Host "==> Verifying SHA256SUMS.txt and $ArchiveName"
$SumsRaw = [System.IO.File]::ReadAllText($SumsPath, [System.Text.Encoding]::UTF8)
if ($SumsRaw.Contains("`r")) {
    throw "SHA256SUMS.txt must use LF line endings (CR found)."
}
$SumsLines = @($SumsRaw.Split("`n") | Where-Object { $_ -ne "" })
if ($SumsLines.Count -ne 5) {
    throw "Expected 5 lines in SHA256SUMS.txt, got $($SumsLines.Count)"
}
$SeenSums = @{}
foreach ($Line in $SumsLines) {
    if ($Line -notmatch '^([0-9a-f]{64})  ([^\s*].*)$') {
        throw "Malformed SHA256SUMS.txt line: $Line"
    }
    $Digest = $Matches[1]
    $FileName = $Matches[2]
    if ($SeenSums.ContainsKey($FileName)) {
        throw "Duplicate entry in SHA256SUMS.txt: $FileName"
    }
    $SeenSums[$FileName] = $Digest
}
if (-not $SeenSums.ContainsKey($ArchiveName)) {
    throw "Missing $ArchiveName in SHA256SUMS.txt"
}
$ActualHash = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
Assert-Exact -Actual $ActualHash -Expected $SeenSums[$ArchiveName] -Label "$ArchiveName SHA-256"

$TempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("verify_release_win_" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TempRoot -Force | Out-Null

$ServerProc = $null
$OrigScoop = $env:SCOOP
$OrigPath = $env:PATH

try {
    $UnpackDir = Join-Path $TempRoot "unpack"
    Expand-Archive -LiteralPath $ArchivePath -DestinationPath $UnpackDir -Force

    Write-Host "==> Checking unpacked archive contents and --version"
    foreach ($Rel in @("office.exe", "office-hook.exe", "office-desktop.exe", "Launch Agent Office.cmd", "LICENSE", "README.md", "assets\themes\modern\theme.toml")) {
        $Full = Join-Path $UnpackDir $Rel
        if (-not (Test-Path -LiteralPath $Full)) {
            throw "Unpacked archive missing $Rel"
        }
    }

    foreach ($Bin in @("office", "office-hook", "office-desktop")) {
        $BinPath = Join-Path $UnpackDir "$Bin.exe"
        $Got = (& $BinPath --version).Trim()
        if ($LASTEXITCODE -ne 0) {
            throw "Unpacked $Bin.exe --version exited with $LASTEXITCODE"
        }
        Assert-Exact -Actual $Got -Expected "$Bin $Ver" -Label "unpacked $Bin.exe --version"
    }

    $ScoopWorkDir = Join-Path $TempRoot "scoop-serve"
    New-Item -ItemType Directory -Path $ScoopWorkDir -Force | Out-Null

    $PortFile = Join-Path $TempRoot "http.port"
    $ServerScript = Join-Path $TempRoot "serve.py"
    @"
import http.server
import os
import sys
from pathlib import Path

bundle_dir = Path(sys.argv[1]).resolve()
scoop_dir = Path(sys.argv[2]).resolve()
port_file = Path(sys.argv[3])

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/latest/office_mode.json":
            self.send_response(302)
            self.send_header("Location", "/local/office_mode.json")
            self.end_headers()
            return
        if path == "/local/office_mode.json":
            target = scoop_dir / "office_mode.json"
            if not target.is_file():
                self.send_error(404)
                return
            data = target.read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        super().do_GET()

    def translate_path(self, path):
        rel = path.split("?", 1)[0].lstrip("/")
        return str((bundle_dir / rel).resolve())

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
tmp_port = port_file.with_suffix(".tmp")
tmp_port.write_text(str(server.server_address[1]), encoding="utf-8")
os.replace(tmp_port, port_file)
server.serve_forever()
"@ | Set-Content -LiteralPath $ServerScript -Encoding UTF8

    Write-Host "==> Starting loopback HTTP server"
    $ServerProc = Start-Process -FilePath $PythonExe -ArgumentList (@($ServerScript, $BundlePath, $ScoopWorkDir, $PortFile) | ForEach-Object { '"' + $_ + '"' }) -PassThru -WindowStyle Hidden

    $Ticks = 0
    while (-not (Test-Path -LiteralPath $PortFile) -or [string]::IsNullOrWhiteSpace((Get-Content -LiteralPath $PortFile -Raw -ErrorAction SilentlyContinue))) {
        if ($ServerProc.HasExited) {
            throw "Loopback HTTP server exited prematurely with code $($ServerProc.ExitCode)"
        }
        $Ticks++
        if ($Ticks -ge 100) {
            throw "Timed out waiting for loopback HTTP server port file"
        }
        Start-Sleep -Milliseconds 100
    }
    $Port = (Get-Content -LiteralPath $PortFile -Raw).Trim()
    $BaseUrl = "http://127.0.0.1:$Port"

    Write-Host "==> Building loopback Scoop manifest"
    & $PythonExe $ScoopBuilder $ScoopTemplate $Tag $SumsPath (Join-Path $ScoopWorkDir "office_mode.json") --base-url $BaseUrl
    if ($LASTEXITCODE -ne 0) {
        throw "build_scoop_manifest.py failed with exit code $LASTEXITCODE"
    }

    foreach ($Shell in @("powershell.exe", "pwsh")) {
        $ShellCmd = Get-Command $Shell -ErrorAction Stop
        $ShellSlug = $Shell -replace '\.exe$', ''
        $InstallDir = Join-Path $TempRoot "install-$ShellSlug"

        Write-Host "==> Testing install.ps1 under $Shell"
        try {
            & $ShellCmd.Source -NoProfile -ExecutionPolicy Bypass -File $InstallPs1 -Version $Tag -BaseUrl $BaseUrl -InstallDir $InstallDir
            if ($LASTEXITCODE -ne 0) {
                throw "install.ps1 under $Shell failed with exit code $LASTEXITCODE"
            }

            foreach ($Bin in @("office", "office-hook", "office-desktop")) {
                $BinPath = Join-Path $InstallDir "$Bin.exe"
                $Got = (& $BinPath --version).Trim()
                if ($LASTEXITCODE -ne 0) {
                    throw "$Bin.exe --version under $Shell exited with $LASTEXITCODE"
                }
                Assert-Exact -Actual $Got -Expected "$Bin $Ver" -Label "$Shell installed $Bin.exe --version"
            }

            $ShimCmd = Join-Path $InstallDir "office_mode.cmd"
            $GotShim = (& cmd.exe /c "`"$ShimCmd`" --version").Trim()
            if ($LASTEXITCODE -ne 0) {
                throw "office_mode.cmd --version under $Shell exited with $LASTEXITCODE"
            }
            Assert-Exact -Actual $GotShim -Expected "office $Ver" -Label "$Shell installed office_mode.cmd --version"

            if (-not (Test-Path -LiteralPath (Join-Path $InstallDir "assets\themes\modern\theme.toml") -PathType Leaf)) {
                throw "Installed assets missing themes\modern\theme.toml under $Shell"
            }

            $DoctorOut = (& (Join-Path $InstallDir "office.exe") doctor 2>&1 | Out-String).Trim()
            if ([string]::IsNullOrWhiteSpace($DoctorOut)) {
                throw "office.exe doctor produced no output under $Shell"
            }

            Write-Host "==> Testing isolated hooks, doctor, and TCP delivery under $Shell"
            $SmokeRoot = Join-Path $TempRoot "smoke-$ShellSlug"
            $SmokeConfigDir = Join-Path $SmokeRoot "config"
            $SmokeRuntimeDir = Join-Path $SmokeRoot "runtime"
            New-Item -ItemType Directory -Path $SmokeConfigDir -Force | Out-Null
            New-Item -ItemType Directory -Path $SmokeRuntimeDir -Force | Out-Null

            $SmokeClaudeSettings = Join-Path $SmokeRoot "claude\settings.json"
            $SmokeGeminiDir = Join-Path $SmokeRoot "gemini"
            $SmokeOpencodeDir = Join-Path $SmokeRoot "opencode"
            $SmokeSocket = Join-Path $SmokeRuntimeDir "office.sock"

            $SmokeEnvNames = @(
                "OFFICE_CONFIG_DIR",
                "OFFICE_CLAUDE_SETTINGS",
                "OFFICE_GEMINI_PLUGINS",
                "OFFICE_OPENCODE_PLUGINS",
                "OFFICE_RUNTIME_DIR",
                "OFFICE_SOCKET"
            )
            $SavedSmokeEnv = @{}
            foreach ($EnvName in $SmokeEnvNames) {
                $SavedSmokeEnv[$EnvName] = [Environment]::GetEnvironmentVariable($EnvName, "Process")
            }
            $TcpListener = $null

            try {
                [Environment]::SetEnvironmentVariable("OFFICE_CONFIG_DIR", $SmokeConfigDir, "Process")
                [Environment]::SetEnvironmentVariable("OFFICE_CLAUDE_SETTINGS", $SmokeClaudeSettings, "Process")
                [Environment]::SetEnvironmentVariable("OFFICE_GEMINI_PLUGINS", $SmokeGeminiDir, "Process")
                [Environment]::SetEnvironmentVariable("OFFICE_OPENCODE_PLUGINS", $SmokeOpencodeDir, "Process")
                [Environment]::SetEnvironmentVariable("OFFICE_RUNTIME_DIR", $SmokeRuntimeDir, "Process")
                [Environment]::SetEnvironmentVariable("OFFICE_SOCKET", $SmokeSocket, "Process")

                $OfficeExe = Join-Path $InstallDir "office.exe"
                $HookExe = Join-Path $InstallDir "office-hook.exe"

                for ($Pass = 1; $Pass -le 2; $Pass++) {
                    & $OfficeExe install-hooks --claude --antigravity --opencode
                    if ($LASTEXITCODE -ne 0) {
                        throw "office.exe install-hooks (pass $Pass) under $Shell exited with $LASTEXITCODE"
                    }
                }

                $OpencodeTs = Join-Path $SmokeOpencodeDir "agent-office.ts"
                $OpencodeProto = Join-Path $SmokeOpencodeDir "agent-office-protocol.mjs"
                $AgPluginJson = Join-Path $SmokeGeminiDir "agent-office\plugin.json"
                $AgHooksJson = Join-Path $SmokeGeminiDir "agent-office\hooks.json"

                foreach ($HookFile in @($SmokeClaudeSettings, $OpencodeTs, $OpencodeProto, $AgPluginJson, $AgHooksJson)) {
                    if (-not (Test-Path -LiteralPath $HookFile -PathType Leaf)) {
                        throw "Missing installed hook file under ${Shell}: $HookFile"
                    }
                    $HookContent = [System.IO.File]::ReadAllText($HookFile, [System.Text.Encoding]::UTF8)
                    if ($HookContent.Contains('\\?\')) {
                        throw "Hook file contains verbatim prefix '\\?\' under ${Shell}: $HookFile"
                    }
                }
                $ClaudeContent = [System.IO.File]::ReadAllText($SmokeClaudeSettings, [System.Text.Encoding]::UTF8)
                if (-not $ClaudeContent.Contains("office-hook.exe")) {
                    throw "Claude settings.json missing office-hook.exe under $Shell"
                }

                $TcpListener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
                $TcpListener.Start()
                $ListenPort = ([System.Net.IPEndPoint]$TcpListener.LocalEndpoint).Port
                [System.IO.File]::WriteAllText($SmokeSocket, "127.0.0.1:$ListenPort", [System.Text.UTF8Encoding]::new($false))

                $HookOut = ('{"session_id":"ci-smoke","cwd":"C:\\work"}' | & $HookExe --source claude --hook-event SessionStart | Out-String)
                if ($LASTEXITCODE -ne 0) {
                    throw "office-hook.exe exited with $LASTEXITCODE under $Shell"
                }
                if (-not [string]::IsNullOrEmpty($HookOut)) {
                    throw "office-hook.exe produced unexpected stdout under ${Shell}: $HookOut"
                }

                $Deadline = [DateTime]::UtcNow.AddSeconds(3)
                $ReceivedLine = $null
                while ([DateTime]::UtcNow -lt $Deadline) {
                    if (-not $TcpListener.Pending()) {
                        Start-Sleep -Milliseconds 20
                        continue
                    }
                    $Client = $TcpListener.AcceptTcpClient()
                    try {
                        $Client.ReceiveTimeout = 1000
                        $Reader = [System.IO.StreamReader]::new($Client.GetStream(), [System.Text.Encoding]::UTF8)
                        $Candidate = $Reader.ReadLine()
                        if (-not [string]::IsNullOrWhiteSpace($Candidate)) {
                            $ReceivedLine = $Candidate
                            break
                        }
                    }
                    finally {
                        $Client.Close()
                    }
                }
                if ([string]::IsNullOrWhiteSpace($ReceivedLine)) {
                    throw "Timed out waiting for office-hook.exe TCP payload under $Shell"
                }

                $Msg = $ReceivedLine | ConvertFrom-Json
                Assert-Exact -Actual ([string]$Msg.source) -Expected "claude" -Label "$Shell TCP hook source"
                Assert-Exact -Actual ([string]$Msg.hook_event) -Expected "SessionStart" -Label "$Shell TCP hook_event"
                Assert-Exact -Actual ([string]$Msg.payload.session_id) -Expected "ci-smoke" -Label "$Shell TCP payload.session_id"

                $IsoDoctorOut = (& $OfficeExe doctor 2>&1 | Out-String).Trim()
                if ($LASTEXITCODE -ne 0) {
                    throw "isolated office.exe doctor exited with $LASTEXITCODE under $Shell"
                }
                if ([string]::IsNullOrWhiteSpace($IsoDoctorOut)) {
                    throw "isolated office.exe doctor produced no output under $Shell"
                }
                if (-not $IsoDoctorOut.Contains("[listening]")) {
                    throw "isolated office.exe doctor missing [listening] under ${Shell}:`n$IsoDoctorOut"
                }
                if ($IsoDoctorOut.Contains("no --version answer")) {
                    throw "isolated office.exe doctor reported 'no --version answer' under ${Shell}:`n$IsoDoctorOut"
                }
                if ($IsoDoctorOut -match '(?m)^--\s+(claude hooks|antigravity|opencode|hook in)\b.*missing' -or $IsoDoctorOut -match '(?m)^--\s+hook in\b') {
                    throw "isolated office.exe doctor reported missing or broken hook under ${Shell}:`n$IsoDoctorOut"
                }

                $TcpListener.Stop()
                $TcpListener = $null

                & $OfficeExe install-hooks --uninstall --claude --antigravity --opencode
                if ($LASTEXITCODE -ne 0) {
                    throw "office.exe install-hooks --uninstall under $Shell exited with $LASTEXITCODE"
                }
                foreach ($RemovedFile in @($OpencodeTs, $OpencodeProto, $AgPluginJson, $AgHooksJson)) {
                    if (Test-Path -LiteralPath $RemovedFile) {
                        throw "Plugin file still exists after uninstall under ${Shell}: $RemovedFile"
                    }
                }
                if (Test-Path -LiteralPath $SmokeClaudeSettings -PathType Leaf) {
                    $ClaudeAfter = [System.IO.File]::ReadAllText($SmokeClaudeSettings, [System.Text.Encoding]::UTF8)
                    if ($ClaudeAfter.Contains("office-hook.exe") -or $ClaudeAfter.Contains("OFFICE_SOURCE=")) {
                        throw "Claude settings.json still contains office hook after uninstall under $Shell"
                    }
                }
            }
            finally {
                if ($null -ne $TcpListener) {
                    try { $TcpListener.Stop() } catch {}
                }
                foreach ($EnvName in $SmokeEnvNames) {
                    [Environment]::SetEnvironmentVariable($EnvName, $SavedSmokeEnv[$EnvName], "Process")
                }
            }

            $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
            $NormInstall = $InstallDir.TrimEnd('\', '/')
            $PathHits = @($UserPath -split ";" | Where-Object { $_ -and ($_.TrimEnd('\', '/') -ieq $NormInstall) })
            if ($PathHits.Count -eq 0) {
                throw "User PATH missing $InstallDir after $Shell install"
            }
        }
        finally {
            Write-Host "==> Testing install.ps1 -Uninstall under $Shell"
            & $ShellCmd.Source -NoProfile -ExecutionPolicy Bypass -File $InstallPs1 -InstallDir $InstallDir -Uninstall
            if ($LASTEXITCODE -ne 0) {
                throw "install.ps1 -Uninstall under $Shell failed with exit code $LASTEXITCODE"
            }
            if (Test-Path -LiteralPath $InstallDir) {
                throw "InstallDir still exists after $Shell uninstall: $InstallDir"
            }
            $UserPathAfter = [Environment]::GetEnvironmentVariable("Path", "User")
            if ($UserPathAfter) {
                $NormInstall = $InstallDir.TrimEnd('\', '/')
                $Remaining = @($UserPathAfter -split ";" | Where-Object { $_ -and ($_.TrimEnd('\', '/') -ieq $NormInstall) })
                if ($Remaining.Count -gt 0) {
                    throw "User PATH still contains $InstallDir after $Shell uninstall"
                }
            }
        }
    }

    Write-Host "==> Testing Scoop manifest install and uninstall"
    $PinnedScoopSha = "fdd8f6a77e42e9650a53b0a6f033b92f263e6dc5"
    $ScoopShims = $null
    $ScoopRunner = $null

    if ($BootstrapPinnedScoop) {
        $ScoopRoot = Join-Path $TempRoot "scoop"
        $ScoopCurrent = Join-Path $ScoopRoot "apps\scoop\current"
        New-Item -ItemType Directory -Path (Split-Path -Parent $ScoopCurrent) -Force | Out-Null
        $env:SCOOP = $ScoopRoot
        & git clone https://github.com/ScoopInstaller/Scoop $ScoopCurrent
        if ($LASTEXITCODE -ne 0) {
            throw "git clone Scoop failed with exit code $LASTEXITCODE"
        }
        & git -C $ScoopCurrent checkout --detach $PinnedScoopSha
        if ($LASTEXITCODE -ne 0) {
            throw "git checkout pinned Scoop SHA failed with exit code $LASTEXITCODE"
        }
        $HeadSha = (& git -C $ScoopCurrent rev-parse HEAD).Trim()
        Assert-Exact -Actual $HeadSha -Expected $PinnedScoopSha -Label "Pinned Scoop HEAD SHA"
        $ScoopShims = Join-Path $ScoopRoot "shims"
        New-Item -ItemType Directory -Path $ScoopShims -Force | Out-Null
        $env:PATH = "$ScoopShims;$env:PATH"
        $ScoopRunner = Join-Path $ScoopCurrent "bin\scoop.ps1"
    }
    else {
        $ScoopCmd = Get-Command scoop -ErrorAction SilentlyContinue
        if (-not $ScoopCmd) {
            throw "scoop not found on PATH; pass -BootstrapPinnedScoop to bootstrap pinned Scoop in CI."
        }
        $ScoopRunner = $ScoopCmd.Source
        if ($env:SCOOP) {
            $ScoopShims = Join-Path $env:SCOOP "shims"
        }
        else {
            $ScoopShims = Join-Path $HOME "scoop\shims"
        }
    }

    # Scoop is third-party code: run it with strict mode off (this script's StrictMode would otherwise apply inside it).
    function Invoke-Scoop {
        Set-StrictMode -Off
        $global:LASTEXITCODE = 0
        & $ScoopRunner @args
    }

    try {
        Invoke-Scoop install "$BaseUrl/latest/office_mode.json"
        if ($LASTEXITCODE -ne 0) {
            throw "scoop install failed with exit code $LASTEXITCODE"
        }

        $OfficeCmd = Get-Command office -ErrorAction Stop
        $NormShims = [System.IO.Path]::GetFullPath($ScoopShims).TrimEnd('\', '/')
        $OfficeDir = [System.IO.Path]::GetFullPath((Split-Path -Parent $OfficeCmd.Source)).TrimEnd('\', '/')
        if ($OfficeDir -ine $NormShims) {
            throw "Expected 'office' command inside Scoop shims ($NormShims), got $($OfficeCmd.Source)"
        }

        Assert-Exact -Actual ((& office --version).Trim()) -Expected "office $Ver" -Label "Scoop office --version"
        Assert-Exact -Actual ((& office-hook --version).Trim()) -Expected "office-hook $Ver" -Label "Scoop office-hook --version"
        Assert-Exact -Actual ((& office-desktop --version).Trim()) -Expected "office-desktop $Ver" -Label "Scoop office-desktop --version"
        Assert-Exact -Actual ((& office_mode --version).Trim()) -Expected "office $Ver" -Label "Scoop office_mode --version"
    }
    finally {
        Invoke-Scoop uninstall office_mode
        if ($LASTEXITCODE -ne 0) {
            throw "scoop uninstall office_mode failed with exit code $LASTEXITCODE"
        }
    }

    Write-Host "PASS: Windows release verification succeeded for $Tag."
}
finally {
    $env:SCOOP = $OrigScoop
    $env:PATH = $OrigPath
    if ($ServerProc -and -not $ServerProc.HasExited) {
        Stop-Process -Id $ServerProc.Id -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $TempRoot) {
        Remove-Item -LiteralPath $TempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
