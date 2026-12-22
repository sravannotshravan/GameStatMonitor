# Builds target\installer\GameStatMonitor-Setup-<version>.exe. Needs Rust and Inno Setup 6
# (winget install JRSoftware.InnoSetup).
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$version = [regex]::Match((Get-Content "$root\Cargo.toml" -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found. Install it with: winget install JRSoftware.InnoSetup' }
# The compiler writes source paths into the exe; leave out the ones that name this user.
# A target folder of its own keeps ordinary builds from starting over.
$flags = "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$root=game-stat-monitor"
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
cargo build --release --locked --manifest-path "$root\Cargo.toml" --target-dir "$root\target\package"
$env:CARGO_ENCODED_RUSTFLAGS = $null
if ($LASTEXITCODE) { throw 'Build failed' }
& $iscc /Q "/DAppVersion=$version" "$PSScriptRoot\setup.iss"
if ($LASTEXITCODE) { throw 'Installer failed' }
Get-Item "$root\target\installer\GameStatMonitor-Setup-$version.exe"
