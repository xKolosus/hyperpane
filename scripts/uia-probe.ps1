# Reads a Hyperpane window through UI Automation, the API screen readers use (Narrator, NVDA,
# JAWS), and drives it through UIA patterns: never the real mouse or keyboard.
#
#   powershell -ExecutionPolicy Bypass -File scripts\uia-probe.ps1 [-Exe path] [-Out out\uia-probe.json]
#
# Starts the settings sample, prints the control tree as UIA sees it, then:
#   - toggles the "Desktop" switch (TogglePattern) and reads its state back;
#   - sets the "Name" field (ValuePattern) and reads it back;
#   - picks the "Teal" swatch (SelectionItemPattern) and reads it back;
#   - invokes "Reset to defaults" (InvokePattern) and checks that a dialog appears;
#   - checks the private memory before and after a client asked for the tree.
param(
    [string]$Exe = "target\release\examples\hyperpane-settings.exe",
    [string]$Out = "out\uia-probe.json"
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]

$p = Start-Process -FilePath $Exe -PassThru
$deadline = (Get-Date).AddSeconds(10)
while ($p.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 50; $p.Refresh() }
Start-Sleep -Milliseconds 400
$p.Refresh()
$memBefore = $p.PrivateMemorySize64

$sw = [Diagnostics.Stopwatch]::StartNew()
$win = $A::FromHandle($p.MainWindowHandle)
$all = $win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
$firstReadMs = $sw.Elapsed.TotalMilliseconds

function Show($el, $depth) {
    $c = $el.Current
    $v = ""
    try { $vp = $el.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern); $v = " value=`"" + $vp.Current.Value + "`"" } catch {}
    Write-Output ("{0}{1} `"{2}`"{3}" -f ("  " * $depth), $c.ControlType.ProgrammaticName.Replace("ControlType.", ""), $c.Name, $v)
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $k = $walker.GetFirstChild($el)
    while ($k -ne $null) { Show $k ($depth + 1); $k = $walker.GetNextSibling($k) }
}
$tree = Show $win 0
$tree | ForEach-Object { Write-Host $_ }

function Find($name, $type) {
    $cond = New-Object System.Windows.Automation.AndCondition(
        (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $name)),
        (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $type)))
    $win.FindFirst($TS::Descendants, $cond)
}
$CT = [System.Windows.Automation.ControlType]

# Toggle the Desktop switch.
$desk = Find "Desktop" $CT::Button
if ($desk -eq $null) { $desk = Find "Desktop" $CT::CheckBox }
$tp = $desk.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
$before = $tp.Current.ToggleState
$tp.Toggle()
Start-Sleep -Milliseconds 300
$after = $tp.Current.ToggleState

# Set the Name field.
$name = Find "Name" $CT::Edit
$vp = $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
$vp.SetValue("Robin Doe")
Start-Sleep -Milliseconds 300
$nameAfter = $vp.Current.Value

# Read it through TextPattern: the whole text, the first word, the caret.
$text = $name.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
$docText = $text.DocumentRange.GetText(-1)
$word = $text.DocumentRange.Clone()
$word.ExpandToEnclosingUnit([System.Windows.Automation.Text.TextUnit]::Word)
$firstWord = $word.GetText(-1)
$sel = $text.GetSelection()
$caretRanges = $sel.Length

# Pick the Teal swatch.
$teal = Find "Teal" $CT::RadioButton
$sp = $teal.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
$sp.Select()
Start-Sleep -Milliseconds 400
$win = $A::FromHandle($p.MainWindowHandle)
$teal = Find "Teal" $CT::RadioButton
$tealSelected = $teal.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected

# Invoke Reset to defaults: the dialog opens.
$reset = Find "Reset to defaults" $CT::Button
$reset.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
Start-Sleep -Milliseconds 300
$dialog = $win.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $CT::Window)))
$dialogName = if ($dialog -ne $null) { $dialog.Current.Name } else { "" }

$p.Refresh()
$memAfter = $p.PrivateMemorySize64
$p.Kill()

$result = [ordered]@{
    elements = $all.Count
    first_read_ms = [math]::Round($firstReadMs, 1)
    toggle_before = "$before"; toggle_after = "$after"
    name_after = $nameAfter
    text_pattern_text = $docText
    text_pattern_first_word = $firstWord
    text_pattern_selection_ranges = $caretRanges
    teal_selected = $tealSelected
    dialog = $dialogName
    private_mb_before = [math]::Round($memBefore / 1MB, 2)
    private_mb_after = [math]::Round($memAfter / 1MB, 2)
}
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
($result | ConvertTo-Json -Compress) | Out-File -Encoding utf8 $Out
$result | ConvertTo-Json
