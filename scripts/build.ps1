# Build DXF Viewer: test, compile, package (portable zip), compile the NSIS installer and drop it into
# the local update folder so installed copies offer it as an update.
#
#   ./scripts/build.ps1                 full release build + installer, published to the update folder
#   ./scripts/build.ps1 -Fast           incremental build (no LTO) — quickest iteration loop
#   ./scripts/build.ps1 -Bump           increment the patch version first (needed for the app to see an update)
#   ./scripts/build.ps1 -Fast -Run      build and launch the exe directly, no installer
#   ./scripts/build.ps1 -Bump -GitHub   also create GitHub release vX.Y.Z (installed copies update from it)
#   -SkipTests  -NoInstaller  -NoPublish  -UpdateFolder <dir>
[CmdletBinding()]
param(
    [switch]$Fast,
    [switch]$Bump,
    [switch]$SkipTests,
    [switch]$NoInstaller,
    [switch]$NoPublish,
    [switch]$Run,
    [string]$UpdateFolder,
    [switch]$GitHub,
    [string]$GitHubRepo = 'sidewinderzz/dxf-viewer'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'env.ps1')
Push-Location -LiteralPath $repo
try {
    $cargoToml = Join-Path $repo 'Cargo.toml'
    $text = [IO.File]::ReadAllText($cargoToml)
    $m = [regex]::Match($text, '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"')
    if (-not $m.Success) { throw 'Could not find the package version in Cargo.toml.' }
    $version = "$($m.Groups[1].Value).$($m.Groups[2].Value).$($m.Groups[3].Value)"
    if ($Bump) {
        $version = "$($m.Groups[1].Value).$($m.Groups[2].Value).$([int]$m.Groups[3].Value + 1)"
        $text = $text.Substring(0, $m.Index) + "version = `"$version`"" + $text.Substring($m.Index + $m.Length)
        [IO.File]::WriteAllText($cargoToml, $text, [Text.UTF8Encoding]::new($false))
        $log = Join-Path $repo 'CHANGELOG.md'
        $changes = [IO.File]::ReadAllText($log)
        if ($changes -notmatch "(?m)^## $([regex]::Escape($version)) ") {
            $entry = "## $version - $(Get-Date -Format 'yyyy-MM-dd')`n- Development build.`n`n"
            $at = $changes.IndexOf('## ')
            $changes = if ($at -ge 0) { $changes.Insert($at, $entry) } else { $changes + "`n" + $entry }
            [IO.File]::WriteAllText($log, $changes, [Text.UTF8Encoding]::new($false))
        }
        Write-Host "Version bumped to $version"
    }

    $profileName = if ($Fast) { 'fast' } else { 'release' }
    if (-not $SkipTests) {
        & cargo test --workspace --profile $profileName
        if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }
    }
    & cargo build --profile $profileName
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed.' }

    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
    $exe = Join-Path $targetDir "$profileName\DXFView.exe"
    if (-not (Test-Path -LiteralPath $exe)) { throw "Built exe not found at $exe" }
    Write-Host ("Built {0} ({1:N1} MB)" -f $exe, ((Get-Item $exe).Length / 1MB))

    if ($Run) {
        Start-Process -FilePath $exe
        if ($NoInstaller -or $Fast) { return }
    }

    # ---- package
    $dist = Join-Path $repo 'dist'
    $stage = Join-Path $dist "DXF-Viewer-$version"
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    Copy-Item -LiteralPath $exe -Destination $stage
    foreach ($f in 'README.md', 'CHANGELOG.md', 'LICENSE') { Copy-Item -LiteralPath (Join-Path $repo $f) -Destination $stage }
    Copy-Item -LiteralPath (Join-Path $repo 'assets\fonts\OFL.txt') -Destination (Join-Path $stage 'Inter-font-OFL.txt')
    $hashes = Get-ChildItem -LiteralPath $stage -File | Sort-Object Name | ForEach-Object {
        "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $($_.Name)"
    }
    [IO.File]::WriteAllLines((Join-Path $stage 'SHA256SUMS.txt'), [string[]]$hashes, [Text.UTF8Encoding]::new($false))
    $zip = Join-Path $dist "DXF-Viewer-$version-portable.zip"
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -Force
    Write-Host "Portable: $zip"
    if ($NoInstaller) { return }

    # ---- installer
    $makensis = $env:NSIS_MAKENSIS
    if (-not $makensis) {
        $candidates = @(
            (Join-Path (Split-Path -Parent $repo) 'nsis-tools\nsis-3.12\makensis.exe'),
            'C:\Program Files (x86)\NSIS\makensis.exe',
            'C:\Program Files\NSIS\makensis.exe'
        )
        $found = Get-Command makensis.exe -ErrorAction SilentlyContinue
        if ($found) { $candidates = @($found.Source) + $candidates }
        $makensis = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
    if (-not $makensis) { throw 'NSIS not found. Install NSIS or set NSIS_MAKENSIS.' }
    $setup = Join-Path $dist "DXF-Viewer-$version-setup.exe"
    $icon = Join-Path $repo 'assets\generated\dxf.ico'
    & $makensis '/V2' "/DVERSION=$version" "/DBUNDLE_PATH=$stage" "/DOUTPUT_FILE=$setup" "/DICON=$icon" (Join-Path $repo 'installer\dxf-viewer.nsi')
    if ($LASTEXITCODE -ne 0) { throw 'NSIS compilation failed.' }
    Write-Host "Installer: $setup"

    # ---- publish to the local update folder (same folder the app checks)
    if (-not $NoPublish) {
        if (-not $UpdateFolder) {
            $settings = Join-Path $env:LOCALAPPDATA 'DXFViewer\update-settings.json'
            if (Test-Path -LiteralPath $settings) {
                $s = Get-Content -LiteralPath $settings -Raw | ConvertFrom-Json
                if ($s.folder) { $UpdateFolder = $s.folder }
            }
            if (-not $UpdateFolder) { $UpdateFolder = Join-Path $env:USERPROFILE 'Downloads\DXF-Viewer-Updates' }
        }
        New-Item -ItemType Directory -Path $UpdateFolder -Force | Out-Null
        Copy-Item -LiteralPath $setup -Destination $UpdateFolder -Force
        Write-Host "Published to update folder: $UpdateFolder"
    }

    # ---- GitHub release (uses the same sign-in as `git push`; nothing is stored)
    if ($GitHub) {
        $changes = [IO.File]::ReadAllText((Join-Path $repo 'CHANGELOG.md'))
        $sec = [regex]::Match($changes, "(?ms)^## $([regex]::Escape($version))\b[^\n]*\n(.*?)(?=^## |\z)")
        $notes = if ($sec.Success) { $sec.Groups[1].Value.Trim() } else { "DXF Viewer $version" }
        $notes += "`n`nInstall: download DXF-Viewer-$version-setup.exe and run it (per-user, no admin rights), or unzip the portable zip and run DXFView.exe."
        . (Join-Path $PSScriptRoot 'github.ps1')
        Publish-GitHubRelease -Repo $GitHubRepo -Version $version -Files @($setup, $zip) -Notes $notes
    }
} finally {
    Pop-Location
}
