#Requires -Version 5.1
<#
Uninstall WeType Paste for the current user (Windows).

Default behaviour (conservative):
  1. stop the running daemon (wetype-paste stop, then taskkill)
  2. remove the HKCU Run autostart value "WeTypePaste"
  3. remove the firewall rule "WeType Paste (LAN bridge)" (failures ignored)
  4. remove the install directory from the user PATH
  5. keep the installed binaries and the state directory

  -RemoveBin  also delete the two installed executables
  -Purge      also delete known state files (identity, pairings, bridge
              tokens, logs and cached images). This cannot be undone.
              Other files and custom directories are preserved. A custom
              WETYPE_PASTE_STATE needs a WeType identity.json and identity.lock.

This file is intentionally ASCII-only for Windows PowerShell 5.1.
#>
[CmdletBinding()]
param(
    [switch]$Purge,
    [switch]$RemoveBin
)

$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\wetype-paste'
$StateDir = Join-Path $env:LOCALAPPDATA 'wetype-paste'
$CustomState = -not [string]::IsNullOrEmpty($env:WETYPE_PASTE_STATE)
if ($CustomState) {
    $StateDir = $env:WETYPE_PASTE_STATE
    if ($Purge) {
        if ($StateDir -match '(^|[\\/])\.\.([\\/]|$)') {
            throw 'Refusing to purge a state path containing ..'
        }
        $provider = $drive = $null
        $StateDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($StateDir, [ref]$provider, [ref]$drive)
        if ($provider.Name -ne 'FileSystem') { throw 'Refusing to purge a non-filesystem path' }
    }
}
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$RunValueName = 'WeTypePaste'
$FirewallRuleName = 'WeType Paste (LAN bridge)'

function Write-Info([string]$Message) { Write-Host $Message }

