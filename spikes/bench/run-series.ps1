# M0 bench runner: waits for low CPU load, runs llama-bench, repeats.
# Usage: .\run-series.ps1 -Bin <dir with llama-bench.exe> -Label <name> -BenchArgs <string[]> [-Runs 3] [-MaxLoad 15]
param(
    [Parameter(Mandatory)] [string] $Bin,
    [Parameter(Mandatory)] [string] $Label,
    [Parameter(Mandatory)] [string[]] $BenchArgs,
    [int] $Runs = 3,
    [double] $MaxLoad = 15.0,
    [int] $LoadSamples = 5,
    [int] $RetryWaitSec = 20,
    [int] $MaxRetries = 60
)
$ErrorActionPreference = 'Stop'
$Results = Join-Path $PSScriptRoot 'results'
New-Item -ItemType Directory -Force $Results | Out-Null
$exe = Join-Path $Bin 'llama-bench.exe'
if (-not (Test-Path $exe)) { throw "no llama-bench.exe in $Bin" }
$loadLog = Join-Path $Results "$Label-load.txt"

function Get-CpuLoad([int] $n) {
    $s = (Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 1 -MaxSamples $n).CounterSamples
    return [math]::Round((($s | Measure-Object -Property CookedValue -Average).Average), 1)
}

for ($run = 1; $run -le $Runs; $run++) {
    $tries = 0
    while ($true) {
        $load = Get-CpuLoad $LoadSamples
        if ($load -lt $MaxLoad) { break }
        $tries++
        "$(Get-Date -Format o) run $run load $load% > $MaxLoad%, waiting (try $tries)" | Tee-Object -FilePath $loadLog -Append
        if ($tries -ge $MaxRetries) { throw "CPU never idle" }
        Start-Sleep -Seconds $RetryWaitSec
    }
    "$(Get-Date -Format o) run $run start, load before = $load%" | Tee-Object -FilePath $loadLog -Append
    $out = Join-Path $Results "$Label-run$run.jsonl"
    $err = Join-Path $Results "$Label-run$run.stderr.txt"
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath $exe -ArgumentList ($BenchArgs + @('-o', 'jsonl')) -WorkingDirectory $Bin `
        -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $sw.Stop()
    "$(Get-Date -Format o) run $run done, exit $($p.ExitCode), $([int]$sw.Elapsed.TotalSeconds) s" | Tee-Object -FilePath $loadLog -Append
    if ($p.ExitCode -ne 0) { Get-Content $err | Select-Object -Last 20; throw "llama-bench failed" }
}
