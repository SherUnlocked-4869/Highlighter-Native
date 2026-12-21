#requires -Version 7.2
# No compiler, product, installer, registry or dist operations.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-info.ps1')

function Assert-Condition([bool] $Condition, [string] $Failure) {
    if (!$Condition) { throw $Failure }
}
function Assert-Rejected([scriptblock] $Attempt, [string] $Expected) {
    try { & $Attempt } catch {
        if ($_.Exception.Message -like "$Expected*") { return }
        throw
    }
    throw "Expected rejection: $Expected"
}

$when = [datetime]'2026-12-19T18:00:00'
$source = @{ commit = '330b67a'; state = 'clean' }
$first = New-NativeBuild '0.9.3' $source $when @()
$second = New-NativeBuild '0.9.3' $source $when @(
    '0.9.3-legacy', '0.9.4-20261219.1800.65535', "0.9.3-$($first.number)"
)
Assert-Condition ($first.stamp -ceq '0.9.3|20261219.1800.00001|330b67a|clean') 'Bad initial build.'
Assert-Condition ($second.stamp -ceq '0.9.3|20261219.1800.00002|330b67a|clean') 'Repeated minute reused a revision.'
$source.state = 'dirty'
$last = New-NativeBuild '0.9.3' $source $when @('0.9.3-20261220.1900.65534')
Assert-Condition ($last.revision -eq 65535 -and $last.sourceState -ceq 'dirty') 'Clock rollback lost the last revision.'
Assert-Rejected { New-NativeBuild '0.9.3' $source $when @("0.9.3-$($last.number)") } 'No Windows file revision'
Assert-Rejected { New-NativeBuild '0.9.65536' $source $when @() } 'Invalid build identity'
Assert-Rejected { New-NativeBuild '0.9.3' @{commit='invalid/path';state='dirty'} $when @() } 'Invalid build identity'
$unknown = New-NativeBuild '0.9.3' @{commit='unknown';state='unknown'} $when @()
Assert-Condition ($unknown.stamp.EndsWith('|unknown|unknown')) 'A missing Git checkout must stay unknown.'

$info = [pscustomobject]@{
    ProductVersion = '0.9.3'
    FileVersion = '0.9.3.2'
    FilePrivatePart = 2
    Comments = $second.stamp
}
Assert-NativeVersion $info $second
Assert-Rejected { Assert-NativeVersion $info $first } 'File version or build identifier mismatch'
$info.Comments = $first.stamp
Assert-Rejected { Assert-NativeVersion $info $second } 'File version or build identifier mismatch'
$info.Comments = $second.stamp
$info.FilePrivatePart = 1
Assert-Rejected { Assert-NativeVersion $info $second } 'File version or build identifier mismatch'

$sha = 'ab' * 32
$receipt = New-NativeManifest $second 42 $sha $false
$copy = $receipt | ConvertTo-Json -Depth 4 | ConvertFrom-Json
Assert-Condition ($copy.build.number -ceq $second.number -and $copy.build.revision -eq 2 -and
    $copy.build.sourceCommit -ceq $second.sourceCommit -and $copy.build.sourceState -ceq 'clean' -and
    $copy.fileVersion -ceq '0.9.3.2' -and $copy.sha256 -ceq $sha -and $copy.bytes -eq 42 -and
    $copy.file -ceq 'Highlighter-Native-Setup-0.9.3-x64.exe' -and !$copy.payloadVerified) 'Unexpected archive manifest.'
Assert-Rejected { New-NativeManifest $first 42 'invalid' $true } 'Invalid Setup receipt'

# Check the wiring without executing the packaging entry point.
$script = Join-Path $PSScriptRoot 'build.ps1'
$tokens = $null
$errors = $null
$null = [Management.Automation.Language.Parser]::ParseFile($script, [ref] $tokens, [ref] $errors)
if ($errors) { throw ($errors -join [Environment]::NewLine) }
$entry = Get-Content -LiteralPath $script -Raw -Encoding utf8
$installer = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'HighlighterNative.nsi') -Raw -Encoding utf8
Assert-Condition ($entry.Contains('"/DBUILD_STAMP=$($build.stamp)"') -and
    $entry.Contains('"/DREVISION=$revision"') -and
    $installer.Contains('VIProductVersion "${VERSION}.${REVISION}"') -and
    $installer.Contains('VIAddVersionKey "Comments" "${BUILD_STAMP}"') -and
    $installer.Contains('VIAddVersionKey "ProductVersion" "${VERSION}"') -and
    $installer.Contains('!insertmacro MUI_PAGE_DIRECTORY')) 'NSIS metadata or directory page changed.'
Assert-Condition ($entry.Contains("'LICENSE' = 'LICENSE'") -and
    $installer.Contains('!insertmacro ${OP} "LICENSE"')) 'Project LICENSE is missing from the Setup payload or file macro.'
'Build identity, revision bounds, mismatch rejection, receipt and static setup checks passed.'
