param([string]$Out = "$PSScriptRoot\Interop.UIAutomationClient.dll")
# tlbimp without the SDK: convert UIAutomationCore.dll's type library with TypeLibConverter.
Add-Type -TypeDefinition @"
using System;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
public class TlbSink : ITypeLibImporterNotifySink {
    public void ReportEvent(ImporterEventKind k, int c, string m) { }
    public Assembly ResolveRef(object t) { return null; }
}
public static class Tlb {
    [DllImport("oleaut32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    public static extern void LoadTypeLibEx(string file, int kind, out ITypeLib lib);
}
"@
$lib = $null
[Tlb]::LoadTypeLibEx("$env:windir\System32\UIAutomationCore.dll", 2, [ref]$lib)
$conv = New-Object System.Runtime.InteropServices.TypeLibConverter
$asm = $conv.ConvertTypeLibToAssembly($lib, $Out, [System.Runtime.InteropServices.TypeLibImporterFlags]::None, (New-Object TlbSink), $null, $null, "UIAutomationClient", $null)
$asm.Save([IO.Path]::GetFileName($Out))
Move-Item -Force ([IO.Path]::GetFileName($Out)) $Out -ErrorAction SilentlyContinue
"wrote $Out"
