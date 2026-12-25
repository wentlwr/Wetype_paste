# The installers change HKCU and the user PATH. Only test on disposable runners.
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Requires a GitHub-hosted Windows runner' }
$root = Join-Path $env:RUNNER_TEMP ([guid]::NewGuid().ToString())
$env:LOCALAPPDATA = $root
$env:WETYPE_PASTE_STATE = Join-Path $root 'state'
$installed = Join-Path $root 'Programs\wetype-paste'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
New-Item -ItemType Directory -Path $env:WETYPE_PASTE_STATE -Force | Out-Null
foreach ($name in 'wetype-paste.exe', 'wetype-paste-daemon.exe') {
    Copy-Item "$env:SystemRoot\System32\where.exe" (Join-Path $root $name)
}
Set-Content "$env:WETYPE_PASTE_STATE\unrelated" 'keep'
Set-Content "$env:WETYPE_PASTE_STATE\identity.json" ('{"device_code":"ANDUniClipboard;rese' + ('1' * 44) + '"}')
New-Item -ItemType File "$env:WETYPE_PASTE_STATE\identity.lock" | Out-Null
& ./packaging/install.ps1 -BinDir $root -NoStart -SkipFirewall
if (!(Test-Path "$installed\wetype-paste.exe")) { throw 'Missing CLI' }
if ((Get-ItemPropertyValue $runKey WeTypePaste) -ne ('"' + $installed + '\wetype-paste-daemon.exe"')) {
    throw 'Bad autostart command'
}
& ./packaging/uninstall.ps1
if (Get-ItemProperty $runKey -Name WeTypePaste -ErrorAction SilentlyContinue) { throw 'Autostart left installed' }
if (!(Test-Path "$installed\wetype-paste.exe") -or !(Test-Path "$env:WETYPE_PASTE_STATE\identity.json")) {
    throw 'Default uninstall removed the CLI or identity'
}
& ./packaging/uninstall.ps1 -RemoveBin -Purge
if ((Test-Path $installed) -or (Test-Path "$env:WETYPE_PASTE_STATE\identity.json")) { throw 'Cleanup failed' }
if (!(Test-Path "$env:WETYPE_PASTE_STATE\unrelated")) { throw 'Removed unrelated data' }
if ([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' -contains $installed) {
    throw 'Install directory still on PATH'
}
