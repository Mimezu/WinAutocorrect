# Peak memory of llama-completion while prefilling a ~512-token prompt and generating 16 tokens.
# Usage: .\measure-ram.ps1 -Bin <dir> [-Model <gguf>] [-Ctx 512] [-ExtraArgs @('-ngl','99')]
param(
    [Parameter(Mandatory)] [string] $Bin,
    [string] $Model = "$PSScriptRoot\dl\model\Qwen3-0.6B-Q8_0.gguf",
    [string] $PromptFile = "$PSScriptRoot\prompt-512.txt",
    [int] $Ctx = 512,
    [int] $Threads = 8,
    [string[]] $ExtraArgs = @()
)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $Bin 'llama-completion.exe'
$args = @('-m', $Model, '-f', $PromptFile, '-c', "$Ctx", '-n', '16', '-t', "$Threads", '-no-cnv', '--temp', '0', '--no-warmup') + $ExtraArgs
$out = Join-Path $env:TEMP 'ram-out.txt'; $err = Join-Path $env:TEMP 'ram-err.txt'
$p = Start-Process -FilePath $exe -ArgumentList $args -WorkingDirectory $Bin -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
$peakWS = 0; $peakPriv = 0; $peakPaged = 0
while (-not $p.HasExited) {
    try {
        $p.Refresh()
        if ($p.PeakWorkingSet64 -gt $peakWS) { $peakWS = $p.PeakWorkingSet64 }
        if ($p.PrivateMemorySize64 -gt $peakPriv) { $peakPriv = $p.PrivateMemorySize64 }
        if ($p.PeakPagedMemorySize64 -gt $peakPaged) { $peakPaged = $p.PeakPagedMemorySize64 }
    } catch {}
    Start-Sleep -Milliseconds 20
}
$p.WaitForExit()
"exit code: $($p.ExitCode)"
if ($p.ExitCode -ne 0) { Get-Content $err | Select-Object -Last 5 }
"peak working set : {0,8:N1} MB" -f ($peakWS / 1MB)
"peak private     : {0,8:N1} MB (private bytes, sampled)" -f ($peakPriv / 1MB)
"peak commit      : {0,8:N1} MB (PeakPagedMemorySize)" -f ($peakPaged / 1MB)
Get-Content $err | Select-String -Pattern 'prompt eval time|eval time|total time|load time|KV self size|KV buffer size|CPU_Mapped model buffer|model buffer size|compute buffer size|n_ctx |sampling time|llama_perf' | ForEach-Object { $_.Line }
