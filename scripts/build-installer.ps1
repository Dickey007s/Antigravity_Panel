param([string]$Repository = $env:ANTIGRAVITY_PANEL_REPOSITORY)
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$config = Get-Content -LiteralPath (Join-Path $project 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json
$cargoFile = Get-Content -LiteralPath (Join-Path $project 'src-tauri\Cargo.toml') -Raw
$npm = Get-Content -LiteralPath (Join-Path $project 'package.json') -Raw | ConvertFrom-Json
if ($config.version -ne $npm.version -or $cargoFile -notmatch ('(?m)^version = "' + [regex]::Escape($config.version) + '"$')) {
    throw 'Keep the Tauri, Cargo, and npm versions in sync.'
}
if ($Repository -and $Repository -notmatch '^[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_][A-Za-z0-9_.-]*$') {
    throw 'Repository must be in OWNER/REPOSITORY form.'
}
$env:ANTIGRAVITY_PANEL_REPOSITORY = $Repository
Push-Location -LiteralPath $project
try {
    npm run tauri -- build --ci --bundles nsis --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Tauri installer build failed.' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $project 'src-tauri\target' }
    $bundle = Join-Path $target 'x86_64-pc-windows-msvc\release\bundle\nsis'
    $source = Join-Path $bundle ("Antigravity_Panel_" + $config.version + "_x64-setup.exe")
    if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw "Expected NSIS installer not found: $source" }
    $dist = Join-Path $project 'dist'
    [void](New-Item -Path $dist -ItemType Directory -Force)
    $output = Join-Path $dist 'Antigravity_Panel_Setup.exe'
    Copy-Item -LiteralPath $source -Destination $output -Force
    $hash = [Security.Cryptography.SHA256]::Create()
    $file = [IO.File]::OpenRead($output)
    try {
        $sha = [BitConverter]::ToString($hash.ComputeHash($file)).Replace('-', '').ToLowerInvariant()
    } finally {
        $file.Dispose()
        $hash.Dispose()
    }
    Set-Content -LiteralPath (Join-Path $dist 'SHA256SUMS.txt') -Value "$sha  Antigravity_Panel_Setup.exe" -Encoding ASCII
    Write-Output "Installer: $output"
} finally {
    Pop-Location
}
