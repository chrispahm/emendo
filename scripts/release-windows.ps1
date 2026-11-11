# Builds the Emendo installer for Windows: an NSIS setup (.exe) that installs
# for the current user, without administrator rights.
#
# Usage (from a normal, non-elevated PowerShell):
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1
#
# Prerequisites: Rust (rustup; MSVC or the GNU toolchain from scoop), Node 22
# (fnm or on PATH), `npm install` done. On its first run `tauri build`
# downloads the NSIS tools from GitHub into %LOCALAPPDATA%\tauri.
#
# The installer is not signed: Windows SmartScreen warns about an unknown
# publisher until it is built with a code-signing certificate
# (bundle.windows.certificateThumbprint or signCommand in tauri.conf.json).
#
# Environment (optional):
#   EMENDO_RELEASE_DIR  build directory (default: %LOCALAPPDATA%\emendo-release;
#                       outside the checkout, which may be on a network drive,
#                       and not in %LOCALAPPDATA%\Emendo, where the app installs)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

# A terminal opened before scoop's install does not see its variables yet.
foreach ($name in "RUSTUP_HOME", "CARGO_HOME") {
    if (-not [Environment]::GetEnvironmentVariable($name, "Process")) {
        $value = [Environment]::GetEnvironmentVariable($name, "User")
        if ($value) { [Environment]::SetEnvironmentVariable($name, $value, "Process") }
    }
}
$env:Path = [Environment]::GetEnvironmentVariable("Path", "User") + ";" + $env:Path
if (Get-Command fnm -ErrorAction SilentlyContinue) {
    fnm env --shell powershell | Out-String | Invoke-Expression
    fnm use 22 | Out-Null
}
foreach ($tool in "cargo", "npx") {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool not found" }
}

# The bundler's HTTP client (ureq) fails through the institute proxy
# ("http response missing version") when it fetches the NSIS tools, while
# GitHub answers directly. Set EMENDO_KEEP_PROXY=1 where only the proxy
# reaches the internet.
if ($env:EMENDO_KEEP_PROXY -ne "1") {
    Remove-Item Env:HTTP_PROXY, Env:HTTPS_PROXY, Env:http_proxy, Env:https_proxy -ErrorAction SilentlyContinue
}

$env:CARGO_TARGET_DIR = if ($env:EMENDO_RELEASE_DIR) { $env:EMENDO_RELEASE_DIR } else { Join-Path $env:LOCALAPPDATA "emendo-release" }
$version = (Get-Content (Join-Path $root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json).version
if (git -C $root status --porcelain) {
    Write-Warning "The working tree has uncommitted changes; they go into this build."
}

# A GNU build loads WebView2Loader.dll at start (MSVC links it statically),
# and the bundler installs only emendo.exe: ship the DLL next to it, taken
# from the webview2-com-sys package the build uses.
$lock = Get-Content (Join-Path $root "src-tauri\Cargo.lock") -Raw
$webview2 = [regex]::Match($lock, 'name = "webview2-com-sys"\r?\nversion = "([^"]+)"').Groups[1].Value
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$loader = Get-ChildItem "$cargoHome\registry\src\*\webview2-com-sys-$webview2\x64\WebView2Loader.dll" -ErrorAction SilentlyContinue |
    Select-Object -First 1
if (-not $loader) { throw "WebView2Loader.dll of webview2-com-sys $webview2 not found; run 'cargo fetch' in src-tauri" }
# Resource paths must be relative to src-tauri (tauri-build drops the drive
# of an absolute one); the copy is ignored by git.
Copy-Item $loader.FullName (Join-Path $root "src-tauri\windows\WebView2Loader.dll") -Force
$config = Join-Path ([IO.Path]::GetTempPath()) "emendo-release.json"
@{ bundle = @{ resources = @{ "windows/WebView2Loader.dll" = "WebView2Loader.dll" } } } |
    ConvertTo-Json -Depth 4 | Set-Content $config -Encoding ascii

Write-Host "> Building Emendo $version (NSIS, current user) into $env:CARGO_TARGET_DIR"
Push-Location $root
try {
    npx tauri build --bundles nsis --config $config
    if ($LASTEXITCODE -ne 0) { throw "tauri build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
    Remove-Item $config -ErrorAction SilentlyContinue
}

$setup = Get-ChildItem (Join-Path $env:CARGO_TARGET_DIR "release\bundle\nsis") -Filter "Emendo_$($version)_*-setup.exe" |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $setup) { throw "No installer found under $env:CARGO_TARGET_DIR\release\bundle\nsis" }
$signature = Get-AuthenticodeSignature $setup.FullName
Write-Host ("> {0} ({1:N1} MB, signature: {2})" -f $setup.FullName, ($setup.Length / 1MB), $signature.Status)
