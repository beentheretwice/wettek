param([string]$ButtonName, [int]$Occurrence = 0)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, "wettek")
$win = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $cond)
if (-not $win) { Write-Error "wettek window not found"; exit 1 }
$btnCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
$buttons = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $btnCond)
$matches = @()
foreach ($b in $buttons) { if ($b.Current.Name -eq $ButtonName) { $matches += $b } }
if ($matches.Count -le $Occurrence) {
    Write-Error "button '$ButtonName' occurrence $Occurrence not found; buttons present: $(($buttons | ForEach-Object { $_.Current.Name }) -join ', ')"
    exit 1
}
$invoke = $matches[$Occurrence].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
$invoke.Invoke()
Write-Output "invoked '$ButtonName' ($($matches.Count) match(es))"
