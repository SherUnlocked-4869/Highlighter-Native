#Requires -Version 7.0
# Optional GPUI TestPlatform checks. Use -AllowFetch only when the optional
# gpui/test-support crates are not yet in the current Cargo cache.
# -Suite Recording or All requires ffmpeg.exe on PATH. Only generated media
# is opened. The test UI does not capture a display, microphone or speaker.
[CmdletBinding()]
param(
    [switch]$AllowFetch,
    [ValidateSet('Todo', 'Recording', 'QR', 'Search', 'Clipboard', 'Gallery', 'Inspection', 'Review', 'Shortcuts', 'Motion', 'Transitions', 'Popups', 'PopupTime', 'FrameTime', 'Controls', 'All')]
    [string]$Suite = 'Todo'
)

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
$shared = $shared -replace '(?m)^embed-resource = .+$', ''
$package = $package.Replace('name = "highlighter-native"', 'name = "todo-view-tests"')
$package = $package.Replace('gpui.workspace = true', 'gpui = { workspace = true, features = ["test-support"] }')
$package = $package.Replace('path = "../host"', 'path = "../apps/host", features = ["ui-test-fixtures"]')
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
$previousClip = $env:HN_RECORDING_TEST_CLIP
try {
    $path = Join-Path $scratch 'Cargo.toml'
    Copy-Item -LiteralPath (Join-Path $root 'Cargo.lock') -Destination $scratch
    Set-Content -LiteralPath $path -Value $manifest -Encoding utf8NoBOM
    Set-Content -LiteralPath (Join-Path $scratch 'view-tests.rs') -Encoding utf8NoBOM -Value 'fn main() { println!("cargo:rustc-cfg=todo_view_tests"); }'
    $flags = @()
    if (!$AllowFetch) { $flags += '--offline' }
    $testFlags = @()
    $filters = @()
    if ($Suite -in 'FrameTime', 'PopupTime') {
        $flags += '--release', '--no-default-features'
        $testFlags += '--ignored', '--nocapture'
        if ($Suite -eq 'PopupTime') {
            $filters += 'home::fixture::latency::popup_frame_times'
            $filters += 'home::controls::fixture::picker_frame_times'
        } else {
            $filters += 'home::fixture::latency::page_frame_times'
        }
    }
    if ($Suite -in 'Todo', 'All') { $filters += 'todo::fixture::' }
    if ($Suite -in 'QR', 'All') { $filters += 'qr::fixture::' }
    if ($Suite -in 'Search', 'All') { $filters += 'local_search::fixture::' }
    if ($Suite -in 'Clipboard', 'All') { $filters += 'clipboard::fixture::' }
    if ($Suite -in 'Clipboard', 'Popups', 'All') { $filters += 'clipboard::paste::feedback::tests::' }
    if ($Suite -in 'Gallery', 'All') { $filters += 'home::shots::fixture::' }
    if ($Suite -in 'Inspection', 'All') {
        $filters += 'home::shots::index::inspection::fixture::'
        $filters += 'home::shots::pdf::width::fixture::'
    }
    if ($Suite -in 'Review', 'All') { $filters += 'review::fixture::' }
    if ($Suite -in 'Shortcuts', 'All') { $filters += 'home::recorder::diagnostics::fixture::' }
    if ($Suite -in 'Motion', 'Transitions', 'Controls', 'All') {
        $filters += 'home::battery::fixture::'
        $filters += 'home::models::loading::fixture::'
        $filters += 'motion::fixture::'
    }
    if ($Suite -in 'Transitions', 'Controls', 'All') {
        $filters += 'home::usage::queries::fixture::'
    }
    if ($Suite -eq 'Transitions') {
        $filters += 'home::recording::fixture::targets::'
        $filters += 'home::fixture::transitions::'
        $filters += 'home::local_search::fixture::missing_names_and_long_rules'
        $filters += 'home::ocr::fixture::runtime_hints_coalesce'
        $filters += 'home::shots::fixture::history_entry_'
        $filters += 'local_search::fixture::opening_keeps_the_initial_answer'
        $filters += 'local_search::fixture::identical_service_retries'
        $filters += 'local_search::fixture::query_and_footer_targets'
        $filters += 'clipboard::fixture::archive_startup_'
        $filters += 'clipboard::fixture::archive_failure_and_disconnection'
        $filters += 'clipboard::fixture::replacing_a_quick_filter'
        $filters += 'clipboard::fixture::slow_search_reports_work'
    }
    if ($Suite -eq 'Popups') {
        $filters += 'home::controls::fixture::'
        $filters += 'home::delay::fixture::'
        $filters += 'home::fixture::transitions::popups::'
        $filters += 'home::shots::fixture::narrow_preview'
        $filters += 'local_search::fixture::holding_'
        $filters += 'clipboard::fixture::image_menu_'
        $filters += 'todo::fixture::toolbar_menus_'
        $filters += 'todo::fixture::widget_and_quick'
        $filters += 'todo::fixture::tag_and_sort_'
        $filters += 'todo::fixture::lists::composer_list_popup'
        $filters += 'todo::fixture::picker::'
    }
    if ($Suite -in 'Motion', 'All') {
        $filters += 'todo::widget::dock::tests::'
        $filters += 'todo::widget::slide::tests::'
    }
    if ($Suite -eq 'Motion') {
        $filters += 'home::controls::fixture::nested_page_transitions'
        $filters += 'motion::transitions_are_monotonic'
    }
    if ($Suite -in 'Controls', 'All') {
        $filters += 'answer::fixture::'
        $filters += 'home::controls::fixture::'
        $filters += 'home::fixture::'
        $filters += 'home::local_search::fixture::'
        $filters += 'home::ocr::fixture::'
        $filters += 'home::capture::fields::fixture::'
        $filters += 'home::delay::fixture::'
        $filters += 'home::usage::view::prices::fixture::'
        $filters += 'home::usage::view::range::fixture::'
        $filters += 'document::fixture::'
        $filters += 'split::fixture::'
    }
    if ($Suite -in 'Recording', 'All') {
        $filters += 'home::recording::fixture::'
        $ffmpeg = (Get-Command ffmpeg.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
        $env:HN_RECORDING_TEST_CLIP = Join-Path $scratch 'silent-cuts.mp4'
        & $ffmpeg -hide_banner -loglevel error -nostdin -n -f lavfi -i 'color=c=blue:s=96x64:r=12:d=8' -f lavfi -i 'sine=frequency=1000:duration=0.1,adelay=3000:all=1,apad=whole_dur=8' -c:a aac -c:v mpeg4 -t 8 $env:HN_RECORDING_TEST_CLIP
        if ($LASTEXITCODE -ne 0) { throw 'Could not create synthetic recording fixture.' }
    }
    & cargo test --manifest-path $path --target-dir $target -j 5 @flags --bin todo-view-tests -- @filters @testFlags --test-threads=1 --format pretty |
        Tee-Object -Variable results
    if ($LASTEXITCODE -ne 0) {
        throw 'GPUI checks failed. Check the test output and optional test dependencies.'
    }
    # Cargo succeeds if a renamed module no longer matches its filter. A
    # missing suite must also be visible when other suites in All passed.
    if ($Suite -eq 'FrameTime') {
        if (($results -like 'frame_us,[0-9]*').Count -ne 20 -or !($results -like 'test result: ok. 1 passed*')) {
            throw 'Expected a complete timing table for 20 pages.'
        }
        return
    }
    if ($Suite -eq 'PopupTime') {
        foreach ($name in 'picker', 'search', 'delay', 'drawer') {
            foreach ($phase in 'open', 'next_four', 'escape', 'after_escape') {
                if (!($results -like "gpui_popup_us,$name,$phase,*")) {
                    throw "Missing popup timings for $name $phase."
                }
            }
        }
        if (!($results -like 'test result: ok. 2 passed*')) {
            throw 'Expected both popup timing tests to pass.'
        }
        return
    }
    foreach ($filter in $filters) {
        if (-not ($results -like "test $filter* ... ok*")) {
            throw "No passing GPUI checks found for $filter"
        }
    }
} finally {
    $env:HN_RECORDING_TEST_CLIP = $previousClip
    # No recursion. Only files generated in this unique test workspace.
    foreach ($leaf in @('view-tests.rs', 'Cargo.toml', 'Cargo.lock', 'silent-cuts.mp4')) {
        $file = Join-Path $scratch $leaf
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
    [System.IO.Directory]::Delete($scratch, $false)
}
