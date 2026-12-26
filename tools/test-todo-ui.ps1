#Requires -Version 7.0
# Optional GPUI TestPlatform checks. Use -AllowFetch only when the optional
# gpui/test-support crates are not yet in the current Cargo cache.
[CmdletBinding()]
param([switch]$AllowFetch)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
$shared = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
$package = Get-Content -LiteralPath (Join-Path $root 'apps/ui/Cargo.toml') -Raw
$start = $shared.IndexOf('[workspace.package]')
if ($start -lt 0 -or !$shared.Contains('path = "crates/platform-win"') -or
    !$package.Contains('gpui.workspace = true') -or !$package.Contains('path = "../host"') -or
    !$package.Contains('build = "../windows-icon.rs"')) {
    throw 'The UI manifests changed. Update the isolated test target before running it.'
}

# Use the product entry source and the same dependency versions. Only the
# scratch manifest enables GPUI test support. Keeping that feature in the
# regular workspace would require extra packages even for offline builds.
$shared = $shared.Substring($start).Replace('path = "crates/platform-win"', 'path = "../crates/platform-win"')
$shared = $shared.Replace('license-file = "LICENSE"', 'license-file = "../LICENSE"')
$package = $package.Replace('name = "highlighter-native"', 'name = "todo-view-tests"')
$package = $package.Replace('gpui.workspace = true', 'gpui = { workspace = true, features = ["test-support"] }')
$package = $package.Replace('path = "../host"', 'path = "../apps/host"')
$package = $package.Replace('build = "../windows-icon.rs"', 'build = "view-tests.rs"')
$package = $package.Replace('embed-resource.workspace = true', '')
$manifest = @"
[workspace]
resolver = "3"

$shared

$package

[[bin]]
name = "todo-view-tests"
path = "../apps/ui/src/main.rs"
"@

$scratch = Join-Path $root ('.tmp-todo-view-tests-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -Path $scratch -ItemType Directory
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
try {
    $path = Join-Path $scratch 'Cargo.toml'
    Copy-Item -LiteralPath (Join-Path $root 'Cargo.lock') -Destination $scratch
    Set-Content -LiteralPath $path -Value $manifest -Encoding utf8NoBOM
    Set-Content -LiteralPath (Join-Path $scratch 'view-tests.rs') -Encoding utf8NoBOM -Value 'fn main() { println!("cargo:rustc-cfg=todo_view_tests"); }'
    $flags = @()
    if (!$AllowFetch) { $flags += '--offline' }
    & cargo test --manifest-path $path --target-dir $target -j 5 @flags --bin todo-view-tests -- 'todo::fixture::' --test-threads=1
    if ($LASTEXITCODE -ne 0) {
        throw 'GPUI task checks failed. For missing test-only dependencies, rerun with -AllowFetch.'
    }
} finally {
    # No recursion: only our generated manifest, build helper and lock.
    foreach ($leaf in @('view-tests.rs', 'Cargo.toml', 'Cargo.lock')) {
        $file = Join-Path $scratch $leaf
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
    [System.IO.Directory]::Delete($scratch, $false)
}
