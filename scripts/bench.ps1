# Runs hyperpane-bench several times (release build) and prints the median of each number.
# Every run appends one JSON line to -Out; the summary also goes to <Out>.summary.json.
#   powershell -ExecutionPolicy Bypass -File scripts\bench.ps1 [-Runs 5] [-Lines 24] [-Label "dev PC"]
param(
    [int]$Runs = 5,
    [int]$Lines = 24,
    [string]$Label = $env:COMPUTERNAME,
    [string]$Out = "out\bench.jsonl",
    [switch]$NoBuild
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (-not $NoBuild) {
    $env:RUSTUP_HOME = "D:\tools\rustup"
    $env:CARGO_HOME = "D:\tools\cargo"
    & "D:\tools\cargo\bin\cargo.exe" build --release --example hyperpane-bench
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$exe = Join-Path $root "target\release\examples\hyperpane-bench.exe"
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
$runFile = "$Out.this-run"
if (Test-Path $runFile) { Remove-Item $runFile }
# One warm-up run first: the first start of a new exe pays for the virus scan.
Start-Process -FilePath $exe -ArgumentList "--lines", $Lines, "--out", $runFile, "--label", "warm-up" -Wait
Remove-Item $runFile
for ($i = 1; $i -le $Runs; $i++) {
    Start-Process -FilePath $exe -ArgumentList "--lines", $Lines, "--out", $runFile, "--label", "`"$Label`"" -Wait
    Start-Sleep -Milliseconds 500
}
$rows = Get-Content $runFile | ForEach-Object { $_ | ConvertFrom-Json }
Get-Content $runFile | Add-Content $Out
Remove-Item $runFile
$summary = [ordered]@{ label = $Label; runs = $rows.Count; cpu = $rows[0].cpu; windows = $rows[0].windows; lines = $Lines }
foreach ($name in $rows[0].PSObject.Properties.Name) {
    $vals = @($rows | ForEach-Object { $_.$name } | Where-Object { $_ -is [double] -or $_ -is [int] -or $_ -is [decimal] -or $_ -is [long] })
    if ($vals.Count -eq 0) { continue }
    $sorted = $vals | Sort-Object
    $summary[$name] = [math]::Round([double]$sorted[[int][math]::Floor(($sorted.Count - 1) / 2)], 3)
}
$json = $summary | ConvertTo-Json -Compress
Set-Content -Path "$Out.summary.json" -Value $json -Encoding utf8
$show = "first_frame_ms", "run_first_render_ms", "run_shown_ms", "idle_private_mb", "idle_working_set_mb", "exe_mb",
        "key_to_present_median_ms", "key_to_present_p95_ms", "key_render_median_ms", "key_pixels_median", "keys_total_followed",
        "repaint_1366x768_median_ms", "repaint_1920x1080_median_ms", "repaint_3840x2160_200pct_median_ms",
        "chart_392x210_first_ms", "chart_392x210_median_ms", "chart_3840x2160_200pct_median_ms"
"Median of $($rows.Count) runs ($Label, $($rows[0].cpu)):"
foreach ($k in $show) { "{0,-38} {1}" -f $k, $summary[$k] }
