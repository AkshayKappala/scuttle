# Launch Scuttle with Dioxus 0.7 live RSX + CSS hot-reload.
# Usage:
#   .\dev.ps1              # Standard live RSX + CSS hot-reload (recommended on Windows)
#   .\dev.ps1 -HotPatch    # Experimental Subsecond Rust hot-patching (uses short target dir to stay under Windows 32KB CLI limit)
param(
    [switch]$HotPatch
)

$ErrorActionPreference = "Stop"

if (-not (Get-Command dx -ErrorAction SilentlyContinue)) {
    Write-Host "dioxus-cli (dx) is not installed." -ForegroundColor Yellow
    Write-Host "Install it with:" -ForegroundColor Cyan
    Write-Host "  cargo install dioxus-cli --version 0.7.10 --locked" -ForegroundColor White
    exit 1
}

$dxArgs = "serve --desktop"
if ($HotPatch) {
    $dxArgs = "serve --desktop --hot-patch"
    # Workaround for dioxus-cli 0.7.10 + Cargo 1.100 on Windows:
    # Long target paths push the rustc command line past Windows' 32,767-char limit,
    # causing Cargo to use an @response file that dioxus-cli's rustcwrapper doesn't expand.
    if (-not $env:CARGO_TARGET_DIR) {
        $env:CARGO_TARGET_DIR = "C:\t\ml"
        Write-Host "Using short CARGO_TARGET_DIR=$($env:CARGO_TARGET_DIR) so --hot-patch stays under Windows' 32KB command-line limit." -ForegroundColor DarkGray
    }
}

# Ensure MSVC link.exe is on PATH if running from a regular PowerShell window.
if (-not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
    $vcvarsCandidates = @(
        "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
        "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat",
        "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"
    )
    $vcvars = $vcvarsCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($vcvars) {
        Write-Host "Loading MSVC environment from $vcvars..." -ForegroundColor DarkGray
        cmd /c "`"$vcvars`" >nul && dx $dxArgs"
        exit $LASTEXITCODE
    }
}

Invoke-Expression "dx $dxArgs"
