# Run from PowerShell 7 against a manually launched, installed host.
# No process is launched or stopped. No window, OCR input or output is read.
[CmdletBinding(DefaultParameterSetName = 'Measure')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Measure')]
    [ValidateRange(1, 2147483647)]
    [int] $HostProcessId,
    [Parameter(Mandatory, ParameterSetName = 'Measure')]
    [ValidateSet('Warm', 'Cold')]
    [string] $Policy,
    [Parameter(Mandatory, ParameterSetName = 'SelfTest')]
    [switch] $SelfTest
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Measure-HostTree {
    param([object[]] $Rows, [long] $RootId, [datetime] $RootStarted)
    $root = @($Rows | Where-Object { $_.ProcessId -eq $RootId })
    if ($root.Count -ne 1 -or $root[0].CreationDate -ne $RootStarted) {
        throw 'The host exited or restarted. Discard this round.'
    }
    $seen = @{}
    $seen[$RootId] = $RootStarted
    do {
        $oldCount = $seen.Count
        foreach ($item in $Rows) {
            $key = [long] $item.ProcessId
            $parent = [long] $item.ParentProcessId
            if (-not $seen.ContainsKey($key) -and $seen.ContainsKey($parent) -and
                $item.CreationDate -ge $seen[$parent]) {
                $seen[$key] = $item.CreationDate
            }
        }
    } while ($seen.Count -ne $oldCount)
    [long] $total = 0
    foreach ($item in $Rows) {
        if ($seen.ContainsKey([long] $item.ProcessId)) {
            if ($null -eq $item.PrivatePageCount) { throw 'Private bytes are unavailable.' }
            $total += [long] $item.PrivatePageCount
        }
    }
    [pscustomobject]@{ Processes = $seen.Count; PrivateBytes = $total }
}

if ($SelfTest) {
    $start = [datetime]'2026-01-01T00:00:00Z'
    $rows = @(
        [pscustomobject]@{ ProcessId = 4; ParentProcessId = 3; CreationDate = $start.AddSeconds(2); PrivatePageCount = 40 }
        [pscustomobject]@{ ProcessId = 1; ParentProcessId = 0; CreationDate = $start; PrivatePageCount = 10 }
        [pscustomobject]@{ ProcessId = 2; ParentProcessId = 1; CreationDate = $start.AddSeconds(-1); PrivatePageCount = 20 }
        [pscustomobject]@{ ProcessId = 3; ParentProcessId = 1; CreationDate = $start.AddSeconds(1); PrivatePageCount = 30 }
        [pscustomobject]@{ ProcessId = 5; ParentProcessId = 6; CreationDate = $start; PrivatePageCount = 50 }
    )
    $sample = Measure-HostTree $rows 1 $start
    if ($sample.Processes -ne 3 -or $sample.PrivateBytes -ne 80) { throw 'Invalid aggregate.' }
    $stale = $false
    try { Measure-HostTree $rows 1 $start.AddSeconds(-5) | Out-Null } catch { $stale = $true }
    if (-not $stale) { throw 'Stale process accepted.' }
    Write-Output 'Synthetic tree, parent PID reuse and root restart checks passed.'
    return
}

$root = Get-CimInstance -ClassName Win32_Process -Filter "ProcessId = $HostProcessId" -Property ProcessId, Name, CreationDate
if ($null -eq $root -or $root.Name -ine 'highlighter-host.exe') { throw 'Select the installed highlighter-host.exe process.' }
function Read-OcrSample {
    param([string] $Phase)
    $rows = Get-CimInstance -ClassName Win32_Process -Property ProcessId, ParentProcessId, CreationDate, PrivatePageCount
    $sample = Measure-HostTree $rows $HostProcessId $root.CreationDate
    [pscustomobject]@{
        Policy = $Policy
        Phase = $Phase
        Processes = $sample.Processes
        PrivateBytes = $sample.PrivateBytes
        PrivateMiB = [Math]::Round($sample.PrivateBytes / 1MB, 2)
    }
}

# Latencies are supplied separately from a stopwatch or a frame-counted
# screen recording. Avoid conflating prompt response time with OCR latency.
$baseline = Read-OcrSample 'before'
[void] (Read-Host 'Run OCR once on the sample. Press Enter when the result is visible')
$first = Read-OcrSample 'first'
[void] (Read-Host 'Repeat OCR on the same sample. Press Enter when the result is visible')
$second = Read-OcrSample 'second'
[void] (Read-Host 'Close both results. Press Enter and leave the application idle for six minutes')
Start-Sleep -Seconds 360
$idle = Read-OcrSample 'idle360'
$baseline, $first, $second, $idle
