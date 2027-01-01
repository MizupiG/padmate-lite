# Build the WebView2 host (original padmate renderer) and refresh the dist
# deliverable. Run from anywhere: powershell -ExecutionPolicy Bypass -File padmate-rs\build-release.ps1
$ErrorActionPreference = 'Continue'
$root = $PSScriptRoot
$ws = Split-Path $root -Parent

# cargo/rustc live in ~/.cargo/bin. If a local copy of the GNU binutils exists
# under tools\mingw-binutils, put it on PATH; otherwise the caller's PATH is used.
$pathParts = @("$env:USERPROFILE\.cargo\bin")
$localBin = Join-Path $ws 'tools\mingw-binutils\mingw64\bin'
if (Test-Path -LiteralPath $localBin) { $pathParts += $localBin }
$env:Path = ($pathParts -join ';') + ';' + $env:Path

Push-Location $root
& cargo.exe build --release --locked --bin padmate-web
$code = $LASTEXITCODE
if ($code -eq 0) {
    # Respect .cargo/config.toml, CARGO_TARGET_DIR, and build.target-dir.
    $metaJson = & cargo.exe metadata --no-deps --format-version 1
    $metaCode = $LASTEXITCODE
    if ($metaCode -eq 0) {
        $targetDir = ($metaJson -join "`n" | ConvertFrom-Json).target_directory
    }
}
Pop-Location
if ($code -ne 0) {
    Write-Host "cargo build failed ($code)"
    exit $code
}
if ($metaCode -ne 0 -or -not $targetDir) {
    Write-Host "cargo metadata failed ($metaCode)"
    exit 1
}
$target = Join-Path $targetDir 'release\padmate-web.exe'
if (-not (Test-Path -LiteralPath $target)) {
    Write-Host "built binary not found: $target"
    exit 1
}

# Stamp the recolored icon and version metadata (tools/icon-embed.cjs, using
# the bundled resedit copy). Pass a Node runtime via PADMATE_NODE, or use an
# Electron executable with ELECTRON_RUN_AS_NODE=1.
$node = $env:PADMATE_NODE
if (-not $node) {
    $nodeCmd = Get-Command node.exe -ErrorAction SilentlyContinue
    if ($nodeCmd) { $node = $nodeCmd.Source }
}
if ($node) {
    & $node (Join-Path $root 'tools\icon-embed.cjs') $target
    if ($LASTEXITCODE -ne 0) {
        Write-Host "icon stamp failed ($LASTEXITCODE); pass PADMATE_NODE=<node.exe>"
        exit $LASTEXITCODE
    }
} else {
    Write-Host "icon stamp skipped: no node runtime found (set PADMATE_NODE)"
}

$dist = Join-Path $ws 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null

# The WebView2 host needs the renderer tree and the loader next to the exe.
Copy-Item -LiteralPath $target -Destination (Join-Path $dist 'padmate-lite.exe') -Force
Copy-Item -LiteralPath (Join-Path $root 'assets\padmate.ico') -Destination (Join-Path $dist 'padmate-lite.ico') -Force
$ui = Join-Path $root 'ui'
$destUi = Join-Path $dist 'ui'
if (-not (Test-Path -LiteralPath (Join-Path $ui 'index.html'))) {
    Write-Host "renderer not found: $ui"
    exit 1
}
if (Test-Path -LiteralPath $destUi) {
    Remove-Item -LiteralPath $destUi -Recurse -Force
}
Copy-Item -LiteralPath $ui -Destination $destUi -Recurse -Force
$loader = Join-Path $ws 'tools\webview-loader-x64.dll'
if (-not (Test-Path -LiteralPath $loader)) {
    Write-Host "WebView2 loader not found: $loader"
    exit 1
}
Copy-Item -LiteralPath $loader -Destination (Join-Path $dist 'WebView2Loader.dll') -Force
Copy-Item -LiteralPath (Join-Path $ws 'README.md') -Destination (Join-Path $dist 'README.md') -Force
Copy-Item -LiteralPath (Join-Path $ws 'LICENSE') -Destination (Join-Path $dist 'LICENSE') -Force
$docs = Join-Path $root 'docs'
if (Test-Path -LiteralPath $docs) {
    $destDocs = Join-Path $dist 'docs'
    if (Test-Path -LiteralPath $destDocs) {
        Remove-Item -LiteralPath $destDocs -Recurse -Force
    }
    Copy-Item -LiteralPath $docs -Destination $destDocs -Recurse -Force
}
$item = Get-Item -LiteralPath (Join-Path $dist 'padmate-lite.exe')
Write-Host ("built and copied: {0} ({1} bytes)" -f $item.FullName, $item.Length)

# Rebuild the NSIS installer so it always contains the refreshed dist payload.
$makensis = Join-Path $ws 'tools\nsis-portable\nsis-3.10\makensis.exe'
if (-not (Test-Path -LiteralPath $makensis)) {
    $makensisCmd = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($makensisCmd) { $makensis = $makensisCmd.Source }
}
$nsi = Join-Path $ws 'packaging\installer.nsi'
if ($makensis -and (Test-Path -LiteralPath $nsi)) {
    # NSIS needs UTF-8 with BOM for the Chinese strings in installer.nsi.
    $nsiBytes = [IO.File]::ReadAllBytes($nsi)
    if ($nsiBytes.Length -lt 3 -or $nsiBytes[0] -ne 0xEF -or $nsiBytes[1] -ne 0xBB -or $nsiBytes[2] -ne 0xBF) {
        $nsiText = [IO.File]::ReadAllText($nsi)
        [IO.File]::WriteAllText($nsi, $nsiText, (New-Object System.Text.UTF8Encoding($true)))
    }
    Push-Location $ws
    & $makensis 'packaging\installer.nsi'
    $nsisCode = $LASTEXITCODE
    Pop-Location
    if ($nsisCode -ne 0) {
        Write-Host "installer build failed ($nsisCode)"
        exit $nsisCode
    }
    $setup = Join-Path $dist 'padmate-lite-0.2.20-setup.exe'
    Write-Host ("built installer: {0} ({1} bytes)" -f $setup, (Get-Item -LiteralPath $setup).Length)
} else {
    Write-Host "installer skipped: makensis or installer.nsi not found"
}
