#!/usr/bin/env bash
#
# Strata Desktop Windows Sync & Build Helper
# Incrementally rsyncs desktop/ sources to a caller-supplied Windows build directory
# (preserving Windows target/, node_modules/, dist/, and .turbo/ caches), builds
# the NSIS installer or release executable on Windows, optionally installs silently,
# and launches Strata Desktop.
#

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_SRC="${ROOT_DIR}/desktop"

WIN_DIR_RAW="${STRATA_WIN_DESKTOP_DIR:-}"
SYNC_ONLY=0
NO_INSTALL=0
NO_LAUNCH=0
SKIP_PNPM_INSTALL=0
BUILD_MODE="nsis"

usage() {
    cat <<'EOF'
Usage: scripts/sync-windows-desktop.sh [OPTIONS]

Sync desktop/ to a Windows local build directory and optionally build, install,
and launch Strata Desktop on Windows.

Options:
  --win-dir <path>       Windows build directory (WSL or Windows path).
                         Falls back to STRATA_WIN_DESKTOP_DIR env var.
  --sync-only            Sync source files only without building or installing.
  --no-install           Sync and build only; skip installer/binary copy and launch.
  --no-launch            Skip launching strata-desktop.exe after install.
  --skip-pnpm-install    Skip pnpm install (use when pnpm-lock.yaml is unchanged).
  --build-mode <mode>    Build mode: nsis (default, Tauri NSIS bundle), exe
                         (Vite build + cargo build --release -p strata-desktop),
                         or check (cargo fmt/clippy/test without killing running app).
  -h, --help             Show this help message and exit.

Example:
  bash scripts/sync-windows-desktop.sh --win-dir <win-dir>
  STRATA_WIN_DESKTOP_DIR=<win-dir> bash scripts/sync-windows-desktop.sh --build-mode exe --skip-pnpm-install
EOF
}

fail() {
    echo "[!] Error: $*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case "$1" in
        --win-dir)
            [ $# -ge 2 ] || fail "--win-dir requires a path argument"
            WIN_DIR_RAW="$2"
            shift 2
            ;;
        --win-dir=*)
            WIN_DIR_RAW="${1#--win-dir=}"
            shift
            ;;
        --sync-only)
            SYNC_ONLY=1
            shift
            ;;
        --no-install)
            NO_INSTALL=1
            shift
            ;;
        --no-launch)
            NO_LAUNCH=1
            shift
            ;;
        --skip-pnpm-install)
            SKIP_PNPM_INSTALL=1
            shift
            ;;
        --build-mode)
            [ $# -ge 2 ] || fail "--build-mode requires 'nsis' or 'exe'"
            BUILD_MODE="$2"
            shift 2
            ;;
        --build-mode=*)
            BUILD_MODE="${1#--build-mode=}"
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            fail "Unknown option: $1 (use --help for usage)"
            ;;
    esac
done

[ -n "${WIN_DIR_RAW}" ] || fail "Target directory required: pass --win-dir <path> or set STRATA_WIN_DESKTOP_DIR"
case "${BUILD_MODE}" in
    nsis|exe|check) ;;
    *) fail "Invalid --build-mode '${BUILD_MODE}' (expected 'nsis', 'exe', or 'check')" ;;
esac

[ -d "${DESKTOP_SRC}" ] || fail "Missing desktop source directory: ${DESKTOP_SRC}"
command -v rsync >/dev/null 2>&1 || fail "rsync is required in WSL"

if command -v wslpath >/dev/null 2>&1; then
    if [[ "${WIN_DIR_RAW}" =~ ^[A-Za-z]:[\\/]|^\\\\ ]]; then
        WIN_DIR_WSL="$(wslpath -u "${WIN_DIR_RAW}")"
    else
        WIN_DIR_WSL="${WIN_DIR_RAW}"
    fi
else
    WIN_DIR_WSL="${WIN_DIR_RAW}"
fi

mkdir -p "${WIN_DIR_WSL}"

echo "[*] Syncing desktop/ -> ${WIN_DIR_WSL}/ (preserving target/, node_modules/, dist/, .turbo/)..."
rsync -av --delete \
    --exclude 'target/' \
    --exclude 'node_modules/' \
    --exclude 'dist/' \
    --exclude '.turbo/' \
    "${DESKTOP_SRC}/" "${WIN_DIR_WSL}/"

