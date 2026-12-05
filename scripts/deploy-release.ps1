# Cut and push an annotated Hushroom release tag (`vX.Y.Z`) to trigger GitHub Releases.
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [switch]$NoPush,
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

$CleanVersion = $Version.TrimStart("v")
if ($CleanVersion -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
    Write-Error "Invalid SemVer version '$Version'. Expected e.g. 0.0.1 or 0.1.0-rc.1"
    exit 1
}
$Tag = "v$CleanVersion"

$dirty = git status --porcelain
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if ($dirty) {
    Write-Error "Working tree is not clean; commit or stash changes before cutting $Tag."
    exit 1
}

$existingTag = git tag -l $Tag
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if ($existingTag) {
    if ($Force) {
        git tag -d $Tag
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } else {
        Write-Error "Tag $Tag already exists locally (pass -Force to replace it)."
        exit 1
    }
}

$staged = @()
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
    $staged += "Cargo.toml"

    $lockPath = Join-Path $RepoRoot "Cargo.lock"
    if (Test-Path $lockPath) {
        $lockText = Get-Content -Raw -Encoding utf8 $lockPath
        $updatedLock = [regex]::Replace(
            $lockText,
            '(?m)(^name = "hushroom"\r?\nversion = ")[^"]+(")',
            "`${1}$CleanVersion`${2}",
            1
        )
        if ($updatedLock -ne $lockText) {
            [System.IO.File]::WriteAllText($lockPath, $updatedLock, $utf8NoBom)
            $staged += "Cargo.lock"
        }
    }

    if ($CleanVersion -notmatch '-') {
        $today = (Get-Date).ToUniversalTime().ToString("yyyy-MM-dd")
        $metaPath = Join-Path $RepoRoot "packaging/linux/org.hivetalk.Hushroom.metainfo.xml"
        if (Test-Path $metaPath) {
            $metaText = Get-Content -Raw -Encoding utf8 $metaPath
            if ($metaText -notmatch [regex]::Escape("version=`"$CleanVersion`"")) {
                $nl = if ($metaText.Contains("`r`n")) { "`r`n" } else { "`n" }
                $updatedMeta = [regex]::Replace(
                    $metaText,
                    '(?m)^(\s*<releases>\r?\n)',
                    "`$1    <release version=`"$CleanVersion`" date=`"$today`"/>$nl",
                    1
                )
                if ($updatedMeta -ne $metaText) {
                    [System.IO.File]::WriteAllText($metaPath, $updatedMeta, $utf8NoBom)
                    $staged += "packaging/linux/org.hivetalk.Hushroom.metainfo.xml"
                }
            }
        }

        $pkgbuildPath = Join-Path $RepoRoot "packaging/arch/PKGBUILD"
        if (Test-Path $pkgbuildPath) {
            $pkgText = Get-Content -Raw -Encoding utf8 $pkgbuildPath
            $updatedPkg = [regex]::Replace($pkgText, '(?m)^pkgver=.*', "pkgver=$CleanVersion", 1)
            $updatedPkg = [regex]::Replace($updatedPkg, '(?m)^pkgrel=.*', "pkgrel=1", 1)
            if ($updatedPkg -ne $pkgText) {
                [System.IO.File]::WriteAllText($pkgbuildPath, $updatedPkg, $utf8NoBom)
                $staged += "packaging/arch/PKGBUILD"
            }
        }

        $agentsPath = Join-Path $RepoRoot "AGENTS.md"
        if (Test-Path $agentsPath) {
            $agentsText = Get-Content -Raw -Encoding utf8 $agentsPath
            $updatedAgents = [regex]::Replace(
                $agentsText,
                '\*\*Hushroom\*\* \(`v[^`]+`\)',
                "**Hushroom** (``v$CleanVersion``)",
                1
            )
            if ($updatedAgents -ne $agentsText) {
                [System.IO.File]::WriteAllText($agentsPath, $updatedAgents, $utf8NoBom)
                $staged += "AGENTS.md"
            }
        }
    }

    git add -- @staged
    git commit -m "chore(release): $Tag"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

git tag -a $Tag -m "Hushroom $Tag"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "Created tag $Tag in $RepoRoot"

if (-not $NoPush) {
    git push origin main
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($Force) {
        $remoteTag = git ls-remote --tags origin "refs/tags/$Tag"
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        if ($remoteTag) {
            git push origin ":refs/tags/$Tag"
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
    }
    git push origin $Tag
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "Pushed main and $Tag to origin — GitHub Actions Release workflow will publish binaries."
} else {
    Write-Host "-NoPush specified. Push with: git push origin main && git push origin $Tag"
}
