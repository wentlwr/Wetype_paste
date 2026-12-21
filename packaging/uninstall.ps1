#Requires -Version 5.1
<#
Uninstall WeType Paste for the current user (Windows).

Default behaviour (conservative):
  1. stop the running daemon (wetype-paste stop, then taskkill)
  2. remove the HKCU Run autostart value "WeTypePaste"
  3. remove the firewall rule "WeType Paste (LAN bridge)" (failures ignored)
  4. remove the install directory from the user PATH
  5. keep the installed binaries and the state directory

  -RemoveBin  also delete the install directory
              (%LOCALAPPDATA%\Programs\wetype-paste)
  -Purge      also delete the state directory (%LOCALAPPDATA%\wetype-paste):
              device identity, pairings, bridge tokens and logs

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
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$RunValueName = 'WeTypePaste'
$FirewallRuleName = 'WeType Paste (LAN bridge)'

function Write-Info([string]$Message) { Write-Host $Message }

$installedCli = Join-Path $InstallDir 'wetype-paste.exe'

# 1. Stop the daemon. The CLI stop request is graceful; taskkill is the
#    fallback for a daemon that does not answer.
if (Test-Path -LiteralPath $installedCli -PathType Leaf) {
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
    if (Test-Path -LiteralPath $InstallDir -PathType Container) {
        $expected = Join-Path $env:LOCALAPPDATA 'Programs\wetype-paste'
        $resolved = (Resolve-Path -LiteralPath $InstallDir).ProviderPath
        if ($resolved -ieq $expected) {
            Remove-Item -LiteralPath $resolved -Recurse -Force
            Write-Info "Removed install directory: $resolved"
        } else {
            Write-Warning ('Refusing to remove unexpected path: ' + $resolved)
        }
    } else {
        Write-Info 'Install directory not present.'
    }
} else {
    Write-Info "Kept installed binaries in: $InstallDir (use -RemoveBin to delete them)"
}

# 6. Remove the state directory if requested.
if ($Purge) {
    if (Test-Path -LiteralPath $StateDir -PathType Container) {
        $expected = Join-Path $env:LOCALAPPDATA 'wetype-paste'
        $resolved = (Resolve-Path -LiteralPath $StateDir).ProviderPath
        if ($resolved -ieq $expected) {
            Remove-Item -LiteralPath $resolved -Recurse -Force
            Write-Info "Removed state directory: $resolved (device identity, pairings and bridge tokens cleared)"
        } else {
            Write-Warning ('Refusing to remove unexpected path: ' + $resolved)
        }
    } else {
        Write-Info 'State directory not present.'
    }
} else {
    Write-Info "Kept state directory: $StateDir (use -Purge to clear device identity and pairings)"
}
