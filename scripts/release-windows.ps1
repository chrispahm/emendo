# Builds the Emendo installer for Windows: an NSIS setup (.exe) that installs
# for the current user, without administrator rights.
#
# Usage (from a normal, non-elevated PowerShell):
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 [-Publish]
#
# The release workflow (.github/workflows/release.yml) runs it with -Publish on
# a Windows runner after the macOS job; locally it is the same build.
#
# Prerequisites: Rust (rustup; MSVC or the GNU toolchain from scoop), Node 22
# (fnm or on PATH), `npm install` done. On its first run `tauri build`
# downloads the NSIS tools from GitHub into %LOCALAPPDATA%\tauri. -Publish also
# needs the GitHub CLI (`gh`), logged in or with GH_TOKEN set.
#
# The installer is not signed: Windows SmartScreen warns about an unknown
# publisher until it is built with a code-signing certificate
# (bundle.windows.certificateThumbprint or signCommand in tauri.conf.json).
#
# Updates: installed copies look for `latest.json` in the newest release of
# github.com/chrispahm/emendo at every start (plugins.updater in
# tauri.conf.json) and install what it names, if its signature verifies
# against the public key there. This script signs the installer with the
# private update key and writes latest.json next to it, keeping the other
# platforms (macOS) of the release's latest.json when publishing. -Publish
# then adds the installer, its signature and latest.json to the GitHub release
# v<version> (from HEAD, which must be pushed), or creates that release.
# Raise "version" in tauri.conf.json first: only a newer version is installed.
#
# Environment (optional):
#   EMENDO_RELEASE_DIR  build directory (default: %LOCALAPPDATA%\emendo-release;
#                       outside the checkout, which may be on a network drive,
#                       and not in %LOCALAPPDATA%\Emendo, where the app installs)
#   EMENDO_UPDATER_KEY  private update key (default: %USERPROFILE%\.tauri\
#                       emendo-updater.key, its password in
#                       emendo-updater.password next to it). Without it the
#                       installer is built without an update signature.
#   TAURI_SIGNING_PRIVATE_KEY, TAURI_SIGNING_PRIVATE_KEY_PASSWORD
#                       the key itself instead of the file (set in CI)
param([switch]$Publish)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

