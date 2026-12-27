# Builds the probe (offline: its crates must be downloaded already) and runs each step in a fresh
# process -Runs times, after one cold round that is dropped. Prints medians, appends the raw
# lines to out\gpu-cost.jsonl.
#   powershell -ExecutionPolicy Bypass -File probes\gpu-cost\run.ps1 [-Runs 5]
param([int]$Runs = 5)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$cargo = if ($env:CARGO_HOME) { Join-Path $env:CARGO_HOME 'bin\cargo.exe' } else { 'cargo' }
& $cargo build --release --offline
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$steps = "none", "d3d11", "d3d11-swapchain", "d2d", "wgpu-dx12", "wgpu-vulkan", "mf"
$rows = @()
for ($r = 0; $r -le $Runs; $r++) {
    foreach ($s in $steps) {
        $line = & .\target\release\gpu-cost.exe $s | Select-Object -Last 1
        Add-Content -Path ..\..\out\gpu-cost.jsonl -Value $line
        if ($r -gt 0) { $rows += ($line | ConvertFrom-Json) }
    }
}
foreach ($s in $steps) {
    $v = $rows | Where-Object { $_.what -eq $s }
    $mid = [int][math]::Floor(($v.Count - 1) / 2)
    $ms = ($v.ms | Sort-Object)[$mid]; $p = ($v.private_mb | Sort-Object)[$mid]; $w = ($v.working_set_mb | Sort-Object)[$mid]
    "{0,-16} {1,8:N1} ms  +{2,6:N1} MB private  +{3,6:N1} MB working set  {4}" -f $s, $ms, $p, $w, $v[0].detail
}
