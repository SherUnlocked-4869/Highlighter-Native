# Dot-sourced by build.ps1 and the no-package contract tests. No work on import.
function Get-NativeSource([string] $Repo) {
    # Never export Git's raw status, branch name, paths or Git account data.
    $source = @{ commit = 'unknown'; state = 'unknown' }
    try {
        $root = & git -C $Repo rev-parse --show-toplevel 2>$null
        if ($LASTEXITCODE -or [IO.Path]::GetFullPath($root) -ne [IO.Path]::GetFullPath($Repo)) { return $source }
        $head = & git -C $Repo rev-parse --verify HEAD 2>$null
        if ($LASTEXITCODE -or $head -cnotmatch '^(?:[a-f0-9]{40}|[a-f0-9]{64})$') { return $source }
        $source.commit = $head.Substring(0, 12)
        $changes = & git -C $Repo status --porcelain=v1 --untracked-files=normal -- `
            apps crates tools .cargo Cargo.toml Cargo.lock rust-toolchain rust-toolchain.toml docs/tools-guide.txt 2>$null
        if (!$LASTEXITCODE) { $source.state = if ($changes) { 'dirty' } else { 'clean' } }
    } catch {
        # Archives exported without .git and builders without Git are supported.
    }
    return $source
}

function New-NativeBuild {
    param(
        [string] $Version,
        [Collections.IDictionary] $Source,
        [datetime] $When,
        [string[]] $Archives
    )
    if ($Version -cnotmatch '^[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}$' -or
        ($Version.Split('.') | Where-Object { [int]$_ -gt 65535 }) -or
        $Source.commit -cnotmatch '^(?:[a-f0-9]{7,12}|unknown)$' -or
        $Source.state -cnotin @('clean','dirty','unknown') -or
        ($Source.commit -ceq 'unknown' -and $Source.state -cne 'unknown')) {
        throw 'Invalid build identity.'
    }
    # The history is the counter. Use the highest revision for this product
    # version even if the wall clock moves backwards. Never silently wrap.
    $pattern = '^' + [regex]::Escape($Version) + '-[0-9]{8}\.[0-9]{4}\.([0-9]{5})$'
    $previous = 0
    foreach ($archive in $Archives) {
        if ($archive -cmatch $pattern) { $previous = [math]::Max($previous, [int]$Matches[1]) }
    }
    if ($previous -ge 65535) { throw 'No Windows file revision remains for this product version.' }
    $revision = $previous + 1
    $number = $When.ToString('yyyyMMdd.HHmm', [cultureinfo]::InvariantCulture) + '.' + $revision.ToString('D5')
    return [ordered]@{
        version = $Version
        number = $number
        revision = $revision
        sourceCommit = $Source.commit
        sourceState = $Source.state
        stamp = "$Version|$number|$($Source.commit)|$($Source.state)"
    }
}

function Start-NativeCompilation([string] $Repo, [Collections.IDictionary] $Build) {
    $old = $env:HL_NATIVE_BUILD
    Push-Location -LiteralPath $Repo
    try {
        $env:HL_NATIVE_BUILD = $Build.stamp
        $flags = @('build', '--locked', '--offline', '--release', '--target-dir', (Join-Path $Repo 'target'))
        $programs = @('highlighter-host', 'highlighter-native', 'highlighter-battery', 'selection-toolbar')
        $bins = foreach ($program in $programs) { '--bin'; $program }
        # Development builds include the secondary-display sample used by bench.
        & cargo @flags --no-default-features -p highlighter-host -p highlighter-native -p highlighter-battery -p paste-lab @bins
        if ($LASTEXITCODE) { throw "Release compilation failed ($LASTEXITCODE)." }
        & cargo @flags --manifest-path apps/ocr/Cargo.toml --bin highlighter-ocr
        if ($LASTEXITCODE) { throw "OCR compilation failed ($LASTEXITCODE)." }
    } finally {
        $env:HL_NATIVE_BUILD = $old
        Pop-Location
    }
}

function Assert-NativeVersion([object] $Info, [Collections.IDictionary] $Build) {
    if ($Info.ProductVersion -cne $Build.version -or
        $Info.FileVersion -cne "$($Build.version).$($Build.revision)" -or
        $Info.FilePrivatePart -ne $Build.revision -or
        $Info.Comments -cne $Build.stamp) {
        throw 'File version or build identifier mismatch. Refusing a mixed build.'
    }
}

function New-NativeManifest {
    param(
        [Collections.IDictionary] $Build,
        [long] $Length,
        [string] $Sha256,
        [bool] $Verified
    )
    if ($Length -le 0 -or $Sha256 -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid Setup receipt.' }
    [ordered]@{
        schemaVersion = 1
        version = $Build.version
        build = [ordered]@{
            number = $Build.number
            revision = $Build.revision
            sourceCommit = $Build.sourceCommit
            sourceState = $Build.sourceState
        }
        fileVersion = "$($Build.version).$($Build.revision)"
        file = "Highlighter-Native-Setup-$($Build.version)-x64.exe"
        bytes = $Length
        sha256 = $Sha256
        payloadVerified = $Verified
    }
}