# Runs a native command whose failure is an answer (no release yet), not an
# error: Windows PowerShell turns redirected stderr into a terminating error
# under "Stop". Returns the exit code.
function Invoke-Quiet([scriptblock]$Command) {
    $ErrorActionPreference = "Continue"
    & $Command 2>&1 | Out-Null
    return $LASTEXITCODE
}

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
$tools = @("cargo", "rustc", "npx")
if ($Publish) { $tools += "gh" }
foreach ($tool in $tools) {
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

# The toolchain decides the installer's platform and whether the WebView2
# loader has to ship as a DLL.
$hostTriple = ((rustc -vV) | Where-Object { $_ -like "host: *" }) -replace "^host: ", ""
$arch = ($hostTriple -split "-")[0]
$platform = "windows-$arch"
$gnu = $hostTriple -like "*-gnu*"
Write-Host "> Toolchain $hostTriple (update platform $platform)"

$bundle = @{}
if ($gnu) {
    # A GNU build loads WebView2Loader.dll at start (MSVC links it statically),
    # and the bundler installs only emendo.exe: ship the DLL next to it, taken
    # from the webview2-com-sys package the build uses.
    $lock = Get-Content (Join-Path $root "src-tauri\Cargo.lock") -Raw
    $webview2 = [regex]::Match($lock, 'name = "webview2-com-sys"\r?\nversion = "([^"]+)"').Groups[1].Value
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
    $loaderArch = if ($arch -eq "aarch64") { "arm64" } else { "x64" }
    $loader = Get-ChildItem "$cargoHome\registry\src\*\webview2-com-sys-$webview2\$loaderArch\WebView2Loader.dll" -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if (-not $loader) { throw "WebView2Loader.dll of webview2-com-sys $webview2 not found; run 'cargo fetch' in src-tauri" }
    # Resource paths must be relative to src-tauri (tauri-build drops the drive
    # of an absolute one); the copy is ignored by git.
    Copy-Item $loader.FullName (Join-Path $root "src-tauri\windows\WebView2Loader.dll") -Force
    $bundle.resources = @{ "windows/WebView2Loader.dll" = "WebView2Loader.dll" }
}

# The update signature (.sig next to the installer) needs the private key.
$updaterKey = if ($env:EMENDO_UPDATER_KEY) { $env:EMENDO_UPDATER_KEY } else { Join-Path $env:USERPROFILE ".tauri\emendo-updater.key" }
if (-not $env:TAURI_SIGNING_PRIVATE_KEY -and (Test-Path $updaterKey)) {
    $env:TAURI_SIGNING_PRIVATE_KEY = [IO.File]::ReadAllText($updaterKey)
    $passwordFile = [IO.Path]::ChangeExtension($updaterKey, ".password")
    if (Test-Path $passwordFile) { $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [IO.File]::ReadAllText($passwordFile).Trim() }
}
if ($env:TAURI_SIGNING_PRIVATE_KEY) {
    $bundle.createUpdaterArtifacts = $true
} elseif ($Publish) {
    throw "No update key at ${updaterKey}: installed copies could not update to this release."
} else {
    Write-Warning "No update key at ${updaterKey}: the installer cannot be offered as an update."
}
$config = Join-Path ([IO.Path]::GetTempPath()) "emendo-release.json"
@{ bundle = $bundle } | ConvertTo-Json -Depth 4 | Set-Content $config -Encoding ascii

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
Write-Host ("> {0} ({1:N1} MB, code signature: {2})" -f $setup.FullName, ($setup.Length / 1MB), $signature.Status)
$assets = @($setup.FullName)

# latest.json, which installed copies read. The URL is where GitHub serves
# the installer once it is an asset of the release v<version>. When
# publishing, the platforms already in the release's latest.json (macOS, from
# release.sh) are kept, as long as it is for the same version.
$sig = "$($setup.FullName).sig"
if (Test-Path $sig) {
    $platforms = [ordered]@{}
    $notes = ""
    if ($Publish) {
        $existing = Join-Path ([IO.Path]::GetTempPath()) "emendo-latest-existing.json"
        Remove-Item $existing -ErrorAction SilentlyContinue
        $downloaded = Invoke-Quiet { gh release download "v$version" --pattern latest.json --output $existing --clobber }
        if ($downloaded -eq 0 -and (Test-Path $existing)) {
            $old = Get-Content $existing -Raw | ConvertFrom-Json
            if ($old.version -eq $version) {
                if ($old.notes) { $notes = $old.notes }
                foreach ($property in $old.platforms.PSObject.Properties) {
                    $platforms[$property.Name] = [ordered]@{ signature = $property.Value.signature; url = $property.Value.url }
                }
                Write-Host "> Keeping the release's platforms: $(@($platforms.Keys) -join ', ')"
            }
            Remove-Item $existing -ErrorAction SilentlyContinue
        }
    }
    $platforms[$platform] = [ordered]@{
        signature = [IO.File]::ReadAllText($sig).Trim()
        url       = "https://github.com/chrispahm/emendo/releases/download/v$version/$($setup.Name)"
    }
    $manifest = [ordered]@{
        version   = $version
        notes     = $notes
        pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        platforms = $platforms
    }
    $latest = Join-Path $setup.DirectoryName "latest.json"
    # Without a BOM, which JSON parsers may reject.
    [IO.File]::WriteAllText($latest, ($manifest | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
    Write-Host "> $latest ($(@($platforms.Keys) -join ', '))"
    $assets += @($sig, $latest)
}

if ($Publish) {
    $commit = (git -C $root rev-parse HEAD).Trim()
    if (-not (git -C $root branch -r --contains $commit)) { throw "HEAD ($commit) is not pushed; push it before publishing." }
    if ((Invoke-Quiet { gh release view "v$version" }) -eq 0) {
        Write-Host "> Adding the files to the release v$version"
        gh release upload "v$version" @assets --clobber
    } else {
        Write-Host "> Publishing the release v$version"
        gh release create "v$version" @assets --title "Emendo $version" --generate-notes --target $commit
    }
    if ($LASTEXITCODE -ne 0) { throw "gh failed ($LASTEXITCODE)" }
} elseif (Test-Path $sig) {
    Write-Host "> To publish: run again with -Publish, or attach $($setup.Name), its .sig and latest.json to the GitHub release v$version."
}
Write-Host "> Done: $($setup.FullName)"
