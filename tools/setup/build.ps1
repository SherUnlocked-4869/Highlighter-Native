#requires -Version 7.2
[CmdletBinding()]
param(
    [string] $Makensis,
    [switch] $VerifyPayload,
    [string] $SevenZip = "$env:ProgramFiles\7-Zip\7z.exe"
)

# Package an existing release. This step neither rebuilds nor runs the app.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$manifest = Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^\[workspace\.package\]\s+version\s*=\s*"(\d+\.\d+\.\d+)"') {
    throw 'Expected a numeric workspace version.'
}
$version = $Matches[1]
$revision = 0
$name = "Highlighter-Native-Setup-$version-x64.exe"
$dist = Join-Path $repo 'dist'
$destination = Join-Path $dist $name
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
try {
    $env:NSISDIR = $nsisRoot
    $null = New-Item -ItemType Directory -Path $payload
    $files = [ordered]@{
        'highlighter-host.exe' = 'target/release/highlighter-host.exe'
        'highlighter-native.exe' = 'target/release/highlighter-native.exe'
        'selection-toolbar.exe' = 'target/release/selection-toolbar.exe'
        'Highlighter-Native.ico' = 'apps/host/assets/Highlighter-Native.ico'
        '使用说明.txt' = 'docs/tools-guide.txt'
        'LICENSE-GPUI' = 'apps/ui/LICENSE-GPUI'
    }
    foreach ($file in $files.GetEnumerator()) {
        $source = Join-Path $repo $file.Value
        [IO.File]::Copy($source, (Join-Path $payload $file.Key))
    }
    & (Join-Path $PSScriptRoot 'collect-notices.ps1') -OutputDirectory $payload
    $inputs = @(Get-ChildItem -LiteralPath $payload -File)
    if ($inputs.Count -ne $files.Count + 1) { throw 'Unexpected payload contents.' }
    $size = [math]::Ceiling(($inputs | Measure-Object Length -Sum).Sum / 1KB)
    & $Makensis /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DREVISION=$revision" "/DSIZE_KB=$size" "/DPAYLOAD=$payload" "/DDESTINATION=$stage" (Join-Path $PSScriptRoot 'HighlighterNative.nsi')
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
    $hash = (Get-FileHash -LiteralPath $stage -Algorithm SHA256).Hash.ToLowerInvariant()
    $null = [IO.Directory]::CreateDirectory($dist)
    if ((Get-Item -LiteralPath $dist).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Refusing to publish to a redirected dist directory.'
    }
    [IO.File]::Copy($stage, $destination)
    $checksum = [IO.File]::Open("$destination.sha256", [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try {
        $checksum.Write([Text.Encoding]::ASCII.GetBytes("$hash  $name" + [Environment]::NewLine))
    } finally {
        $checksum.Dispose()
    }
    Write-Host "$($item.VersionInfo.ProductName) $($item.VersionInfo.ProductVersion), $($item.Length) bytes"
    if ($VerifyPayload) { Write-Host "Verified $($inputs.Count) payload hashes." }
    Write-Host "$hash  $destination"
} finally {
    $env:NSISDIR = $oldNsis
    $folder = Get-Item -LiteralPath $work -Force
    if ($folder.Parent.FullName -eq $repo -and $folder.Name -match '^\.tmp-setup-[0-9a-f]{32}$' -and
        !($folder.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $folder.FullName -Force -Recurse
    }
}
