# Installs the Game Stat Monitor watcher: starts with Windows, opens the monitor on the
# second screen when a game runs. Run uninstall.ps1 to remove it.
$exe = Join-Path $PSScriptRoot 'app\GameStatMonitor.exe'
if (-not (Test-Path $exe)) { throw "Missing $exe - build first (cargo build --release) and copy it to app\" }

# 1. Startup shortcut (runs the background watcher at sign-in)
$startup = [Environment]::GetFolderPath('Startup')
$lnk = Join-Path $startup 'Game Stat Monitor.lnk'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$s.TargetPath = $exe
$s.Arguments = '--watch'
$s.WorkingDirectory = Split-Path $exe
$s.Description = 'Opens the game stats monitor on the second screen while a game runs'
$s.Save()
Write-Host "Startup shortcut: $lnk"

# 2. Ask Windows to run the monitor on the power-saving GPU so the RTX stays with the game
$key = 'HKCU:\Software\Microsoft\DirectX\UserGpuPreferences'
if (-not (Test-Path $key)) { New-Item -Path $key | Out-Null }
Set-ItemProperty -Path $key -Name $exe -Value 'GpuPreference=1;'
Write-Host 'GPU preference: power saving'

# 3. Start the watcher now (one instance only; a second start exits by itself)
Start-Process $exe -ArgumentList '--watch'
Write-Host 'Watcher running.'
