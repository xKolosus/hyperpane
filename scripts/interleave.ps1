# Runs two builds of a benchmark alternately (A, B, A, B, ...), so both see the same machine
# in the same minute: the way before/after rows are taken (docs/measurements.md). Waits while
# cargo or rustc run (another session's build would skew both), prints the CPU load before
# each run, and kills a run that outlives -TimeoutSec. Both builds append to the same file,
# so their rows interleave there too; `--label` is added unless -NoLabel (demos that take no
# label ignore it anyway).
#   powershell -ExecutionPolicy Bypass -File scripts\interleave.ps1 `
#       -A target\before\hyperpane-bench.exe -B target\release\examples\hyperpane-bench.exe `
#       -RunArgs "--out","out\bench-memory.jsonl" -Pairs 5 -LabelA "before" -LabelB "after"
# Environment for one side only: -EnvA @{HYPERPANE_THREADS="1"} (-EnvB likewise).
# -StderrDir DIR keeps each run's stderr (a trace: HYPERPANE_TRACE) in DIR\NNN-label.txt,
# numbered in the order run, so a slow row can be matched with its trace.
# -BusyA / -BusyB keep one core spinning at idle priority (another process) during that
# side's runs: on a balanced power plan the cores then stay at full clock between frames,
# which is how the keystroke's two speeds were told apart (docs/wiki/cpu-and-gpu.md).
# -BusyCount N -BusyPriority Normal: N spinners that compete for the cores instead (a slow
# first frame made on purpose).
param(
    [Parameter(Mandatory = $true)][string]$A,
    [Parameter(Mandatory = $true)][string]$B,
    [string[]]$RunArgs = @(),
    [int]$Pairs = 5,
    [int]$TimeoutSec = 120,
    [string]$LabelA = "before",
    [string]$LabelB = "after",
    [switch]$NoLabel,
    [hashtable]$EnvA = @{},
    [hashtable]$EnvB = @{},
    [int]$PauseMs = 500,
    [string]$StderrDir = "",
    [switch]$BusyA,
    [switch]$BusyB,
    [int]$BusyCount = 1,
    [string]$BusyPriority = "Idle"
)
$ErrorActionPreference = "Stop"
# Everything relative to the repository root, whatever the shell's directory: the demos
# write to out/ under their working directory.
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Wait-Quiet {
    for ($i = 0; $i -lt 60; $i++) {
        $busy = @(Get-Process cargo, rustc -ErrorAction SilentlyContinue)
        if ($busy.Count -eq 0) { return }
        Write-Host ("  waiting: {0} build process(es) running" -f $busy.Count)
        Start-Sleep -Seconds 10
    }
    Write-Warning "builds still running after 10 minutes; measuring anyway (load_pct is in the rows)"
}

function Load-Pct {
    (Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average
}

function Run-One([string]$exe, [string]$label, [hashtable]$extra, [bool]$busy) {
    $list = @($RunArgs)
    if (-not $NoLabel) { $list += @("--label", $label) }
    $saved = @{}
    foreach ($k in $extra.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $extra[$k]) }
    $spin = @()
    try {
        if ($busy) {
            for ($s = 0; $s -lt $BusyCount; $s++) {
                $one = Start-Process -FilePath "powershell" -ArgumentList "-NoProfile", "-Command", "while (`$true) { }" -WindowStyle Hidden -PassThru
                $one.PriorityClass = [System.Diagnostics.ProcessPriorityClass]::$BusyPriority
                $spin += $one
            }
            Start-Sleep -Milliseconds 500
        }
        $load = Load-Pct
        Write-Host ("  {0,-6} load {1,3}%  {2}" -f $label, $load, (Split-Path -Leaf $exe))
        $t = Get-Date
        $script:runNo++
        if ($StderrDir) {
            $err = Join-Path $StderrDir ("{0:d3}-{1}.txt" -f $script:runNo, $label)
            $p = Start-Process -FilePath $exe -ArgumentList $list -PassThru -WorkingDirectory $root -RedirectStandardError $err
        } else {
            $p = Start-Process -FilePath $exe -ArgumentList $list -PassThru -WorkingDirectory $root
        }
        if (-not $p.WaitForExit($TimeoutSec * 1000)) {
            $p.Kill()
            Write-Warning "  $label run killed after $TimeoutSec s"
        }
        Write-Host ("         {0:n1} s, exit {1}" -f ((Get-Date) - $t).TotalSeconds, $p.ExitCode)
    } finally {
        foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }
        foreach ($one in $spin) { Stop-Process -Id $one.Id -Force -ErrorAction SilentlyContinue }
    }
    Start-Sleep -Milliseconds $PauseMs
}

if (-not (Test-Path $A)) { throw "no such file: $A" }
if (-not (Test-Path $B)) { throw "no such file: $B" }
$script:runNo = 0
if ($StderrDir) { New-Item -ItemType Directory -Force $StderrDir | Out-Null; $StderrDir = (Resolve-Path $StderrDir).Path }
$A = (Resolve-Path $A).Path
$B = (Resolve-Path $B).Path
for ($i = 1; $i -le $Pairs; $i++) {
    Write-Host "pair $i of $Pairs"
    Wait-Quiet
    Run-One $A $LabelA $EnvA $BusyA.IsPresent
    Run-One $B $LabelB $EnvB $BusyB.IsPresent
}
