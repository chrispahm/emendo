# Do Word's text ranges follow edits? TYPES INTO THE DOCUMENT (use a copy): brings Word to the
# front, types "Emendo " and Enter at the start of the caret's paragraph, reads kept ranges of
# the neighbouring paragraphs after each step, then undoes with Ctrl+Z.
#   powershell -File scripts\uia-probe\word-follow.ps1 -Title "part of the window title"
param([Parameter(Mandatory)][string]$Title)
$dll = Join-Path $env:TEMP "emendo-uia-probe\Interop.UIAutomationClient.dll"
if (-not (Test-Path $dll)) {
    New-Item -ItemType Directory -Force (Split-Path $dll) | Out-Null
    Push-Location (Split-Path $dll); try { powershell -NoProfile -File "$PSScriptRoot\make-interop.ps1" -Out $dll | Out-Null } finally { Pop-Location }
}
$word = Get-Process WINWORD -ErrorAction Stop | Where-Object { $_.MainWindowTitle -like "*$Title*" } | Select-Object -First 1
if (-not $word) { throw "no Word window whose title contains '$Title' (only the window in front of each Word process is found)" }
Add-Type -Path $dll
Add-Type -Path "$PSScriptRoot\WordLong.cs", "$PSScriptRoot\WordFollow.cs" -ReferencedAssemblies $dll, System.Core
[void](New-Object -ComObject WScript.Shell).AppActivate($word.Id)
Start-Sleep -Milliseconds 800
[WordFollow]::Run([long]$word.MainWindowHandle)
