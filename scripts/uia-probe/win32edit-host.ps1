# A plain Win32 EDIT control (system window class, no WinForms accessibility object).
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class Native {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern IntPtr CreateWindowEx(int ex, string cls, string text, int style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr param);
  [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr h);
}
"@
$text = "Hallo Welt " + [char]::ConvertFromUtf32(0x1F600) + " Test.`r`nZweite Zeile mit Fehlre und " + [char]0xE4 + [char]0xF6 + [char]0xFC + "."
$form = New-Object System.Windows.Forms.Form
$form.Text = "Emendo UIA probe (Win32 EDIT)"; $form.Width = 600; $form.Height = 300; $form.StartPosition = "CenterScreen"
$form.Add_Shown({
  # WS_CHILD|WS_VISIBLE|WS_BORDER|ES_MULTILINE|ES_AUTOVSCROLL|WS_VSCROLL
  $style = 0x40000000 -bor 0x10000000 -bor 0x00800000 -bor 0x0004 -bor 0x0040 -bor 0x00200000
  $h = [Native]::CreateWindowEx(0, "EDIT", $text, $style, 10, 10, 560, 220, $form.Handle, [IntPtr]::Zero, [IntPtr]::Zero, [IntPtr]::Zero)
  [void][Native]::SetFocus($h)
})
[System.Windows.Forms.Application]::Run($form)
