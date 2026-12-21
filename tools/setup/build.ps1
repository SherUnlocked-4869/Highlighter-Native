#requires -Version 7.2
[CmdletBinding()]
param(
    [string] $Makensis,
    [switch] $VerifyPayload,
    [string] $SevenZip = "$env:ProgramFiles\7-Zip\7z.exe",
    [ValidateNotNullOrEmpty()]
    [string] $OcrResources = '.tmp-ocr-resources',
    [string] $FfmpegManifest = 'tools/setup/ffmpeg-resources.json',
    [string] $FfmpegResources = '.tmp-ffmpeg-resources'
)

# Delivery only. Compile all five binaries with locked inputs, never run them.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-info.ps1')
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$resourceRoot = [IO.Path]::GetFullPath($OcrResources, $repo)
$ocrManifest = Join-Path $repo 'apps/ocr/resources.json'
$resources = Get-Content -LiteralPath $ocrManifest -Raw -Encoding utf8 |
    ConvertFrom-Json -AsHashtable -NoEnumerate -Depth 8
$required = 'hl-ocr-det.onnx', 'hl-ocr-cls.onnx', 'hl-ocr-rec.onnx', 'hl-onnxruntime.dll'
if ($resources -isnot [array] -or $resources.Count -ne $required.Count) {
    throw 'Expected three OCR models and the ONNX Runtime DLL in apps/ocr/resources.json.'
}
$names = @{}
$sources = @{}
foreach ($entry in $resources) {
    if ($entry -isnot [Collections.IDictionary] -or
        $entry['name'] -isnot [string] -or $entry.name -cnotin $required -or
        $entry['source'] -isnot [string] -or
        $entry['sha256'] -isnot [string] -or $entry.sha256 -notmatch '\A[0-9a-f]{64}\z' -or
        ($entry['size'] -isnot [long] -and $entry['size'] -isnot [int]) -or $entry.size -le 0 -or
        $names.ContainsKey($entry.name) -or $sources.ContainsKey($entry.source)) {
        throw 'Invalid or duplicate OCR resource entry.'
    }
    if ($entry.name -ceq 'hl-onnxruntime.dll') {
        if ($entry.source -cne 'onnxruntime.dll') { throw 'Unexpected ONNX Runtime DLL name.' }
    } elseif ($entry.source -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.-]*\.onnx\z') {
        throw 'Expected an OCR model file name without a directory.'
    }
    $names[$entry.name] = $true
    $sources[$entry.source] = $true
}

