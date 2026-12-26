param(
    [Parameter(Mandatory)][int]$AppProcessId,
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$directory = (Resolve-Path -LiteralPath (Split-Path -Parent $OutputPath)).Path
if ((Split-Path -Leaf $directory) -notlike 'rowquill-v1-smoke-*' -or (Split-Path -Leaf $OutputPath) -ne 'acceptance.csv') {
    throw 'Choose the isolated Rowquill test CSV path.'
}
Add-Type -AssemblyName UIAutomationClient
$condition = [System.Windows.Automation.AndCondition]::new(
    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $AppProcessId),
    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, 'Export query results')
)
$root = [System.Windows.Automation.AutomationElement]::RootElement
for ($attempt = 0; $attempt -lt 40; $attempt++) {
    $dialog = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $condition)
    if ($dialog) { break }
    Start-Sleep -Milliseconds 150
}
if (!$dialog) { throw 'Could not find the CSV picker owned by the test process.' }
$inputCondition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::AutomationIdProperty, '1001')
$saveCondition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::AutomationIdProperty, '1')
$fileInput = $dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $inputCondition)
$save = $dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $saveCondition)
if (!$fileInput -or !$save) { throw 'The native file name or Save control is unavailable.' }
$fileInput.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($OutputPath)
$save.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
