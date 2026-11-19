param([long]$Hwnd, [string]$Find = "Fehlre", [string]$With = "Fehler")
# Cross-process edit of a Win32 EDIT/RichEdit through window messages (the system marshals these).
Add-Type -TypeDefinition @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class Em {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, int msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, int msg, IntPtr w, string l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, int msg, IntPtr w, StringBuilder l);
  public static string Text(IntPtr h) { int n = (int)SendMessage(h, 0x000E, IntPtr.Zero, IntPtr.Zero); var sb = new StringBuilder(n + 1); SendMessage(h, 0x000D, (IntPtr)(n + 1), sb); return sb.ToString(); }
}
"@
$h = [IntPtr]$Hwnd
$t = [Em]::Text($h); "WM_GETTEXT: len={0}" -f $t.Length
$sel = [long][Em]::SendMessage($h, 0x00B0, [IntPtr]::Zero, [IntPtr]::Zero)   # EM_GETSEL (no pointers -> packed result)
"EM_GETSEL: start={0} end={1}" -f ($sel -band 0xFFFF), (($sel -shr 16) -band 0xFFFF)
$i = $t.IndexOf($Find)
$pos = [long][Em]::SendMessage($h, 0x00D6, [IntPtr]$i, [IntPtr]::Zero)      # EM_POSFROMCHAR (client coordinates)
"EM_POSFROMCHAR({0}): x={1} y={2} (client)" -f $i, ($pos -band 0xFFFF), (($pos -shr 16) -band 0xFFFF)
[void][Em]::SendMessage($h, 0x00B1, [IntPtr]$i, [IntPtr]($i + $Find.Length)) # EM_SETSEL
[void][Em]::SendMessage($h, 0x00C2, [IntPtr]1, $With)                       # EM_REPLACESEL, undoable
$after = [Em]::Text($h)
"after EM_REPLACESEL: has '{0}'={1}, '{2}' gone={3}, canUndo={4}" -f $With, $after.Contains($With), $Find, (-not $after.Contains($Find)), [long][Em]::SendMessage($h, 0x00C6, [IntPtr]::Zero, [IntPtr]::Zero)