WEBUI_GEN_SRC="${ROOT_DIR}/webui/src/generated"
WEBUI_GEN_DST="$(dirname "${WIN_DIR_WSL}")/webui/src/generated"
if [ -d "${WEBUI_GEN_SRC}" ]; then
    mkdir -p "${WEBUI_GEN_DST}"
    echo "[*] Syncing webui/src/generated/ -> ${WEBUI_GEN_DST}/..."
    rsync -av --delete "${WEBUI_GEN_SRC}/" "${WEBUI_GEN_DST}/"
fi

if [ "${SYNC_ONLY}" -eq 1 ]; then
    echo "[+] Sync complete (--sync-only)."
    exit 0
fi

command -v wslpath >/dev/null 2>&1 || fail "wslpath is required to invoke Windows build tools"
command -v powershell.exe >/dev/null 2>&1 || fail "powershell.exe is required on WSL PATH"

WIN_DIR_WIN="$(wslpath -w "${WIN_DIR_WSL}")"
[ -n "${WIN_DIR_WIN}" ] || fail "Failed to resolve Windows path for ${WIN_DIR_WSL}"

if [ "${BUILD_MODE}" != "check" ] && command -v taskkill.exe >/dev/null 2>&1; then
    echo "[*] Ensuring no running strata-desktop.exe locks Windows build artifacts..."
    taskkill.exe /F /IM strata-desktop.exe >/dev/null 2>&1 < /dev/null || true
fi

PS_SCRIPT=$(cat <<'POWERSHELL'
$ErrorActionPreference = 'Stop'

function Invoke-Checked {
    param(
        [Parameter(Mandatory = $true)][string]$Command,
        [string[]]$Arguments = @()
    )
    Write-Host "[win] > $Command $($Arguments -join ' ')"
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "Command failed with exit code ${LASTEXITCODE}: $Command $($Arguments -join ' ')"
    }
}

function Stop-StrataDesktop {
    $procs = Get-Process -Name 'strata-desktop' -ErrorAction SilentlyContinue
    if ($procs) {
        Write-Host '[win] Terminating running strata-desktop.exe...'
        $procs | Stop-Process -Force
        Start-Sleep -Milliseconds 400
    }
}

function Resolve-InstalledExe {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'Strata Desktop\strata-desktop.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Strata Desktop\strata-desktop.exe'),
        (Join-Path $env:ProgramFiles 'Strata Desktop\strata-desktop.exe')
    )
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) {
            return $candidate
        }
    }
    return $null
}

$winDir = $env:STRATA_WIN_DIR
$buildMode = $env:STRATA_BUILD_MODE
$skipPnpm = $env:STRATA_SKIP_PNPM -eq '1'
$noInstall = $env:STRATA_NO_INSTALL -eq '1'
$noLaunch = $env:STRATA_NO_LAUNCH -eq '1'

if (-not (Test-Path -LiteralPath $winDir)) {
    throw "Windows build directory does not exist: $winDir"
}

Set-Location -LiteralPath $winDir

$shimDir = $null
$origPath = $env:PATH