# Stage only the pinned resources and the two notices from the same runtime
# distribution. Never copy a whole model or runtime directory into Setup.
function Copy-OcrInput([string] $SourceName, [string] $InstalledName, [long] $ExpectedLength = 0) {
    $inputFile = Get-Item -LiteralPath (Join-Path $resourceRoot $SourceName) -Force
    if ($inputFile.PSIsContainer -or ($inputFile.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $inputFile.Length -eq 0) {
        throw "Expected a non-empty, regular OCR input file: $SourceName."
    }
    if ($ExpectedLength -gt 0 -and $inputFile.Length -ne $ExpectedLength) {
        throw "OCR resource length mismatch for $SourceName."
    }
    [IO.File]::Copy($inputFile.FullName, (Join-Path $payload $InstalledName))
}
# Optional FFmpeg bundle. Without a confirmed manifest (source URL, version,
# license, SHA-256 and notice texts) packaging keeps the PATH-only behavior.
$ffmpegManifestPath = [IO.Path]::GetFullPath($FfmpegManifest, $repo)
$ffmpegResourceRoot = [IO.Path]::GetFullPath($FfmpegResources, $repo)
$ffmpegBundleManifest = $null
$ffmpegEntries = @()
if (Test-Path -LiteralPath $ffmpegManifestPath -PathType Leaf) {
    $rawFfmpeg = Get-Content -LiteralPath $ffmpegManifestPath -Raw -Encoding utf8 |
        ConvertFrom-Json -AsHashtable -NoEnumerate -Depth 8
    if ($rawFfmpeg -isnot [Collections.IDictionary] -or
        $rawFfmpeg['version'] -isnot [string] -or [string]::IsNullOrWhiteSpace($rawFfmpeg.version) -or
        $rawFfmpeg['license'] -isnot [string] -or [string]::IsNullOrWhiteSpace($rawFfmpeg.license) -or
        $rawFfmpeg['source_url'] -isnot [string] -or $rawFfmpeg['source_url'] -notmatch '^https://' -or
        $rawFfmpeg['binary'] -isnot [Collections.IDictionary] -or
        $rawFfmpeg['notices'] -isnot [array] -or $rawFfmpeg.notices.Count -lt 1 -or $rawFfmpeg.notices.Count -gt 8) {
        throw 'Invalid FFmpeg resource manifest.'
    }
    $seenFfmpeg = @{
        'ffmpeg.exe' = $true
        'LICENSE-GPUI' = $true
        '使用说明.txt' = $true
        'THIRD-PARTY-NOTICES.txt' = $true
    }
    foreach ($ocrName in $required) { $seenFfmpeg[$ocrName] = $true }
    $entries = [Collections.Generic.List[object]]::new()
    $binary = $rawFfmpeg['binary']
    $entries.Add(@{
        source = $binary['source']; name = 'ffmpeg.exe';
        size = $binary['size']; sha256 = $binary['sha256']
    })
    foreach ($notice in $rawFfmpeg.notices) {
        if ($notice -isnot [Collections.IDictionary]) { throw 'Invalid FFmpeg notice entry.' }
        $entries.Add(@{
            source = $notice['source']; name = $notice['name'];
            size = $notice['size']; sha256 = $notice['sha256']
        })
    }
    foreach ($entry in $entries) {
        if ($entry.source -isnot [string] -or $entry.source -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.-]*\z' -or
            $entry.name -isnot [string] -or $entry.name -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.-]*\z' -or
            ($entry.size -isnot [long] -and $entry.size -isnot [int]) -or $entry.size -le 0 -or
            $entry.sha256 -isnot [string] -or $entry.sha256 -notmatch '\A[0-9a-fA-F]{64}\z' -or
            $seenFfmpeg.ContainsKey($entry.name)) {
            throw 'Invalid FFmpeg resource entry.'
        }
        $entry.sha256 = $entry.sha256.ToLowerInvariant()
        $seenFfmpeg[$entry.name] = $true
    }
    $ffmpegEntries = $entries.ToArray()
    $ffmpegBundleManifest = $rawFfmpeg
}
function Copy-FfmpegInput([object] $Entry) {
    $inputFile = Get-Item -LiteralPath (Join-Path $ffmpegResourceRoot $Entry.source) -Force
    if ($inputFile.PSIsContainer -or ($inputFile.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $inputFile.Length -ne $Entry.size) {
        throw "FFmpeg resource length mismatch for $($Entry.source)."
    }
    if ((Get-FileHash -LiteralPath $inputFile.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -ne $Entry.sha256) {
        throw "FFmpeg resource SHA-256 mismatch for $($Entry.source)."
    }
    [IO.File]::Copy($inputFile.FullName, (Join-Path $payload $Entry.name))
}
$manifest = Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^\[workspace\.package\]\s+version\s*=\s*"(\d+\.\d+\.\d+)"') {
    throw 'Expected a numeric workspace version.'
}
$version = $Matches[1]
$name = "Highlighter-Native-Setup-$version-x64.exe"
$dist = Join-Path $repo 'dist'
$history = Join-Path $dist 'history'
$destination = Join-Path $dist $name
foreach ($dir in @($dist, $history)) {
    if ((Test-Path -LiteralPath $dir) -and
        ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Refusing to publish to a redirected dist or history directory.'
    }
}
if ((Test-Path -LiteralPath $destination) -or (Test-Path -LiteralPath "$destination.sha256")) {
    throw 'The Setup or its checksum already exists. Preserve the previous build before packaging.'
}
if (!$Makensis) {
    $compiler = Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($compiler) {
        $Makensis = $compiler.Source
    } else {
        $Makensis = Get-ChildItem -Path "$env:LOCALAPPDATA\electron-builder\Cache\nsis-3.0.4.1\*\Bin\makensis.exe" -File |
            Sort-Object FullName | Select-Object -First 1 -ExpandProperty FullName
    }
}
if (!$Makensis -or !(Test-Path -LiteralPath $Makensis -PathType Leaf)) {
    throw 'Supply the absolute path to NSIS 3 makensis.exe using -Makensis.'
}
if ($VerifyPayload -and !(Test-Path -LiteralPath $SevenZip -PathType Leaf)) {
    throw 'Supply the absolute path to 7z.exe using -SevenZip.'
}
$nsisRoot = Split-Path -Parent (Resolve-Path -LiteralPath $Makensis).Path
if ((Split-Path -Leaf $nsisRoot) -eq 'Bin') { $nsisRoot = Split-Path -Parent $nsisRoot }
$oldNsis = $env:NSISDIR
$work = Join-Path $repo ('.tmp-setup-' + [guid]::NewGuid().ToString('N'))
$payload = Join-Path $work 'payload'
$unpack = Join-Path $work 'unpack'
$stage = Join-Path $work $name
$null = New-Item -ItemType Directory -Path $work
$gate = [Threading.Mutex]::new($false, 'Local\Highlighter.Native.SetupBuild')
$held = $false
try {
    try { $held = $gate.WaitOne(0) } catch [Threading.AbandonedMutexException] { $held = $true }
    if (!$held) { throw 'Another Setup build is in progress.' }
    $archives = if (Test-Path -LiteralPath $history -PathType Container) {
        Get-ChildItem -LiteralPath $history -Directory -Name -Force
    }
    $sourceInfo = Get-NativeSource $repo
    $build = New-NativeBuild $version $sourceInfo (Get-Date) @($archives)
    $revision = $build.revision
    $archive = Join-Path $history "$version-$($build.number)"
    Write-Host "Building $($build.stamp)"
    Start-NativeCompilation $repo $build
    $env:NSISDIR = $nsisRoot
    $null = New-Item -ItemType Directory -Path $payload
    $files = [ordered]@{
        'highlighter-host.exe' = 'target/release/highlighter-host.exe'
        'highlighter-native.exe' = 'target/release/highlighter-native.exe'
        'highlighter-battery.exe' = 'target/release/highlighter-battery.exe'
        'selection-toolbar.exe' = 'target/release/selection-toolbar.exe'
        'highlighter-ocr.exe' = 'target/release/highlighter-ocr.exe'
        'Highlighter-Native.ico' = 'apps/host/assets/Highlighter-Native.ico'
        '使用说明.txt' = 'docs/tools-guide.txt'
        'LICENSE-GPUI' = 'apps/ui/LICENSE-GPUI'
        'LICENSE' = 'LICENSE'
    }
    foreach ($file in $files.GetEnumerator()) {
        $source = Join-Path $repo $file.Value
        [IO.File]::Copy($source, (Join-Path $payload $file.Key))
    }
    foreach ($binary in 'highlighter-host.exe', 'highlighter-native.exe') {
        Assert-NativeVersion (Get-Item -LiteralPath (Join-Path $payload $binary)).VersionInfo $build
    }
    # Keep the modified GPL reader's corresponding source with its executable.
    # Only source files are selected, never build outputs or local configuration.
    $readerRoot = Join-Path $repo 'apps/battery-reader'
    $readerSource = Join-Path $work 'reader-source'
    $null = New-Item -ItemType Directory -Path $readerSource
    foreach ($item in @('build.rs', 'bridge.c', 'Octans.LICENSE', 'X-Battery.LICENSE', 'README.md')) {
        [IO.File]::Copy((Join-Path $readerRoot $item), (Join-Path $readerSource $item))
    }
    foreach ($tree in @('src', 'octans')) {
        foreach ($item in Get-ChildItem -LiteralPath (Join-Path $readerRoot $tree) -File -Recurse) {
            if ($item.Extension -notin '.rs', '.c', '.h') { continue }
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected reader source.' }
            $copy = Join-Path $readerSource $item.FullName.Substring($readerRoot.Length + 1)
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($copy))
            [IO.File]::Copy($item.FullName, $copy)
        }
    }
    $manifest = [IO.File]::ReadAllText((Join-Path $readerRoot 'Cargo.toml'))
    $manifest = $manifest.Replace('version.workspace = true', ('version = "' + $version + '"'))
    [IO.File]::WriteAllText((Join-Path $readerSource 'Cargo.toml'), $manifest, [Text.UTF8Encoding]::new($false))
    [IO.File]::Copy((Join-Path $repo 'Cargo.lock'), (Join-Path $readerSource 'Cargo.lock'))
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($readerSource, (Join-Path $payload 'battery-source.zip'))
    foreach ($entry in $resources) {
        Copy-OcrInput $entry.source $entry.name $entry.size
        $staged = Get-Item -LiteralPath (Join-Path $payload $entry.name)
        if ($staged.Length -ne $entry.size -or
            (Get-FileHash -LiteralPath $staged.FullName -Algorithm SHA256).Hash -ne $entry.sha256) {
            throw "OCR resource length or SHA-256 mismatch for $($entry.source)."
        }
    }
    $licenses = [ordered]@{
        'hl-ort-LICENSE.txt' = 'onnxruntime-LICENSE.txt'
        'hl-ort-ThirdPartyNotices.txt' = 'onnxruntime-ThirdPartyNotices.txt'
    }
    foreach ($license in $licenses.GetEnumerator()) {
        Copy-OcrInput $license.Value $license.Key
        $body = [IO.File]::ReadAllText((Join-Path $payload $license.Key), [Text.UTF8Encoding]::new($false, $true))
        if ([string]::IsNullOrWhiteSpace($body) -or $body.Contains([char]0)) {
            throw "Missing ONNX Runtime license text in $($license.Value)."
        }
    }
    $ffmpegInclude = $null
    if ($null -ne $ffmpegBundleManifest) {
        foreach ($entry in $ffmpegEntries) { Copy-FfmpegInput $entry }
        $ffmpegInclude = Join-Path $work 'ffmpeg-files.nsh'
        $macro = [Collections.Generic.List[string]]::new()
        $macro.Add('!macro ffmpeg_files ACTION')
        foreach ($entry in $ffmpegEntries) {
            $macro.Add('  !insertmacro ${ACTION} "' + $entry.name + '"')
        }
        $macro.Add('!macroend')
        [IO.File]::WriteAllLines($ffmpegInclude, $macro, [Text.UTF8Encoding]::new($false))
    }
    if ($null -ne $ffmpegBundleManifest) {
        & (Join-Path $PSScriptRoot 'collect-notices.ps1') -OutputDirectory $payload -OcrFiles $resources -Ffmpeg $ffmpegBundleManifest
    } else {
        & (Join-Path $PSScriptRoot 'collect-notices.ps1') -OutputDirectory $payload -OcrFiles $resources
    }
    $inputs = @(Get-ChildItem -LiteralPath $payload -File)
    $ffmpegCount = if ($null -ne $ffmpegBundleManifest) { $ffmpegEntries.Count } else { 0 }
    if ($inputs.Count -ne $files.Count + $resources.Count + $licenses.Count + 2 + $ffmpegCount -or
        ($inputs | Where-Object Length -EQ 0)) { throw 'Unexpected or empty payload contents.' }
    $size = [math]::Ceiling(($inputs | Measure-Object Length -Sum).Sum / 1KB)
    $nsisArgs = @('/V2', '/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DREVISION=$revision",
        "/DBUILD_STAMP=$($build.stamp)",
        "/DSIZE_KB=$size", "/DPAYLOAD=$payload", "/DDESTINATION=$stage")
    if ($null -ne $ffmpegBundleManifest) {
        $nsisArgs += '/DHAVE_FFMPEG=1', "/DFFMPEG_INCLUDE=$ffmpegInclude"
    }
    $nsisArgs += (Join-Path $PSScriptRoot 'HighlighterNative.nsi')
    & $Makensis @nsisArgs
    if ($LASTEXITCODE -ne 0) { throw "NSIS failed with exit code $LASTEXITCODE." }

    if ($VerifyPayload) {
        # Extract in isolation with 7-Zip. Never run Setup or interact with a
        # user's existing tray process, install directory, registry or shortcuts.
        $report = & $SevenZip x -y -bd "-o$unpack" $stage
        if ($LASTEXITCODE -ne 0) { throw ($report -join [Environment]::NewLine) }
        $extracted = @(Get-ChildItem -LiteralPath $unpack -Recurse -File -Force)
        foreach ($inputFile in $inputs) {
            $copies = @($extracted | Where-Object Name -CEQ $inputFile.Name)
            if ($copies.Count -ne 1 -or $copies[0].Length -eq 0 -or
                (Get-FileHash -LiteralPath $inputFile.FullName).Hash -ne (Get-FileHash -LiteralPath $copies[0].FullName).Hash) {
                throw "Setup payload mismatch for $($inputFile.Name). Found $($extracted.Name -join ', ')."
            }
        }
    }
    $item = Get-Item -LiteralPath $stage
    Assert-NativeVersion $item.VersionInfo $build
    $finalSource = Get-NativeSource $repo
    if ($finalSource.commit -cne $build.sourceCommit -or $finalSource.state -cne $build.sourceState) {
        throw 'Source revision or working tree status changed during assembly.'
    }
    $hash = (Get-FileHash -LiteralPath $stage -Algorithm SHA256).Hash.ToLowerInvariant()
    $receipt = New-NativeManifest $build $item.Length $hash $VerifyPayload.IsPresent
    $null = [IO.Directory]::CreateDirectory($history)
    foreach ($dir in @($dist, $history)) {
        if ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Refusing to publish to a redirected dist or history directory.'
        }
    }
    # Prepare a complete archive before exposing the conventional download
    # names. A competing build can never overwrite an existing archive.
    $ready = Join-Path $work 'ready'
    $null = [IO.Directory]::CreateDirectory($ready)
    [IO.File]::Move($stage, (Join-Path $ready $name))
    [IO.File]::WriteAllText((Join-Path $ready "$name.sha256"), "$hash  $name" + [Environment]::NewLine, [Text.Encoding]::ASCII)
    [IO.File]::WriteAllText((Join-Path $ready 'build.json'), ($receipt | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
    [IO.Directory]::Move($ready, $archive)
    [IO.File]::Copy((Join-Path $archive $name), $destination)
    [IO.File]::Copy((Join-Path $archive "$name.sha256"), "$destination.sha256")
    Write-Host "Build record: $archive\build.json"
    Write-Host "Highlighter Native $version, $($receipt.bytes) bytes"
    if ($VerifyPayload) { Write-Host "Verified $($inputs.Count) payload hashes." }
    Write-Host "$hash  $destination"
} finally {
    if ($held) { $gate.ReleaseMutex() }
    $gate.Dispose()
    $env:NSISDIR = $oldNsis
    $folder = Get-Item -LiteralPath $work -Force
    if ($folder.Parent.FullName -eq $repo -and $folder.Name -match '^\.tmp-setup-[0-9a-f]{32}$' -and
        !($folder.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $folder.FullName -Force -Recurse
    }
}
