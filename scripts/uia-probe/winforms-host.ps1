param([string]$Kind = "TextBox")
Add-Type -AssemblyName System.Windows.Forms
$text = "Hallo Welt " + [char]::ConvertFromUtf32(0x1F600) + " Test.`r`nZweite Zeile mit Fehlre und " + [char]0xE4 + [char]0xF6 + [char]0xFC + "."
$form = New-Object System.Windows.Forms.Form
$form.Text = "Emendo UIA probe ($Kind)"; $form.Width = 600; $form.Height = 300; $form.StartPosition = "CenterScreen"
if ($Kind -eq "RichTextBox") { $box = New-Object System.Windows.Forms.RichTextBox } else { $box = New-Object System.Windows.Forms.TextBox; $box.Multiline = $true }
$box.Dock = "Fill"; $box.Font = New-Object System.Drawing.Font("Segoe UI", 14); $box.Text = $text
$form.Controls.Add($box)
$form.Add_Shown({ $box.Focus(); $box.SelectionStart = 5; $box.SelectionLength = 0 })
[System.Windows.Forms.Application]::Run($form)
