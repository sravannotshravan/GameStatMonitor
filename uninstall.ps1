# Removes the startup entry and GPU preference, and stops the watcher and monitor.
$exe = Join-Path $PSScriptRoot 'app\GameStatMonitor.exe'
$lnk = Join-Path ([Environment]::GetFolderPath('Startup')) 'Game Stat Monitor.lnk'
if (Test-Path $lnk) { Remove-Item $lnk; Write-Host "Removed $lnk" }
Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'Game Stat Monitor' -ErrorAction SilentlyContinue
$key = 'HKCU:\Software\Microsoft\DirectX\UserGpuPreferences'
if (Test-Path $key) { Remove-ItemProperty -Path $key -Name $exe -ErrorAction SilentlyContinue }
Get-Process GameStatMonitor -ErrorAction SilentlyContinue | Stop-Process
Write-Host 'Game Stat Monitor uninstalled. The folder itself is left in place.'
