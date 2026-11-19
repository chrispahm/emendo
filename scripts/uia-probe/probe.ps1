# UI Automation probe: what does the focused field (or a field in -ProcessId) expose?
#   powershell -File scripts\uia-probe\probe.ps1                       # focused element, read-only
#   powershell -File scripts\uia-probe\probe.ps1 -ProcessId 1234 -Expect "Hallo" -Focus
#   ... -Select -Replace   selects -Word and types "Fehler" over it (changes the field!)
#   ... -Expect aid=ce     picks the element with AutomationId "ce"
#   ... -TreeDepth 3       dumps the raw-view subtree
param([int]$ProcessId = 0, [string]$Expect = "", [string]$Word = "Fehlre", [switch]$Focus, [switch]$Select, [switch]$Replace, [int]$TreeDepth = 0)
$dll = Join-Path $env:TEMP "emendo-uia-probe\Interop.UIAutomationClient.dll"
if (-not (Test-Path $dll)) {
    New-Item -ItemType Directory -Force (Split-Path $dll) | Out-Null
    Push-Location (Split-Path $dll); try { powershell -NoProfile -File "$PSScriptRoot\make-interop.ps1" -Out $dll | Out-Null } finally { Pop-Location }
}
Add-Type -Path $dll
Add-Type -Path "$PSScriptRoot\Probe.cs" -ReferencedAssemblies $dll
[Probe]::Run($ProcessId, $Expect, $Word, $Focus.IsPresent, $Select.IsPresent, $Replace.IsPresent, $TreeDepth)
