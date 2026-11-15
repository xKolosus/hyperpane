# invoiceapp-ui against Slint and the bare-Win32 floor, on this PC.
# 1. First paint and memory, alternating floor / Slint / invoiceapp-ui / invoiceapp-ui with 500 lines,
#    timed from outside by watching the same two pixels as scripts\floor-compare.ps1 and
#    scripts\measure.ps1 (dark totals bar at (96, h-48), white page at (300, 180)).
# 2. Typing delay, in-process: invoiceapp-ui-factura --bench (and --stress 500), Slint --bench
#    and --bench-render.
# Build first: cargo build --release -p invoiceapp-app -p floor-probe; cargo build --release -p invoiceapp-ui --examples
# Usage: powershell -ExecutionPolicy Bypass -File compare.ps1 [-Runs 7] [-Benches 5]
param([int]$Runs = 7, [int]$Benches = 5, [switch]$StartupOnly)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..\..')
$rel = Join-Path $root 'target\release'
$out = Join-Path $PSScriptRoot '..\out'
New-Item -ItemType Directory -Force $out | Out-Null
$floor = Join-Path $rel 'floor-probe.exe'
$slint = Join-Path $rel 'invoiceapp-slint.exe'
$ui = Join-Path $rel 'examples/invoiceapp-ui-factura.exe'
foreach ($e in @($floor, $slint, $ui)) { if (-not (Test-Path $e)) { throw "missing $e" } }

Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Px2 {
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
  [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
  [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc, int x, int y);
  struct RECT { public int L, T, R, B; } struct POINT { public int X, Y; }
  static uint At(IntPtr w, int x, int y, bool fromBottom) {
    RECT r; if (!GetClientRect(w, out r) || r.B < 200) return 0xFFFFFFFF;
    POINT p; p.X = x; p.Y = fromBottom ? r.B - y : y; ClientToScreen(w, ref p);
    IntPtr dc = GetDC(IntPtr.Zero); uint c = GetPixel(dc, p.X, p.Y); ReleaseDC(IntPtr.Zero, dc); return c;
  }
  static bool Near(uint c, int r, int g, int b) { return Math.Abs((int)(c&255)-r)<8 && Math.Abs((int)((c>>8)&255)-g)<8 && Math.Abs((int)((c>>16)&255)-b)<8; }
  public static bool Painted(IntPtr w) { return Near(At(w, 96, 48, true), 0x16, 0x18, 0x1D) && Near(At(w, 300, 180, false), 0xFF, 0xFF, 0xFF); }
}
"@

function Median($v) { $s = @($v | Sort-Object); if ($s.Count -eq 0) { return -1 }; $s[[int][Math]::Floor(($s.Count - 1) / 2)] }

# --- 1. First paint and memory ---------------------------------------------------------
Start-Process $slint -ArgumentList '--prepare' -Wait
$configs = @(
  @{ N = 'floor'; E = $floor; A = @() },
  @{ N = 'slint'; E = $slint; A = @('--bench') },
  @{ N = 'invoiceapp-ui'; E = $ui; A = @() },
  @{ N = 'invoiceapp-ui-500'; E = $ui; A = @('--stress', '500') }
)
$rows = @()
foreach ($run in 1..$Runs) {
  foreach ($b in $configs) {
    if ($b.N -eq 'slint') { $env:SLINT_BACKEND = 'winit-software' } else { Remove-Item Env:SLINT_BACKEND -ErrorAction SilentlyContinue }
    $t = [Diagnostics.Stopwatch]::StartNew()
    if ($b.A.Count -gt 0) { $p = Start-Process -FilePath $b.E -ArgumentList $b.A -PassThru } else { $p = Start-Process -FilePath $b.E -PassThru }
    $paint = -1
    while ($t.ElapsedMilliseconds -lt 20000) {
      $p.Refresh()
      $h = $p.MainWindowHandle
      if ($h -and $h -ne [IntPtr]::Zero -and [Px2]::Painted($h)) { $paint = $t.ElapsedMilliseconds; break }
      Start-Sleep -Milliseconds 2
    }
    Start-Sleep -Milliseconds 2500
    $p.Refresh()
    $row = [pscustomobject]@{ app = $b.N; run = $run; paint_ms = $paint; private_mb = [Math]::Round($p.PrivateMemorySize64 / 1MB, 1); ws_mb = [Math]::Round($p.WorkingSet64 / 1MB, 1) }
    $rows += $row
    '{0,-14} run {1}: paint {2} ms, private {3} MB, working set {4} MB' -f $row.app, $run, $row.paint_ms, $row.private_mb, $row.ws_mb
    Stop-Process $p -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 800
  }
}
Remove-Item Env:SLINT_BACKEND -ErrorAction SilentlyContinue
$rows | Export-Csv (Join-Path $out 'startup.csv') -NoTypeInformation
''
'medians over {0} runs' -f $Runs
foreach ($b in $configs) {
  $r = $rows | Where-Object { $_.app -eq $b.N }
  '{0,-14} paint {1} ms, private {2} MB, working set {3} MB' -f $b.N, (Median ($r | % { $_.paint_ms })), (Median ($r | % { $_.private_mb })), (Median ($r | % { $_.ws_mb }))
}

if ($StartupOnly) { return }

# --- 2. Typing delay ---------------------------------------------------------------------
$uiMetrics = Join-Path $rel 'examples/ui-metrics.jsonl'
if (Test-Path $uiMetrics) { Remove-Item $uiMetrics }
foreach ($args2 in @(@('--bench'), @('--bench', '--stress', '500'))) {
  foreach ($i in 1..$Benches) {
    $p = Start-Process $ui -ArgumentList $args2 -PassThru
    if (-not $p.WaitForExit(60000)) { $p.Kill(); Write-Warning "invoiceapp-ui bench timed out" }
    Start-Sleep -Milliseconds 500
  }
}
Copy-Item $uiMetrics (Join-Path $out 'ui-metrics.jsonl') -Force
Get-Content $uiMetrics | ForEach-Object {
  $m = $_ | ConvertFrom-Json
  'invoiceapp-ui {0} lines: first present {1} ms (in-process), key->present median {2} ms p95 {3} ms, render {4} ms, chart {5} ms, full repaint 1366x768 {6} ms, 1920x1080 {7} ms, idle private {8} MB' -f `
    $m.lines, $m.first_present_ms, $m.keystroke_to_present_median_ms, $m.keystroke_to_present_p95_ms, $m.keystroke_render_median_ms, $m.chart_draw_median_ms, $m.'full_repaint_1366x768_median_ms', $m.'full_repaint_1920x1080_median_ms', $m.idle_private_mb
}

$slintMetrics = Join-Path $rel 'metrics.jsonl'
if (Test-Path $slintMetrics) { Remove-Item $slintMetrics }
$env:SLINT_BACKEND = 'winit-software'
foreach ($i in 1..3) {
  $p = Start-Process $slint -ArgumentList '--bench' -PassThru
  if (-not $p.WaitForExit(180000)) { $p.Kill(); Write-Warning 'slint bench timed out' }
  Start-Sleep -Seconds 1
}
Start-Process $slint -ArgumentList '--bench-render' -Wait
Remove-Item Env:SLINT_BACKEND -ErrorAction SilentlyContinue
Copy-Item $slintMetrics (Join-Path $out 'slint-metrics.jsonl') -Force
Get-Content $slintMetrics | ForEach-Object { 'slint: ' + $_ }

# --- 3. Sizes ----------------------------------------------------------------------------
foreach ($e in @($floor, $slint, $ui)) { '{0}: {1:N0} bytes' -f (Split-Path $e -Leaf), (Get-Item $e).Length }
