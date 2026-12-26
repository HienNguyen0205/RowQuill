param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$FixtureUrl,
    [Parameter(Mandatory)][string]$FixtureCa,
    [ValidateRange(1, 100)][int]$Iterations = 20,
    [ValidateSet(2, 3)][int]$WorkspaceSchema = 2,
    [switch]$FreshWebViewProfile,
    [switch]$DisposableWorkspace
)

$ErrorActionPreference = 'Stop'
if (-not $DisposableWorkspace) {
    throw 'Run the benchmark on a disposable Windows test host, then pass -DisposableWorkspace.'
}
$rowquillExecutable = (Resolve-Path -LiteralPath $Executable).Path
$rowquillComputer = Get-CimInstance Win32_ComputerSystem
$rowquillWindows = Get-CimInstance Win32_OperatingSystem
$rowquillCpu = Get-CimInstance Win32_Processor
[ordered]@{
    windows = $rowquillWindows.Caption
    build = $rowquillWindows.BuildNumber
    processor = @($rowquillCpu | ForEach-Object { $_.Name })
    physicalCores = ($rowquillCpu | Measure-Object -Property NumberOfCores -Sum).Sum
    memoryBytes = $rowquillComputer.TotalPhysicalMemory
    executable = $rowquillExecutable
    iterations = $Iterations
} | ConvertTo-Json -Compress

$profileMode = if ($FreshWebViewProfile) { 'fresh' } else { 'persistent' }
& node (Join-Path $PSScriptRoot 'bench-windows.mjs') $rowquillExecutable $FixtureUrl (Resolve-Path -LiteralPath $FixtureCa).Path $Iterations $profileMode $WorkspaceSchema
exit $LASTEXITCODE
