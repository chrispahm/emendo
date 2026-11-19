# Read-only checks on a long Word document: the 65,000-unit GetText cap, paragraph walk,
# pages, hit testing, and multi-paragraph reads that come out shorter than their paragraphs.
#   powershell -File scripts\uia-probe\word-long.ps1 -Title "part of the window title"
param([Parameter(Mandatory)][string]$Title)
$dll = Join-Path $env:TEMP "emendo-uia-probe\Interop.UIAutomationClient.dll"
if (-not (Test-Path $dll)) {
    New-Item -ItemType Directory -Force (Split-Path $dll) | Out-Null
    Push-Location (Split-Path $dll); try { powershell -NoProfile -File "$PSScriptRoot\make-interop.ps1" -Out $dll | Out-Null } finally { Pop-Location }
}
$word = Get-Process WINWORD -ErrorAction Stop | Where-Object { $_.MainWindowTitle -like "*$Title*" } | Select-Object -First 1
if (-not $word) { throw "no Word window whose title contains '$Title' (only the window in front of each Word process is found)" }
Add-Type -Path $dll
Add-Type -Path "$PSScriptRoot\WordLong.cs", "$PSScriptRoot\WordCuts.cs" -ReferencedAssemblies $dll, System.Core
[LongDoc2]::Run([long]$word.MainWindowHandle)
[LongDoc4]::Run([long]$word.MainWindowHandle)
