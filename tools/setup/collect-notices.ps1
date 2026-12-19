#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateNotNullOrEmpty()]
    [string] $OutputDirectory,
    [ValidateCount(4, 4)]
    [object[]] $OcrFiles,
    [AllowNull()]
    [object] $Ffmpeg = $null
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$outputRoot = [IO.Path]::GetFullPath($OutputDirectory, $repo)
$relative = [IO.Path]::GetRelativePath($repo, $outputRoot)
if ($relative -notmatch '^\.tmp[^\\/:]*(?:[\\/]|$)' -or $relative.Contains(':')) {
    throw 'OutputDirectory must be inside a repository .tmp* directory.'
}
$current = $repo
foreach ($part in ($relative -split '[\\/]')) {
    if (!$part) { continue }
    $current = Join-Path $current $part
    if ((Test-Path -LiteralPath $current) -and
        ((Get-Item -Force -LiteralPath $current).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'OutputDirectory must not traverse a junction or symbolic link.'
    }
}
$destination = Join-Path $outputRoot 'THIRD-PARTY-NOTICES.txt'
if (Test-Path -LiteralPath $destination) { throw 'The notice file already exists.' }

$utf8 = [Text.UTF8Encoding]::new($false, $true)
function Read-Utf8Text([string] $Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    try { return $utf8.GetString($bytes) }
    catch {
        # rav1e 0.8.1 PATENTS ships Windows-1252 curly quotes instead of UTF-8.
        return [Text.Encoding]::GetEncoding(1252).GetString($bytes)
    }
}
$target = 'x86_64-pc-windows-msvc'
$workspaces = @(
    @{ Directory = $repo; Roots = @('highlighter-host', 'highlighter-native', 'highlighter-battery', 'paste-lab') }
    @{ Directory = (Join-Path $repo 'apps/ocr'); Roots = @('highlighter-ocr') }
)
$roots = @()
$packages = @{}
# The OCR helper is its own Cargo workspace. Match each release tree to
# its own lockfile before merging common third-party package identities.
foreach ($workspace in $workspaces) {
    $roots += $workspace.Roots
    $lock = [IO.File]::ReadAllText((Join-Path $workspace.Directory 'Cargo.lock'), $utf8)
    $locked = @{}
    foreach ($entry in [regex]::Matches($lock, '(?m)^name = "([^"]+)"\r?\nversion = "([^"]+)"')) {
        $locked[$entry.Groups[1].Value + ' v' + $entry.Groups[2].Value] = $true
    }
    Push-Location -LiteralPath $workspace.Directory
    try {
        $raw = cargo metadata --locked --offline --format-version 1 --filter-platform $target
        if ($LASTEXITCODE -ne 0) { throw 'Offline Cargo metadata unavailable.' }
        $metadata = ($raw -join [Environment]::NewLine) | ConvertFrom-Json -AsHashtable -Depth 100
        $argsTree = @('tree', '--locked', '--offline', '--target', $target, '--color', 'never',
            '--prefix', 'none', '--format', '{p}', '--edges', 'normal,no-proc-macro')
        foreach ($root in $workspace.Roots) { $argsTree += '-p', $root }
        $tree = cargo @argsTree
        if ($LASTEXITCODE -ne 0) { throw 'Offline Cargo dependency tree unavailable.' }
    } finally {
        Pop-Location
    }
    $selected = @{}
    foreach ($line in $tree) {
        if (!$line.Trim()) { continue }
        if ($line -notmatch '^([\w-]+ v\S+)(?:\s|$)' -or !$locked[$Matches[1]]) {
            throw 'A dependency could not be matched to Cargo.lock.'
        }
        $selected[$Matches[1]] = $true
    }
    $found = @{}
    foreach ($package in $metadata.packages) {
        $key = "$($package.name) v$($package.version)"
        if (!$selected.ContainsKey($key)) { continue }
        if ($found.ContainsKey($key)) { throw "Ambiguous package source for $key." }
        $found[$key] = $true
        if ($package.id -in $metadata.workspace_members) { continue }
        if ($packages.ContainsKey($key) -and $packages[$key].id -cne $package.id) {
            throw "Inconsistent package sources across workspaces for $key."
        }
        $packages[$key] = $package
    }
    if ($selected.Count -ne $found.Count -or !$selected.Count) { throw 'Incomplete Cargo metadata.' }
}

$index = [Text.StringBuilder]::new()
$texts = [Collections.Generic.List[string]]::new()
$ids = [Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
$missing = [Collections.Generic.List[string]]::new()
$licenseDir = Join-Path $PSScriptRoot 'licenses'
$manifest = Join-Path $licenseDir 'sources.json'
$mirrors = if (Test-Path -LiteralPath $manifest -PathType Leaf) {
    [IO.File]::ReadAllText($manifest, $utf8) | ConvertFrom-Json -AsHashtable
} else { @{} }

function Add-NoticeText([string] $Name, [string] $Content) {
    $body = $Content.ReplaceLineEndings([Environment]::NewLine).TrimEnd([char[]](13, 10))
    if ([string]::IsNullOrWhiteSpace($body)) { throw "Empty attribution text in $Name." }
    if (!$ids.ContainsKey($body)) {
        $texts.Add($body)
        $ids.Add($body, $texts.Count)
    }
    [void]$index.AppendLine(('  [{0:D3}] {1}' -f $ids[$body], $Name))
}

[void]$index.AppendLine('Highlighter Native - Third-party notices')
[void]$index.AppendLine(($roots -join ', ') + " ($target)")
[void]$index.AppendLine('Cargo default features, normal dependencies. Identical texts appear once.')
[void]$index.AppendLine('The package index references the numbered documents below.')
[void]$index.AppendLine()
[void]$index.AppendLine('Adapted from gpui 0.3.0 examples/input.rs, Zed Industries (Apache-2.0).')
[void]$index.AppendLine('Local changes include the Win32 keymap, focus, styling, search, scrolling and IME.')
Add-NoticeText 'LICENSE-GPUI' ([IO.File]::ReadAllText((Join-Path $repo 'apps/ui/LICENSE-GPUI'), $utf8))
[void]$index.AppendLine()
[void]$index.AppendLine('Provider artwork from @lobehub/icons-static-svg 1.107.0. https://github.com/lobehub/lobe-icons')
[void]$index.AppendLine('All brand names and marks belong to their respective owners.')
Add-NoticeText 'Lobe Icons (MIT)' ([IO.File]::ReadAllText((Join-Path $repo 'apps/ui/assets/providers/LICENSE-LobeHub.txt'), $utf8))
[void]$index.AppendLine()
[void]$index.AppendLine('highlighter-battery.exe (GPL-3.0-only). Modified reader source in battery-source.zip.')
[void]$index.AppendLine('Octans, copyright s0ng1v and contributors. https://github.com/s0ng1v/Octans/tree/b10bd62942f56a7d76ed52123fd832ada8dccb61')
[void]$index.AppendLine('X-Battery, copyright youmikk and contributors. https://github.com/youmikk/X-Battery/tree/f625d449e2becc048fb59c9f2f40f23a80ae8b72')
Add-NoticeText 'Octans and X-Battery (GPL-3.0-only)' ([IO.File]::ReadAllText((Join-Path $repo 'apps/battery-reader/Octans.LICENSE'), $utf8))
[void]$index.AppendLine()
[void]$index.AppendLine('Index-Translate local relay protocol, bilibili/Index-Translate (Apache-2.0).')
[void]$index.AppendLine('https://github.com/bilibili/Index-Translate/blob/9aff74ca50c60873916f99269b10cd0d79237b4a/inference/llm/call_api.py')
[void]$index.AppendLine('Highlighter Native reimplements run_proxy_server in Rust using Winsock and WinHTTP.')
[void]$index.AppendLine('Changes include bounded request buffering, streaming and host-managed startup and shutdown.')
[void]$index.AppendLine('The model and the cloud service are operated separately by Bilibili.')
$apache = [IO.File]::ReadAllText((Join-Path $licenseDir 'Index-Translate-LICENSE.txt'), $utf8)
Add-NoticeText 'Index-Translate LICENSE' $apache

if (!$OcrFiles) {
    $OcrFiles = [IO.File]::ReadAllText((Join-Path $repo 'apps/ocr/resources.json'), $utf8) |
        ConvertFrom-Json -AsHashtable
}
[void]$index.AppendLine()
[void]$index.AppendLine('PaddleOCR PP-OCRv4 mobile models distributed by RapidOCR (Apache-2.0).')
[void]$index.AppendLine('https://www.modelscope.cn/models/RapidAI/RapidOCR/tree/master/onnx/PP-OCRv4')
Add-NoticeText 'RapidOCR model license (Apache-2.0)' $apache
[void]$index.AppendLine('Microsoft ONNX Runtime for Windows x64 (MIT).')
[void]$index.AppendLine('https://github.com/microsoft/onnxruntime')
[void]$index.AppendLine('See hl-ort-LICENSE.txt and hl-ort-ThirdPartyNotices.txt in the installation directory.')
[void]$index.AppendLine('The model files and runtime DLL are renamed without changing their contents.')
foreach ($resource in $OcrFiles) {
    [void]$index.AppendLine("  $($resource.source) -> $($resource.name)    SHA-256 $($resource.sha256)")
}
if ($null -ne $Ffmpeg) {
    if ($Ffmpeg -isnot [Collections.IDictionary] -or
        $Ffmpeg['version'] -isnot [string] -or [string]::IsNullOrWhiteSpace($Ffmpeg.version) -or
        $Ffmpeg['license'] -isnot [string] -or [string]::IsNullOrWhiteSpace($Ffmpeg.license) -or
        $Ffmpeg['source_url'] -isnot [string] -or $Ffmpeg['source_url'] -notmatch '^https://' -or
        $Ffmpeg['binary'] -isnot [Collections.IDictionary] -or
        $Ffmpeg['notices'] -isnot [array]) {
        throw 'Invalid FFmpeg attribution data.'
    }
    [void]$index.AppendLine()
    [void]$index.AppendLine("FFmpeg $($Ffmpeg.version) ($($Ffmpeg.license))")
    [void]$index.AppendLine($Ffmpeg.source_url)
    [void]$index.AppendLine('Bundled unmodified as ffmpeg.exe in the installation directory.')
    [void]$index.AppendLine("  $($Ffmpeg.binary.source) -> ffmpeg.exe    SHA-256 $($Ffmpeg.binary.sha256)")
    foreach ($notice in $Ffmpeg.notices) {
        if ($notice -isnot [Collections.IDictionary] -or
            $notice['name'] -isnot [string] -or $notice['source'] -isnot [string] -or
            $notice['sha256'] -isnot [string] -or
            $notice.name -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.-]*\z') {
            throw 'Invalid FFmpeg notice entry.'
        }
        [void]$index.AppendLine("  $($notice.source) -> $($notice.name)    SHA-256 $($notice.sha256)")
    }
    [void]$index.AppendLine('See the listed FFmpeg notice files in the installation directory.')
}

$options = [IO.EnumerationOptions]::new()
$options.RecurseSubdirectories = $true
$options.AttributesToSkip = [IO.FileAttributes]::ReparsePoint
$options.IgnoreInaccessible = $false
$count = 0
foreach ($key in ($packages.Keys | Sort-Object)) {
    $package = $packages[$key]
    $count++
    $dir = [IO.Path]::GetDirectoryName($package.manifest_path)
    $license = if ($package.license) { $package.license } else { 'No license expression declared' }
    [void]$index.AppendLine()
    [void]$index.AppendLine("$key    $license")
    if ($package.authors.Count) {
        [void]$index.AppendLine('  Cargo authors - ' + ($package.authors -join ', '))
    }
    $files = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    $sources = [Collections.Generic.List[string]]::new()
    if ($package.license_file) {
        [void]$files.Add([IO.Path]::GetFullPath($package.license_file, $dir))
    }
    foreach ($path in [IO.Directory]::EnumerateFiles($dir, '*', $options)) {
        $local = [IO.Path]::GetRelativePath($dir, $path).Replace('\', '/')
        if ($local -match '^(tests?|benches|examples|fixtures)/') { continue }
        $name = [IO.Path]::GetFileName($path)
        if ($name -match '^(LICEN[CS]ES?|UNLICENSE|COPYING|COPYRIGHTS?|NOTICES?|AUTHORS|ATTRIBUTIONS?|PATENTS|THIRD[-_ .]?PARTY)(?:[-_. ]|$)' -or
            $local -match '^licenses?/') {
            [void]$files.Add($path)
        } elseif ($local -match '^src/.*\.rs$') {
            $sources.Add($path)
        }
    }
    $hasLicense = $false
    foreach ($path in $files) {
        $name = [IO.Path]::GetRelativePath($dir, $path).Replace('\', '/')
        if ($name -match '^\.\./' -or [IO.Path]::IsPathRooted($name)) {
            throw "Out-of-package attribution file in $key."
        }
        Add-NoticeText $name (Read-Utf8Text $path)
        if ($name -match '^(LICEN[CS]ES?|COPYING|UNLICENSE)(?:[-_. /]|$)' -or
            ($package.license_file -and $path -eq [IO.Path]::GetFullPath($package.license_file, $dir))) {
            $hasLicense = $true
        }
    }
    if (!$hasLicense) {
        # Workspace-level upstream licenses may be absent from the published
        # crate. Only use a bundled copy for its exact Cargo repository and
        # publication revision. URLs are attribution data, never fetched here.
        $vcsFile = Join-Path $dir '.cargo_vcs_info.json'
        if (Test-Path -LiteralPath $vcsFile -PathType Leaf) {
            $vcs = [IO.File]::ReadAllText($vcsFile, $utf8) | ConvertFrom-Json -AsHashtable
            if ($vcs['git'] -and $vcs.git['sha1'] -match '^[a-f0-9]{40}$' -and $package.repository -match '^https://') {
                $revision = $vcs.git.sha1
                [void]$index.AppendLine("  Cargo repository $($package.repository) @ $revision")
                $origin = $package.repository.Replace('https://github.com/', 'https://raw.githubusercontent.com/')
                foreach ($bundle in $mirrors.GetEnumerator()) {
                    $url = $bundle.Value.packages[$key]
                    if ($url -cne "$origin/$revision") { continue }
                    $hasLicense = $bundle.Value.sha256.Count -gt 0
                    foreach ($name in ($bundle.Value.sha256.Keys | Sort-Object)) {
                        if ($bundle.Key -notmatch '^[\w-]+$' -or $name -notmatch '^LICENSE[\w.-]*$') {
                            throw 'Invalid attribution file name.'
                        }
                        $path = Join-Path $licenseDir "$($bundle.Key)-$name.txt"
                        if (!(Test-Path -LiteralPath $path -PathType Leaf)) {
                            $hasLicense = $false
                            continue
                        }
                        $content = [IO.File]::ReadAllBytes($path)
                        $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($content))
                        if ($digest -ne $bundle.Value.sha256[$name]) { throw "License checksum mismatch for $key $name." }
                        Add-NoticeText "$url/$name" ($utf8.GetString($content))
                    }
                    break
                }
            }
        }
        if (!$hasLicense) {
            $missing.Add($key)
            [void]$index.AppendLine('  Standalone license files missing or incomplete. Upstream review required.')
            if ($license -ceq 'MIT') {
                # The manifest is authoritative for the license identifier.
                # Distinguish the standard terms from a vendor-supplied notice.
                Add-NoticeText 'Standard MIT terms for the declared SPDX identifier' @'
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
'@
            }
        }
        # Preserve existing copyright headers without turning Cargo author
        # names into copyright statements or substituting another crate's terms.
        $headers = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        foreach ($source in $sources) {
            $header = [Text.StringBuilder]::new()
            foreach ($line in [IO.File]::ReadLines($source, $utf8)) {
                if ($line -notmatch '^(?://(?: |$)|\s*$)') { break }
                [void]$header.AppendLine(($line -replace '^// ?', ''))
            }
            $value = $header.ToString().Trim()
            if ($value -match 'copyright|©') { [void]$headers.Add($value) }
        }
        foreach ($header in $headers) { Add-NoticeText 'Source file header' $header }
    }
}

[void]$index.AppendLine()
[void]$index.AppendLine('License and attribution texts')
for ($i = 0; $i -lt $texts.Count; $i++) {
    [void]$index.AppendLine()
    [void]$index.AppendLine(('=== [{0:D3}] ===' -f ($i + 1)))
    [void]$index.AppendLine($texts[$i])
}
$result = $index.ToString()
if ($result -match '(?i)[a-z]:[\\/](?:Users|workspace)[\\/]|file:///' -or
    $result.Contains($repo, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Local path detected in the generated notices.'
}
[void][IO.Directory]::CreateDirectory($outputRoot)
$stream = [IO.File]::Open($destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
try {
    $bytes = $utf8.GetBytes($result)
    $stream.Write($bytes, 0, $bytes.Length)
} finally {
    $stream.Dispose()
}
Write-Host "$count third-party crates, $($texts.Count) unique texts."
if ($missing.Count) { Write-Warning ('Missing standalone license files for ' + ($missing -join ', ')) }
