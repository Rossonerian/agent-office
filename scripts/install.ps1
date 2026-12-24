# Windows PowerShell installer for office_mode
# Usage:
#   irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1 | iex
# Or with parameters:
#   .\install.ps1 -Version v1.0.0
#   .\install.ps1 -Version v1.0.0 -BaseUrl http://127.0.0.1:8000
#   .\install.ps1 -Uninstall

[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$InstallDir = "$env:LOCALAPPDATA\office_mode",
    [string]$BaseUrl = "",
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$Repo = "Rossonerian/agent-office"
$Target = "x86_64-pc-windows-msvc"
$StartMenuShortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Agent Office.lnk"

function Assert-SafeInstallDir {
    param([string]$PathValue)
    if ([string]::IsNullOrWhiteSpace($PathValue)) {
        throw "InstallDir must not be empty."
    }
    $full = [System.IO.Path]::GetFullPath($PathValue).TrimEnd('\', '/')
    $root = [System.IO.Path]::GetPathRoot($full).TrimEnd('\', '/')
    if ($full -eq $root) {
        throw "Refusing to use drive root as InstallDir: $PathValue"
    }
    if ($HOME -and ($full -ieq [System.IO.Path]::GetFullPath($HOME).TrimEnd('\', '/'))) {
        throw "Refusing to use HOME as InstallDir: $PathValue"
    }
    if ($env:USERPROFILE -and ($full -ieq [System.IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\', '/'))) {
        throw "Refusing to use USERPROFILE as InstallDir: $PathValue"
    }
}

function Test-IsReparsePoint {
    param([string]$PathValue)
    if (-not (Test-Path -LiteralPath $PathValue)) {
        return $false
    }
    $item = Get-Item -LiteralPath $PathValue -Force
    return (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)
}

function Assert-NoReparsePoint {
    param(
        [string]$PathValue,
        [switch]$Recurse
    )
    if ([string]::IsNullOrWhiteSpace($PathValue)) {
        return
    }
    if (Test-IsReparsePoint $PathValue) {
        throw "Refusing reparse point/symlink at: $PathValue"
    }
    if ($Recurse -and (Test-Path -LiteralPath $PathValue -PathType Container)) {
        Get-ChildItem -LiteralPath $PathValue -Recurse -Force | ForEach-Object {
            if (($_.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Refusing reparse point/symlink inside install directory: $($_.FullName)"
            }
        }
    }
}

function Assert-ValidBaseUrl {
    param([string]$UrlValue)
    if ($UrlValue -match '[\x00-\x1F\x7F]' -or $UrlValue -match '[@?#]') {
        throw "Invalid BaseUrl: $UrlValue"
    }
    $trimmed = $UrlValue.TrimEnd('/')
    if ($trimmed -notmatch '^(https://[A-Za-z0-9.-]+(:[0-9]{1,5})?|http://(127\.0\.0\.1|localhost)(:[0-9]{1,5})?)(/[A-Za-z0-9._~/%-]*)?$') {
        throw "Invalid BaseUrl (must be https:// or loopback http://): $UrlValue"
    }
    $uri = [System.Uri]$trimmed
    if ($uri.Port -lt 1 -or $uri.Port -gt 65535) {
        throw "Invalid port in BaseUrl: $UrlValue"
    }
    return $trimmed
}

function Invoke-SafeDownload {
    param(
        [Parameter(Mandatory = $true)][string]$Uri,
        [string]$OutFile = ""
    )
    $isLoopback = $Uri -match '^http://(127\.0\.0\.1|localhost)(:|/|$)'
    if (-not $isLoopback -and $Uri -notmatch '^https://') {
        throw "Refusing non-HTTPS URI: $Uri"
    }
    $maxRedirects = if ($isLoopback) { 0 } else { 5 }
    $currentUri = $Uri
    $redirects = 0

    while ($true) {
        $req = [System.Net.HttpWebRequest]::Create($currentUri)
        $req.Method = "GET"
        $req.UserAgent = "office_mode-installer"
        $req.AllowAutoRedirect = $false
        $resp = $null
        try {
            try {
                $resp = [System.Net.HttpWebResponse]$req.GetResponse()
            }
            catch [System.Net.WebException] {
                if ($_.Exception.Response -is [System.Net.HttpWebResponse]) {
                    $resp = [System.Net.HttpWebResponse]$_.Exception.Response
                }
                else {
                    throw
                }
            }
            $code = [int]$resp.StatusCode
            if ($code -in 301, 302, 303, 307, 308) {
                $loc = $resp.Headers["Location"]
                if (-not $loc) {
                    throw "Redirect ($code) missing Location header from $currentUri"
                }
                $redirects++
                if ($redirects -gt $maxRedirects) {
                    throw "Exceeded maximum redirects ($maxRedirects) for $Uri"
                }
                $nextUri = ([System.Uri]::new([System.Uri]$currentUri, $loc)).AbsoluteUri
                if ($nextUri -notmatch '^https://') {
                    throw "Refusing non-HTTPS redirect target: $nextUri"
                }
                $currentUri = $nextUri
                continue
            }
            if ($code -lt 200 -or $code -ge 300) {
                throw "HTTP $code downloading $currentUri"
            }
            $stream = $resp.GetResponseStream()
            try {
                if (-not [string]::IsNullOrWhiteSpace($OutFile)) {
                    $fs = [System.IO.File]::Create($OutFile)
                    try {
                        $stream.CopyTo($fs)
                    }
                    finally {
                        $fs.Dispose()
                    }
                    return
                }
                else {
                    $sr = New-Object System.IO.StreamReader($stream)
                    try {
                        return $sr.ReadToEnd()
                    }
                    finally {
                        $sr.Dispose()
                    }
                }
            }
            finally {
                $stream.Dispose()
            }
        }
        finally {
            if ($resp) {
                $resp.Dispose()
            }
        }
    }
}

Assert-SafeInstallDir $InstallDir

if (-not [string]::IsNullOrWhiteSpace($BaseUrl)) {
    if ([string]::IsNullOrWhiteSpace($Version)) {
        throw "-BaseUrl requires -Version to be specified."
    }
    $BaseUrl = Assert-ValidBaseUrl $BaseUrl
}

if ($Uninstall) {
    Write-Host "Removing office_mode from $InstallDir ..."
    Assert-NoReparsePoint $InstallDir -Recurse
    Assert-NoReparsePoint $StartMenuShortcut
    if (Test-Path -LiteralPath $InstallDir) {
        Remove-Item -LiteralPath $InstallDir -Recurse -Force
    }
    if (Test-Path -LiteralPath $StartMenuShortcut) {
        Remove-Item -LiteralPath $StartMenuShortcut -Force -ErrorAction SilentlyContinue
    }
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($UserPath) {
        $NormInstallDir = $InstallDir.TrimEnd('\', '/')
        $Cleaned = ($UserPath -split ";" | Where-Object { $_ -and ($_.TrimEnd('\', '/') -ine $NormInstallDir) }) -join ";"
        if ($Cleaned -ne $UserPath) {
            [Environment]::SetEnvironmentVariable("Path", $Cleaned, "User")
            Write-Host "Removed $InstallDir from User PATH."
        }
    }
    Write-Host "Done."
    Write-Host "Agent hooks are removed with 'office install-hooks --uninstall', and 'office install-hooks --uninstall --opencode' for OpenCode, before uninstalling."
    Write-Host "If you did not do that, remove the office-hook entries from $HOME\.claude\settings.json and delete:"
    Write-Host "  $HOME\.gemini\config\plugins\agent-office"
    Write-Host "  $HOME\.config\opencode\plugins\agent-office.ts"
    Write-Host "  $HOME\.config\opencode\plugins\agent-office-protocol.mjs"
    return
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $ReleaseInfo = (Invoke-SafeDownload -Uri "https://api.github.com/repos/$Repo/releases/latest") | ConvertFrom-Json
    $Version = $ReleaseInfo.tag_name
    if ([string]::IsNullOrWhiteSpace($Version)) {
        throw "Could not determine latest release tag from GitHub."
    }
}

if ($Version -notmatch '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$') {
    throw "Invalid version tag: $Version"
}

$Archive = "office_mode-$Version-$Target.zip"
if ([string]::IsNullOrWhiteSpace($BaseUrl)) {
    $BaseUrl = "https://github.com/$Repo/releases/download/$Version"
}
$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("office_mode_" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

try {
    $ZipPath = Join-Path $TempDir $Archive
    $SumsPath = Join-Path $TempDir "SHA256SUMS.txt"

    Write-Host "Downloading $Archive ($Version)..."
    Invoke-SafeDownload -Uri "$BaseUrl/$Archive" -OutFile $ZipPath
    Invoke-SafeDownload -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath

    $MatchesFound = @()
    foreach ($Line in (Get-Content -LiteralPath $SumsPath)) {
        $Trimmed = $Line.TrimEnd("`r")
        if ($Trimmed -match "^\s*([0-9a-fA-F]{64})\s+\*?$([regex]::Escape($Archive))\s*$") {
            $MatchesFound += $Matches[1].ToUpperInvariant()
        }
    }
    if ($MatchesFound.Count -ne 1) {
        throw "Expected exactly 1 checksum entry for $Archive in SHA256SUMS.txt, found $($MatchesFound.Count)"
    }
    $ExpectedHash = $MatchesFound[0]
    $ActualHash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToUpperInvariant()
    if ($ExpectedHash -ne $ActualHash) {
        throw "SHA-256 mismatch for $Archive (expected $ExpectedHash, got $ActualHash)"
    }
    Write-Host "Checksum verified ($ActualHash)."

    $UnpackDir = Join-Path $TempDir "unpack"
    Expand-Archive -Path $ZipPath -DestinationPath $UnpackDir -Force

    Assert-NoReparsePoint $InstallDir -Recurse
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Assert-NoReparsePoint $InstallDir

    Get-ChildItem -LiteralPath $InstallDir -Force | Where-Object { $_.Name -match '^(\.stage-|\.bak-)' } | ForEach-Object {
        Assert-NoReparsePoint $_.FullName -Recurse
        Remove-Item -LiteralPath $_.FullName -Recurse -Force
    }

    $RunGuid = [System.Guid]::NewGuid().ToString("N")
    $StageDir = Join-Path $InstallDir ".stage-$RunGuid"
    $BackupDir = Join-Path $InstallDir ".bak-$RunGuid"
    New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

    try {
        Copy-Item -Path (Join-Path $UnpackDir "office.exe") -Destination (Join-Path $StageDir "office.exe") -Force
        Copy-Item -Path (Join-Path $UnpackDir "office-hook.exe") -Destination (Join-Path $StageDir "office-hook.exe") -Force
        if (Test-Path (Join-Path $UnpackDir "office-desktop.exe")) {
            Copy-Item -Path (Join-Path $UnpackDir "office-desktop.exe") -Destination (Join-Path $StageDir "office-desktop.exe") -Force
        }
        if (Test-Path (Join-Path $UnpackDir "Launch Agent Office.cmd")) {
            Copy-Item -Path (Join-Path $UnpackDir "Launch Agent Office.cmd") -Destination (Join-Path $StageDir "Launch Agent Office.cmd") -Force
        }
        Copy-Item -Path (Join-Path $UnpackDir "assets") -Destination (Join-Path $StageDir "assets") -Recurse -Force

        # Convenience alias wrapper so both `office` and `office_mode` work in PowerShell / cmd
        $Shim = "@echo off`r`n`"%~dp0office.exe`" %*`r`n"
        Set-Content -Path (Join-Path $StageDir "office_mode.cmd") -Value $Shim -Encoding Ascii

        $StagedNames = @(Get-ChildItem -LiteralPath $StageDir -Force | ForEach-Object { $_.Name })
        $MovedToBackup = @()
        $MovedToInstall = @()

        try {
            New-Item -ItemType Directory -Path $BackupDir -Force | Out-Null
            foreach ($Name in $StagedNames) {
                $DestItem = Join-Path $InstallDir $Name
                if (Test-Path -LiteralPath $DestItem) {
                    Assert-NoReparsePoint $DestItem -Recurse
                    Move-Item -LiteralPath $DestItem -Destination (Join-Path $BackupDir $Name) -Force
                    $MovedToBackup += $Name
                }
            }
            foreach ($Name in $StagedNames) {
                Move-Item -LiteralPath (Join-Path $StageDir $Name) -Destination (Join-Path $InstallDir $Name) -Force
                $MovedToInstall += $Name
            }
        }
        catch {
            foreach ($Name in $MovedToInstall) {
                $DestItem = Join-Path $InstallDir $Name
                if (Test-Path -LiteralPath $DestItem) {
                    Remove-Item -LiteralPath $DestItem -Recurse -Force -ErrorAction SilentlyContinue
                }
            }
            foreach ($Name in $MovedToBackup) {
                $BakItem = Join-Path $BackupDir $Name
                if (Test-Path -LiteralPath $BakItem) {
                    Move-Item -LiteralPath $BakItem -Destination (Join-Path $InstallDir $Name) -Force -ErrorAction SilentlyContinue
                }
            }
            throw
        }
    }
    finally {
        if (Test-Path -LiteralPath $StageDir) {
            Remove-Item -LiteralPath $StageDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path -LiteralPath $BackupDir) {
            Remove-Item -LiteralPath $BackupDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }

    $DesktopExe = Join-Path $InstallDir "office-desktop.exe"
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $Segments = @()
    if ($UserPath) {
        $Segments = @($UserPath -split ";" | Where-Object { $_ })
    }
    $NormInstallDir = $InstallDir.TrimEnd('\', '/')
    if (@($Segments | Where-Object { $_.TrimEnd('\', '/') -ieq $NormInstallDir }).Count -eq 0) {
        $NewPath = (@($Segments) + @($InstallDir)) -join ";"
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        $env:PATH = "$InstallDir;$env:PATH"
        Write-Host "Added $InstallDir to User PATH."
    }

    if ((Test-Path -LiteralPath $DesktopExe) -and [Environment]::UserInteractive) {
        try {
            Assert-NoReparsePoint $StartMenuShortcut
            $WshShell = New-Object -ComObject WScript.Shell
            $Shortcut = $WshShell.CreateShortcut($StartMenuShortcut)
            $Shortcut.TargetPath = $DesktopExe
            $Shortcut.WorkingDirectory = $InstallDir
            $Shortcut.Description = "Pixel-art desktop office for AI coding agents"
            $Shortcut.Save()
            Write-Host "Created Start Menu shortcut: $StartMenuShortcut"
        }
        catch {
            Write-Host "Note: could not create Start Menu shortcut; launch $DesktopExe directly."
        }
    }

    Write-Host ""
    Write-Host "Installed office_mode ($Version) to $InstallDir"
    Write-Host "Next steps:"
    Write-Host "  office setup           # wire Claude Code, Antigravity & optional OpenCode hooks"
    Write-Host "  office cleanup-legacy  # remove legacy/duplicate binaries (dry-run by default)"
    Write-Host "  office doctor          # check setup & bundled themes"
    Write-Host "  office desktop --demo  # preview native desktop app (or run 'office-desktop.exe' directly)"
    Write-Host "  office demo            # preview terminal office with synthetic agents"
    Write-Host "  office                 # launch live terminal office (or 'office desktop')"
}
finally {
    if (Test-Path $TempDir) {
        Remove-Item -Recurse -Force $TempDir -ErrorAction SilentlyContinue
    }
}