# Resolve-Path alone does not detect directory junctions. Check each existing
# component, including ancestors outside the application directory.
function Assert-PlainPath([string]$Path) {
    while ($Path) {
        if (Test-Path -LiteralPath $Path) {
            if ([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) {
                throw "Refusing to follow a link or junction: $Path"
            }
        }
        $parent = [IO.Directory]::GetParent($Path)
        if (-not $parent) { break }
        $Path = $parent.FullName
    }
}

function Assert-StateDirectory {
    Assert-PlainPath $StateDir
    if (-not (Test-Path -LiteralPath $StateDir)) { return }
    $dir = Get-Item -LiteralPath $StateDir -Force
    if (-not $dir.PSIsContainer -or -not $dir.Parent -or $dir.FullName -ieq $HOME) {
        throw "Refusing to purge unsafe state path: $StateDir"
    }
    foreach ($name in 'identity.json', 'identity.lock', 'bridge', 'bridge\tls', 'logs', 'cache') {
        Assert-PlainPath (Join-Path $StateDir $name)
    }
    if ($CustomState) {
        # Older releases have no marker file. Check the SDK's device code and lock.
        $identity = Join-Path $StateDir 'identity.json'
        $pattern = '"device_code"\s*:\s*"ANDUniClipboard;rese[0-9a-fA-F]{44}"'
        if (-not (Test-Path -LiteralPath $identity -PathType Leaf) -or
            -not (Test-Path -LiteralPath (Join-Path $StateDir 'identity.lock') -PathType Leaf) -or
            -not (Select-String -LiteralPath $identity -Pattern $pattern -CaseSensitive -Quiet -Encoding UTF8)) {
            throw "Cannot verify this custom WeType Paste state directory: $StateDir"
        }
    }
}

function Remove-KnownFile([string]$Path) {
    if (Test-Path -LiteralPath $Path -PathType Leaf) {
        if ([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) {
            Write-Warning "Kept link: $Path"
            return
        }
        [IO.File]::Delete($Path)
    }
}

function Remove-EmptyDirectory([string]$Path) {
    if (Test-Path -LiteralPath $Path -PathType Container) {
        # Directory.Delete without recursion fails safely on non-empty folders.
        try { [IO.Directory]::Delete($Path) } catch [IO.IOException] { }
    }
}

if ($Purge) { Assert-StateDirectory }
if ($RemoveBin) { Assert-PlainPath $InstallDir }
$installedCli = Join-Path $InstallDir 'wetype-paste.exe'

# 1. Stop the daemon. The CLI stop request is graceful; taskkill is the
#    fallback for a daemon that does not answer.
if ((Test-Path -LiteralPath $installedCli -PathType Leaf) -and
    -not ([IO.File]::GetAttributes($installedCli) -band [IO.FileAttributes]::ReparsePoint)) {
    try {
        $stopProc = Start-Process -FilePath $installedCli -ArgumentList 'stop' -WindowStyle Hidden -Wait -PassThru
        if ($stopProc.ExitCode -ne 0) {
            Write-Info 'wetype-paste stop returned a non-zero exit code (ignored).'
        }
    } catch {
        Write-Info 'wetype-paste stop could not run (ignored).'
    }
}
try {
    $taskkill = Start-Process -FilePath 'taskkill.exe' -ArgumentList '/IM', 'wetype-paste-daemon.exe', '/F' -WindowStyle Hidden -Wait -PassThru
    if ($taskkill.ExitCode -ne 0) {
        Write-Info 'No running wetype-paste-daemon.exe was found (ignored).'
    }
} catch {
    Write-Info 'taskkill could not run (ignored).'
}
Start-Sleep -Milliseconds 500

# 2. Remove the HKCU Run value.
try {
    if (Test-Path -LiteralPath $RunKey) {
        $existing = Get-ItemProperty -LiteralPath $RunKey -Name $RunValueName -ErrorAction SilentlyContinue
        if ($null -ne $existing) {
            Remove-ItemProperty -LiteralPath $RunKey -Name $RunValueName -ErrorAction Stop
            Write-Info "Removed autostart value: $RunKey\$RunValueName"
        } else {
            Write-Info 'Autostart value not present (already removed).'
        }
    }
} catch {
    Write-Warning ('Could not remove the autostart value: ' + $_.Exception.Message)
}

# 3. Remove the firewall rule (may be absent or need elevation).
try {
    $rules = Get-NetFirewallRule -DisplayName $FirewallRuleName -ErrorAction SilentlyContinue
    if ($rules) {
        $rules | Remove-NetFirewallRule -ErrorAction Stop
        Write-Info 'Removed firewall rule: WeType Paste (LAN bridge)'
    } else {
        Write-Info 'Firewall rule not present (already removed).'
    }
} catch {
    Write-Warning ('Could not remove the firewall rule: ' + $_.Exception.Message)
}

# 4. Remove the install directory from the user PATH (machine PATH untouched).
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($null -ne $userPath -and $userPath.Trim().Length -gt 0) {
    $kept = @()
    $removed = $false
    foreach ($entry in ($userPath -split ';')) {
        if ($entry.Trim().Length -eq 0) { continue }
        if ($entry.Trim().TrimEnd('\') -ieq $InstallDir.TrimEnd('\')) {
            $removed = $true
        } else {
            $kept += $entry
        }
    }
    if ($removed) {
        $newPath = $kept -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        Write-Info 'Removed the install directory from the user PATH.'
    } else {
        Write-Info 'User PATH does not contain the install directory.'
    }
}

# 5. Remove the binaries if requested; otherwise keep them.
if ($RemoveBin) {
    Assert-PlainPath $InstallDir
    Remove-KnownFile $installedCli
    Remove-KnownFile (Join-Path $InstallDir 'wetype-paste-daemon.exe')
    Remove-EmptyDirectory $InstallDir
    Write-Info "Cleaned installed binaries in: $InstallDir"
} else {
    Write-Info "Kept installed binaries in: $InstallDir (use -RemoveBin to delete them)"
}

# 6. Remove only known state files. Never remove an entire tree.
if ($Purge) {
    Assert-StateDirectory
    if (Test-Path -LiteralPath $StateDir -PathType Container) {
        $cache = Join-Path $StateDir 'cache'
        if (Test-Path -LiteralPath $cache -PathType Container) {
            foreach ($file in Get-ChildItem -LiteralPath $cache -File -Force) {
                if ($file.Name -cmatch '^[0-9]+-[0-9]+-[0-9a-fA-F]{64}\.image$') {
                    Remove-KnownFile $file.FullName
                }
            }
        }
        foreach ($name in 'bridge.json', 'bridge\phones.json', 'bridge\tls\cert.pem', 'bridge\tls\key.pem',
                          'logs\daemon.log', 'logs\daemon.log.1', 'logs\daemon.err.log', 'identity.lock', 'identity.json') {
            Remove-KnownFile (Join-Path $StateDir $name)
        }
        if (-not $CustomState) {
            foreach ($name in 'bridge\tls', 'bridge', 'logs', 'cache') {
                Remove-EmptyDirectory (Join-Path $StateDir $name)
            }
            Remove-EmptyDirectory $StateDir
        }
        Write-Info "Cleaned known state files in: $StateDir (unrelated files kept)"
    } else {
        Write-Info 'State directory not present.'
    }
} else {
    Write-Info "Kept state directory: $StateDir (use -Purge to clear device identity and pairings)"
}
