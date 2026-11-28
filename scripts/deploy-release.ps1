# Cut and push an annotated Umbra release tag (`vX.Y.Z`) to trigger GitHub Releases.
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [switch]$NoPush
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

$CleanVersion = $Version.TrimStart("v")
if ($CleanVersion -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
    Write-Error "Invalid SemVer version '$Version'. Expected e.g. 0.4.1 or 0.5.0-rc.1"
    exit 1
}
$Tag = "v$CleanVersion"

$dirty = git status --porcelain
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if ($dirty) {
    Write-Error "Working tree is not clean; commit or stash changes before cutting $Tag."
    exit 1
}

git rev-parse --verify "refs/tags/$Tag" *> $null
if ($LASTEXITCODE -eq 0) {
    Write-Error "Tag $Tag already exists locally."
    exit 1
}

$cargoPath = Join-Path $RepoRoot "Cargo.toml"
$cargoText = Get-Content -Raw -Encoding utf8 $cargoPath
$updatedCargo = [regex]::Replace(
    $cargoText,
    '(?m)^version = "[^"]+"',
    "version = `"$CleanVersion`"",
    1
)

if ($updatedCargo -ne $cargoText) {
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($cargoPath, $updatedCargo, $utf8NoBom)
    git add Cargo.toml
    git commit -m "chore(release): $Tag"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

git tag -a $Tag -m "Umbra $Tag"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "Created tag $Tag in $RepoRoot"

if (-not $NoPush) {
    git push origin main
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    git push origin $Tag
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "Pushed main and $Tag to origin — GitHub Actions Release workflow will publish binaries."
} else {
    Write-Host "-NoPush specified. Push with: git push origin main && git push origin $Tag"
}
