# Dot-source this (". ./scripts/env.ps1") before cargo. If a shared toolchain folder `rust-tools`
# (rustup + cargo registry + w64devkit) sits next to this repo it is used, and build output is cached
# in a sibling `rust-target-dxf` folder so dependencies compile once and later builds are incremental.
# Without it (or on CI) your normal rustup/cargo setup is used unchanged.

$repoRoot = Split-Path -Parent $PSScriptRoot
$work = Split-Path -Parent $repoRoot
$tools = Join-Path $work 'rust-tools'
if (Test-Path -LiteralPath (Join-Path $tools 'cargo\bin\cargo.exe')) {
    $env:RUSTUP_HOME = Join-Path $tools 'rustup'
    $env:CARGO_HOME = Join-Path $tools 'cargo'
    $env:PATH = (Join-Path $tools 'cargo\bin') + ';' + $env:PATH
    $gnuGcc = Join-Path $env:RUSTUP_HOME 'toolchains\1.99.0-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\x86_64-w64-mingw32-gcc.exe'
    if (Test-Path -LiteralPath $gnuGcc) { $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $gnuGcc }
    if (-not $env:CI) { $env:CARGO_TARGET_DIR = Join-Path $work 'rust-target-dxf' }
}
$devkit = Join-Path $tools 'w64devkit\bin'
if (Test-Path -LiteralPath $devkit) { $env:PATH = $devkit + ';' + $env:PATH }

# Keep local folder names (and so your Windows user name) out of the exe: rustc embeds source paths
# for panic messages. Later prefixes win, so the most specific mapping comes last.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$remap = @(
    "--remap-path-prefix=$($env:USERPROFILE)=~",
    "--remap-path-prefix=$work=.",
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$repoRoot=dxf-viewer"
)
$env:CARGO_ENCODED_RUSTFLAGS = ($remap -join [char]0x1f)
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