try {
    if ($buildMode -eq 'check') {
        Invoke-Checked -Command 'cargo' -Arguments @('fmt', '--check')
        Invoke-Checked -Command 'cargo' -Arguments @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings')
        Invoke-Checked -Command 'cargo' -Arguments @('test', '--workspace')
        return
    }

    $nodeReady = $false
    if (Get-Command node -ErrorAction SilentlyContinue) {
        $prevPref = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & node --version *> $null
        if ($LASTEXITCODE -eq 0) { $nodeReady = $true }
        $ErrorActionPreference = $prevPref
    }
    if (-not $nodeReady) {
        $miseNodeDir = Join-Path $env:LOCALAPPDATA 'mise\installs\node'
        if (Test-Path -LiteralPath $miseNodeDir) {
            $latestNode = Get-ChildItem -LiteralPath $miseNodeDir -Directory |
                Sort-Object Name -Descending |
                Select-Object -First 1
            if ($latestNode -and (Test-Path -LiteralPath (Join-Path $latestNode.FullName 'node.exe'))) {
                $env:PATH = "$($latestNode.FullName);$env:PATH"
                Write-Host "[win] Using mise-installed Node.js $($latestNode.Name)"
            }
        }
    }

    if (-not (Get-Command pnpm -ErrorAction SilentlyContinue)) {
        if (-not (Get-Command npx -ErrorAction SilentlyContinue)) {
            throw 'Neither pnpm nor npx was found on Windows PATH.'
        }
        $pnpmVersion = '12.22.0'
        if (Test-Path -LiteralPath 'package.json') {
            $pkg = Get-Content -LiteralPath 'package.json' -Raw | ConvertFrom-Json
            if ($pkg.packageManager -match '^pnpm@(.+)$') {
                $pnpmVersion = $Matches[1]
            }
        }
        $shimDir = Join-Path $env:TEMP ("strata-pnpm-shim-" + [System.Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Force -Path $shimDir | Out-Null
        $shimCmd = "@echo off`r`nnpx --yes pnpm@$pnpmVersion %*`r`n"
        Set-Content -LiteralPath (Join-Path $shimDir 'pnpm.cmd') -Value $shimCmd -Encoding ASCII
        $env:PATH = "$shimDir;$env:PATH"
        Write-Host "[win] Using temporary npx pnpm@$pnpmVersion shim"
    }

    if ($skipPnpm) {
        if (-not (Test-Path -LiteralPath 'node_modules')) {
            throw 'node_modules is missing in Windows build directory; re-run without --skip-pnpm-install.'
        }
        Write-Host '[win] Skipping pnpm install (--skip-pnpm-install)'
    } else {
        Invoke-Checked -Command 'pnpm' -Arguments @('install', '--frozen-lockfile')
    }

    Stop-StrataDesktop

    if ($buildMode -eq 'nsis') {
        Invoke-Checked -Command 'pnpm' -Arguments @('dlx', '@tauri-apps/cli@~2.11.0', 'build')
        $nsisDir = Join-Path $winDir 'target\release\bundle\nsis'
        if (-not (Test-Path -LiteralPath $nsisDir)) {
            throw "NSIS bundle directory not found: $nsisDir"
        }
        $installer = Get-ChildItem -LiteralPath $nsisDir -Filter '*.exe' |
            Where-Object { $_.Name -notlike '*uninstall*' } |
            Sort-Object LastWriteTime -Descending |
            Select-Object -First 1
        if (-not $installer) {
            throw "No NSIS installer found in $nsisDir"
        }
        Write-Host "[win] Built NSIS installer: $($installer.FullName)"

        if (-not $noInstall) {
            Stop-StrataDesktop
            Write-Host "[win] Installing silently (/S): $($installer.Name)"
            $proc = Start-Process -FilePath $installer.FullName -ArgumentList '/S' -Wait -PassThru
            if ($proc.ExitCode -ne 0) {
                throw "NSIS installer failed with exit code $($proc.ExitCode)"
            }
        }
    } else {
        Invoke-Checked -Command 'pnpm' -Arguments @('build')
        Invoke-Checked -Command 'cargo' -Arguments @('build', '--release', '-p', 'strata-desktop')
        $builtExe = Join-Path $winDir 'target\release\strata-desktop.exe'
        if (-not (Test-Path -LiteralPath $builtExe)) {
            throw "Built executable not found: $builtExe"
        }
        Write-Host "[win] Built release executable: $builtExe"

        if (-not $noInstall) {
            Stop-StrataDesktop
            $existingExe = Resolve-InstalledExe
            $installDir = if ($existingExe) {
                Split-Path -Parent $existingExe
            } else {
                Join-Path $env:LOCALAPPDATA 'Strata Desktop'
            }
            New-Item -ItemType Directory -Force -Path $installDir | Out-Null
            $destExe = Join-Path $installDir 'strata-desktop.exe'
            Copy-Item -LiteralPath $builtExe -Destination $destExe -Force
            Write-Host "[win] Updated installed executable: $destExe"
        }
    }

    if (-not $noInstall -and -not $noLaunch) {
        $installedExe = Resolve-InstalledExe
        if (-not $installedExe) {
            throw 'Installed strata-desktop.exe not found after install.'
        }
        Write-Host "[win] Launching $installedExe"
        Start-Process -FilePath $installedExe
    }
} finally {
    $env:PATH = $origPath
    if ($shimDir -and (Test-Path -LiteralPath $shimDir)) {
        Remove-Item -LiteralPath $shimDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
POWERSHELL
)

echo "[*] Running Windows build (mode=${BUILD_MODE}, no_install=${NO_INSTALL}, no_launch=${NO_LAUNCH})..."
STRATA_WIN_DIR="${WIN_DIR_WIN}" \
STRATA_BUILD_MODE="${BUILD_MODE}" \
STRATA_SKIP_PNPM="${SKIP_PNPM_INSTALL}" \
STRATA_NO_INSTALL="${NO_INSTALL}" \
STRATA_NO_LAUNCH="${NO_LAUNCH}" \
WSLENV="STRATA_WIN_DIR:STRATA_BUILD_MODE:STRATA_SKIP_PNPM:STRATA_NO_INSTALL:STRATA_NO_LAUNCH" \
powershell.exe -NoLogo -NoProfile -NonInteractive -Command "${PS_SCRIPT}" < /dev/null

echo "[+] Windows desktop workflow complete."
