#Requires -Version 5.1
<#
Install or upgrade WeType Paste for the current user (Windows).

  - copies wetype-paste.exe and wetype-paste-daemon.exe to
    %LOCALAPPDATA%\Programs\wetype-paste
  - registers HKCU Run value "WeTypePaste" to start the daemon at logon
  - appends the install directory to the user PATH (never the machine PATH)
  - optionally adds an inbound firewall rule for TCP 17321 (Private profile)
  - starts the daemon hidden unless -NoStart is given

-NoStart skips only the immediate launch. Logon autostart is still registered.
For a one-off run without autostart, skip installation and run
.\wetype-paste.exe run directly from the extracted archive.

Self-contained: no admin rights required (the firewall step is skipped with a
warning when it fails). Re-running upgrades in place and never touches the
state directory %LOCALAPPDATA%\wetype-paste (identity, pairings, logs).
This file is intentionally ASCII-only for Windows PowerShell 5.1.
#>
[CmdletBinding()]
param(
    [string]$BinDir = "",
    [switch]$NoStart,
    [switch]$SkipFirewall
)

$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\wetype-paste'
$StateDir = Join-Path $env:LOCALAPPDATA 'wetype-paste'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$RunValueName = 'WeTypePaste'
$FirewallRuleName = 'WeType Paste (LAN bridge)'
$FirewallPort = 17321

function Write-Info([string]$Message) { Write-Host $Message }

function Resolve-BinDir {
    param([string]$Requested, [string]$ScriptRoot)

    $candidates = New-Object System.Collections.ArrayList
    if ($Requested -and $Requested.Trim().Length -gt 0) {
        [void]$candidates.Add($Requested)
    }
    if ($ScriptRoot) {
        [void]$candidates.Add($ScriptRoot)
        [void]$candidates.Add((Join-Path $ScriptRoot '..\target\release'))
    }
    foreach ($c in $candidates) {
        if (-not (Test-Path -LiteralPath $c -PathType Container)) { continue }
        $resolved = (Resolve-Path -LiteralPath $c).ProviderPath
        $cli = Join-Path $resolved 'wetype-paste.exe'
        $daemon = Join-Path $resolved 'wetype-paste-daemon.exe'
        if ((Test-Path -LiteralPath $cli -PathType Leaf) -and (Test-Path -LiteralPath $daemon -PathType Leaf)) {
            return $resolved
        }
    }
    return $null
}

$sourceDir = Resolve-BinDir -Requested $BinDir -ScriptRoot $PSScriptRoot
if (-not $sourceDir) {
    Write-Host 'ERROR: wetype-paste.exe and wetype-paste-daemon.exe were not found.' -ForegroundColor Red
    Write-Host 'Pass -BinDir DIR, or build first: cargo build --release --locked (or packaging\install.ps1 from a release zip).'
    exit 1
}

Write-Info "Source binaries: $sourceDir"

# Create the install directory up front (also validates that it is writable).
if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}
$InstallDir = (Resolve-Path -LiteralPath $InstallDir).ProviderPath

# Stop the previous instance before replacing its files. Failures are ignored:
# the old daemon may not be running, or the CLI may not be installed yet.
$installedCli = Join-Path $InstallDir 'wetype-paste.exe'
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

Copy-Item -LiteralPath (Join-Path $sourceDir 'wetype-paste.exe') -Destination $installedCli -Force
Copy-Item -LiteralPath (Join-Path $sourceDir 'wetype-paste-daemon.exe') -Destination (Join-Path $InstallDir 'wetype-paste-daemon.exe') -Force
Write-Info "Installed binaries: $InstallDir"

# HKCU Run: start the daemon (hidden by windows_subsystem) at logon.
$RunCommand = '"' + (Join-Path $InstallDir 'wetype-paste-daemon.exe') + '"'
if (-not (Test-Path -LiteralPath $RunKey -PathType Container)) {
    New-Item -Path $RunKey -Force | Out-Null
}
Set-ItemProperty -LiteralPath $RunKey -Name $RunValueName -Value $RunCommand
Write-Info "Autostart registered: $RunKey\$RunValueName"

# User PATH: append the install directory once (leave machine PATH alone).
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($null -eq $userPath) { $userPath = '' }
$entries = @($userPath -split ';' | Where-Object { $_ -and $_.Trim().Length -gt 0 })
$alreadyInPath = $false
foreach ($e in $entries) {
    $trimmed = $e.Trim().TrimEnd('\')
    if ($trimmed -ieq $InstallDir.TrimEnd('\')) {
        $alreadyInPath = $true
        break
    }
}
if ($alreadyInPath) {
    Write-Info 'User PATH already contains the install directory.'
} else {
    $newPath = if ($entries.Count -gt 0) { ($entries -join ';') + ';' + $InstallDir } else { $InstallDir }
    [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    Write-Info 'Added the install directory to the user PATH (new terminals will see it).'
}

# Firewall: allow the LAN phone bridge on private networks (needs elevation).
if (-not $SkipFirewall) {
    try {
        $existing = Get-NetFirewallRule -DisplayName $FirewallRuleName -ErrorAction SilentlyContinue
        if ($existing) {
            $existing | Remove-NetFirewallRule -ErrorAction Stop
        }
        New-NetFirewallRule -DisplayName $FirewallRuleName -Direction Inbound -Protocol TCP -LocalPort $FirewallPort -Profile Private -Action Allow -ErrorAction Stop | Out-Null
        Write-Info "Firewall rule added: TCP $FirewallPort inbound on the Private profile."
    } catch {
        Write-Warning ('Could not add the firewall rule "{0}" for TCP {1}: {2}' -f $FirewallRuleName, $FirewallPort, $_.Exception.Message)
        Write-Warning 'The phone bridge will only work if HTTP/HTTPS traffic to port 17321 on this PC is allowed (private network).'
    }
} else {
    Write-Info 'Skipped the firewall rule (-SkipFirewall).'
}

# Start the daemon hidden unless asked not to.
$daemonExe = Join-Path $InstallDir 'wetype-paste-daemon.exe'
if (-not $NoStart) {
    Start-Process -FilePath $daemonExe -WindowStyle Hidden
    Start-Sleep -Milliseconds 500
    Write-Info 'Daemon started.'
} else {
    Write-Info 'Daemon not started now (-NoStart). It will start at next logon.'
}

Write-Info ''
Write-Info "Installed: $installedCli"
$userPathAfter = [Environment]::GetEnvironmentVariable('Path', 'User')
$onPath = $false
if ($userPathAfter) {
    foreach ($e in @($userPathAfter -split ';')) {
        if ($e.Trim().TrimEnd('\') -ieq $InstallDir.TrimEnd('\')) { $onPath = $true; break }
    }
}
if ($onPath) {
    Write-Info 'Next steps (open a NEW terminal so PATH includes the install directory):'
    Write-Info '  Pair (mode A, show code):  wetype-paste code'
    Write-Info '  Pair (mode A, enter code): wetype-paste pair CODE'
} else {
    Write-Info 'Next steps:'
    Write-Info ('  Pair (mode A, show code):  "{0}" code' -f $installedCli)
    Write-Info ('  Pair (mode A, enter code): "{0}" pair CODE' -f $installedCli)
}
Write-Info '  Phone page (mode B):        wetype-paste phone'
Write-Info '  Status:                     wetype-paste status'
Write-Info "  Daemon log:                 $(Join-Path $StateDir 'logs\daemon.log')"
Write-Info '  Note: the daemon must be running before wetype-paste commands can reach it.'
Write-Info '  The Windows Firewall may prompt the first time the phone bridge listens on TCP 17321; allow it on private networks.'
