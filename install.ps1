# Installs the Game Stat Monitor watcher: starts with Windows, opens the monitor on the
# second screen when a game runs. Run uninstall.ps1 to remove it.
$exe = Join-Path $PSScriptRoot 'app\GameStatMonitor.exe'
if (-not (Test-Path $exe)) { throw "Missing $exe - build first (cargo build --release) and copy it to app\" }

# 1. Start the background watcher now and at every sign-in
(Start-Process $exe -ArgumentList '--autostart', 'on' -PassThru).WaitForExit() # -Wait would also wait for the watcher
Write-Host 'Watcher running; it starts with Windows.'

# 2. Ask Windows to run the monitor on the power-saving GPU so the RTX stays with the game
$key = 'HKCU:\Software\Microsoft\DirectX\UserGpuPreferences'
if (-not (Test-Path $key)) { New-Item -Path $key | Out-Null }
Set-ItemProperty -Path $key -Name $exe -Value 'GpuPreference=1;'
Write-Host 'GPU preference: power saving'
