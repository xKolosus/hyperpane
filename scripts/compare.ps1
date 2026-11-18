# Start-up from outside the process, programs alternated so all see the same noise: first
# paint (the window polled every 2 ms until two pixels of the order form read right: the
# dark totals bar #16181D at (x, h-48) and the white page at (300, 180); x is 96 for the
# floor and Slint, as InvoiceApp's scripts had it, and 600 for Hyperpane's form, whose sidebar
# covers x 0-188), then private
# memory and working set after 2.5 s. Programs:
#   floor          a bare Win32 window that paints those two pixels (InvoiceApp's floor-probe.exe)
#   slint          InvoiceApp's last Slint 1.18 build, software renderer (--bench)
#   hyperpane      hyperpane-bench --still: the order form, 24 lines
#   hyperpane-500  the same with 500 lines
#   gpui           InvoiceApp's GPUI prototype (D:\code\invoiceapp-gpui, when built): a prototype of
#                  the same order form, not the same screen; it shows the two pixels at x 96
# Appends one JSON line per run to out/startup-compare.jsonl, with Hyperpane's commit, the
# machine's CPU load just before the run (load_pct) and the display's refresh rate.
# Usage (repository root): powershell -ExecutionPolicy Bypass -File scripts\compare.ps1 [-Runs 11] [-NoBuild]
param([int]$Runs = 11, [switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Px {
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
  [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
  [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc, int x, int y);
  struct RECT { public int L, T, R, B; } struct POINT { public int X, Y; }
  public static uint At(IntPtr w, int x, int y, bool fromBottom) {
    RECT r; if (!GetClientRect(w, out r) || r.B < 200) return 0xFFFFFFFF;
    POINT p; p.X = x; p.Y = fromBottom ? r.B - y : y; ClientToScreen(w, ref p);
    IntPtr dc = GetDC(IntPtr.Zero); uint c = GetPixel(dc, p.X, p.Y); ReleaseDC(IntPtr.Zero, dc); return c;
  }
  static bool Near(uint c, int r, int g, int b) { return Math.Abs((int)(c&255)-r)<8 && Math.Abs((int)((c>>8)&255)-g)<8 && Math.Abs((int)((c>>16)&255)-b)<8; }
  public static bool Painted(IntPtr w, int barX) { return Near(At(w, barX, 48, true), 0x16, 0x18, 0x1D) && Near(At(w, 300, 180, false), 0xFF, 0xFF, 0xFF); }
}
"@
if (-not $NoBuild) {
  $env:RUSTUP_HOME = 'D:\tools\rustup'; $env:CARGO_HOME = 'D:\tools\cargo'
  & 'D:\tools\cargo\bin\cargo.exe' build --release --example hyperpane-bench
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$hp = Join-Path $root 'target\release\examples\hyperpane-bench.exe'
# Beside the checkout, or in D:\code when run from a worktree under .claude\worktrees.
$floor = @((Join-Path $root '..\invoiceapp\target\release\floor-probe.exe'), 'D:\code\invoiceapp\target\release\floor-probe.exe') | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $floor) { $floor = Join-Path $root '..\invoiceapp\target\release\floor-probe.exe' }
$slint = @((Join-Path $root '..\invoiceapp\target\release\invoiceapp-slint.exe'), 'D:\tools\downloads\invoiceapp-slint-11a8b08\invoiceapp-slint.exe') | Where-Object { Test-Path $_ } | Select-Object -First 1
$commit = (git rev-parse --short HEAD).Trim()
if (git status --porcelain --untracked-files=no -- . ':(exclude)out') { $commit += '+dirty' }
$hz = (Get-CimInstance Win32_VideoController | Select-Object -First 1).CurrentRefreshRate
$null_out = Join-Path $env:TEMP 'hyperpane-compare-null.jsonl'
$configs = @(@{N='floor'; E=$floor; A=@(); X=96})
if ($slint) { $configs += @{N='slint'; E=$slint; A=@('--bench'); X=96} }
$configs += @{N='hyperpane'; E=$hp; A=@('--still', '--out', "`"$null_out`""); X=600}
$configs += @{N='hyperpane-500'; E=$hp; A=@('--still', '--lines', '500', '--out', "`"$null_out`""); X=600}
$gpui = Join-Path $root '..\invoiceapp-gpui\target\release\invoiceapp-gpui.exe'
if (-not (Test-Path $gpui)) { $gpui = 'D:\code\invoiceapp-gpui\target\release\invoiceapp-gpui.exe' }
if (Test-Path $gpui) { $configs += @{N='gpui'; E=$gpui; A=@(); X=96} }
foreach ($b in $configs) { if (-not (Test-Path $b.E)) { throw "missing: $($b.E)" } }
$env:SLINT_BACKEND = 'winit-software'
$out = Join-Path $root 'out\startup-compare.jsonl'
# One warm-up round: a new exe's first start pays for the virus scan.
foreach ($run in 0..$Runs) {
  foreach ($b in $configs) {
    $cpu0 = (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average
    $t = [Diagnostics.Stopwatch]::StartNew()
    if ($b.A.Count -gt 0) { $p = Start-Process -FilePath $b.E -ArgumentList $b.A -PassThru } else { $p = Start-Process -FilePath $b.E -PassThru }
    $paint = -1
    while ($t.ElapsedMilliseconds -lt 20000) {
      $p.Refresh()
      $h = $p.MainWindowHandle
      if ($h -and $h -ne [IntPtr]::Zero -and [Px]::Painted($h, $b.X)) { $paint = $t.ElapsedMilliseconds; break }
      Start-Sleep -Milliseconds 2
    }
    Start-Sleep -Milliseconds 2500
    $p.Refresh()
    $mb = [Math]::Round($p.PrivateMemorySize64 / 1MB, 2); $ws = [Math]::Round($p.WorkingSet64 / 1MB, 2)
    Stop-Process $p -Force -ErrorAction SilentlyContinue
    if ($run -gt 0) {
      $row = [ordered]@{ bench = 'compare 2'; app = $b.N; run = $run; paint_ms = $paint; private_mb = $mb; ws_mb = $ws; load_pct = $cpu0; refresh_hz = $hz; hyperpane_commit = $commit; measured = (Get-Date -Format s) }
      ($row | ConvertTo-Json -Compress) | Add-Content -Path $out -Encoding utf8
      '{0} run {1}: paint {2} ms, private {3} MB, working set {4} MB (load {5} %)' -f $b.N, $run, $paint, $mb, $ws, $cpu0
    }
    Start-Sleep -Milliseconds 800
  }
}
