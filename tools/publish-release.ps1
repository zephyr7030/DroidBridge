param(
    # The public repository's working tree; `export-public.ps1` replaces everything in it but `.git`.
    [Parameter(Mandatory = $true)][string]$PublicClone,
    # Stop after exporting and showing what would be published, without committing or publishing.
    [switch]$DryRun,
    # Publish both releases as GitHub prereleases: neither becomes Latest and magisk/update.json stays on
    # the previous release, so the App update check and Magisk keep offering that one.
    [switch]$Prerelease
)
# Publishes the release `check-release.ps1 -Mode signed` produced at this revision: the public tree,
# then the module release (not Latest) and the APK release (Latest), then verifies what users and
# the App now download. Run it only after the signed check passed at HEAD.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

function Pass([string]$assertion) { Write-Output "PASS $assertion" }
function Fail([string]$assertion) { throw "FAIL $assertion" }
function Native([string]$what, [scriptblock]$command) {
    & $command
    if ($LASTEXITCODE -ne 0) { Fail "$what (exit $LASTEXITCODE)" }
}

$config = @{}
Get-Content release-config.properties | ForEach-Object { $key, $value = $_.Split('=', 2); $config[$key] = $value }
$repository = "$($config.github_owner)/$($config.github_repo)"
$version = [regex]::Match((Get-Content -Raw gradle.properties), '(?m)^droidbridgeVersionName=(\S+)').Groups[1].Value
if (-not $version) { Fail 'gradle.properties names the version' }
$apkTag = "apk-v$version"
$moduleTag = "magisk-v$version"
$dist = Join-Path $root "build/release/$version-signed"
$apkDist = Join-Path $dist 'apk'
$moduleDist = Join-Path $dist 'magisk'
$apkFiles = @("droidbridge-$version-arm64-v8a.apk", "droidbridge-$version-x86_64.apk", 'release.json', 'release.json.sig',
    'release-x86_64.json', 'release-x86_64.json.sig', 'THIRD_PARTY_NOTICES.txt', 'SHA256SUMS.txt')
$moduleFiles = @("droidbridge-magisk-$version.zip", 'THIRD_PARTY_NOTICES.txt', 'SHA256SUMS.txt')

# 1. The signed artifacts are this revision's, complete and still verifiable.
$revision = (git rev-parse HEAD).Trim()
if (git status --porcelain --untracked-files=no) { Fail 'working tree is clean' }
foreach ($name in $apkFiles) { if (-not (Test-Path (Join-Path $apkDist $name))) { Fail "$apkDist has $name" } }
foreach ($name in $moduleFiles) { if (-not (Test-Path (Join-Path $moduleDist $name))) { Fail "$moduleDist has $name" } }
$manifest = Get-Content -Raw (Join-Path $apkDist 'release.json') | ConvertFrom-Json
if ($manifest.provenance.source_revision -ne $revision) {
    Fail "the signed release was built at HEAD ($($manifest.provenance.source_revision) vs $revision); rerun check-release -Mode signed"
}
Native 'verify-release' { java tools/ReleaseTool.java verify-release $apkDist $version signed | Out-Null }
$moduleFlag = if ($Prerelease) { @('prerelease') } else { @() }
Native 'verify-module' { java tools/ReleaseTool.java verify-module $moduleDist $version $moduleFlag | Out-Null }
Pass "signed $version artifacts belong to $revision and verify"

# 2. Nothing of this version is published yet.
foreach ($tag in $apkTag, $moduleTag) {
    gh release view $tag --repo $repository *> $null
    if ($LASTEXITCODE -eq 0) { Fail "$tag is not yet released" }
}
Pass "$apkTag and $moduleTag are unreleased"

# 3. Release notes: the CHANGELOG entry under a line naming each release's artifact.
$changelog = (Get-Content -Raw CHANGELOG.md).Replace("`r", '')
$entry = [regex]::Match($changelog, "(?ms)^## $([regex]::Escape($version))\n(.*?)(?=^## |\z)")
if (-not $entry.Success) { Fail "CHANGELOG.md has a $version entry" }
$body = $entry.Groups[1].Value.Trim()
$releases = "https://github.com/$repository/releases/tag"
$notes = Join-Path $dist 'notes'
New-Item -ItemType Directory -Force $notes | Out-Null
$apkNotes = Join-Path $notes 'apk.md'
$moduleNotes = Join-Path $notes 'magisk.md'
[IO.File]::WriteAllText($apkNotes, @"
**DroidBridge $version, the App for phones without root.** Install ``droidbridge-$version-arm64-v8a.apk`` on ARM64 phones, or ``droidbridge-$version-x86_64.apk`` on x86_64 devices/emulators. For the root edition, see [``$moduleTag``]($releases/$moduleTag).

**卓爱桥 $version，面向未 Root 手机的 App。** 主流手机安装 ``droidbridge-$version-arm64-v8a.apk``，x86_64 设备或模拟器安装 ``droidbridge-$version-x86_64.apk``。Root 版请见 [``$moduleTag``]($releases/$moduleTag)。

$body
"@.Replace("`r", ''), [Text.UTF8Encoding]::new($false))
[IO.File]::WriteAllText($moduleNotes, @"
**DroidBridge root edition $version.** Install ``droidbridge-magisk-$version.zip`` in Magisk, KernelSU or APatch; it also installs the DroidBridge Root app. Reboot afterwards. For phones without root, see [``$apkTag``]($releases/$apkTag).

**卓爱桥 Root 版 $version。** 在 Magisk、KernelSU 或 APatch 中安装 ``droidbridge-magisk-$version.zip``，会一并安装 DroidBridge Root App，安装后重启手机。未 Root 的手机请见 [``$apkTag``]($releases/$apkTag)。

$body
"@.Replace("`r", ''), [Text.UTF8Encoding]::new($false))
Pass "release notes written to $notes"

# 4. The public tree.
Native 'export-public' { pwsh -NoProfile -File tools/export-public.ps1 -Destination $PublicClone }
if ($DryRun) {
    git -C $PublicClone status --short | Select-Object -First 40
    Write-Output "DRY RUN: nothing committed or published. Review $PublicClone and $notes, then reset the clone with: git -C `"$PublicClone`" reset --hard; git -C `"$PublicClone`" clean -fd"
    return
}
Native 'public commit' { git -C $PublicClone add -A }
# Whoever is credited for the release commit is credited in public too.
$credits = @(git -C $root log -1 '--format=%(trailers:key=Co-Authored-By,unfold)' | Where-Object { $_ })
$message = @("DroidBridge $version", '', 'See CHANGELOG.md for what changed.') + $(if ($credits) { @('') + $credits })
Native 'public commit' { $message -join "`n" | git -C $PublicClone commit -q -F - }
Native 'public push' { git -C $PublicClone push -q origin HEAD:main }
$publicRevision = (git -C $PublicClone rev-parse HEAD).Trim()
Pass "public tree $publicRevision pushed"

# 5. A prerelease is published as such and replaces nothing users are offered.
if ($Prerelease) {
    $previousLatest = (gh release view --repo $repository --json tagName --jq .tagName).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $previousLatest) { Fail 'the current Latest release is known' }
    foreach ($pair in @(@($moduleTag, "DroidBridge Root $version", $moduleNotes, $moduleDist, $moduleFiles),
            @($apkTag, "DroidBridge $version", $apkNotes, $apkDist, $apkFiles))) {
        $tag, $title, $notesFile, $source, $names = $pair
        Native "create $tag" {
            gh release create $tag --repo $repository --target $publicRevision --title $title `
                --notes-file $notesFile --prerelease --latest=false @($names | ForEach-Object { Join-Path $source $_ })
        }
    }
}

# 6. The module release first, so the updateJson now on main never names a missing ZIP for long;
#    the APK release last and Latest, because the App reads releases/latest/download/release.json.
if (-not $Prerelease) { Native "create $moduleTag" {
    gh release create $moduleTag --repo $repository --target $publicRevision --title "DroidBridge Root $version" `
        --notes-file $moduleNotes --latest=false @($moduleFiles | ForEach-Object { Join-Path $moduleDist $_ })
}
Native "create $apkTag" {
    gh release create $apkTag --repo $repository --target $publicRevision --title "DroidBridge $version" `
        --notes-file $apkNotes --latest @($apkFiles | ForEach-Object { Join-Path $apkDist $_ })
} }

# 7. What users and the App download is exactly what was verified.
$check = Join-Path $dist 'published'
if (Test-Path $check) { Remove-Item -Recurse -Force $check }
New-Item -ItemType Directory -Force $check | Out-Null
# GitHub's own digest of each asset: a large download can stall on this network.
foreach ($pair in @(@($apkDist, $apkTag, $apkFiles), @($moduleDist, $moduleTag, $moduleFiles))) {
    $source, $tag, $names = $pair
    $assets = @(gh api "repos/$repository/releases/tags/$tag" --jq '.assets[] | {name, digest}' | ConvertFrom-Json)
    if ($assets.Count -ne @($names).Count) { Fail "$tag holds exactly the verified files" }
    foreach ($name in $names) {
        $digest = ($assets | Where-Object name -eq $name).digest
        if ($digest -ne "sha256:$((Get-FileHash (Join-Path $source $name)).Hash.ToLowerInvariant())") {
            Fail "published $tag/$name equals the verified artifact"
        }
    }
}
Pass 'every published asset equals the verified artifact'
if ($Prerelease) {
    foreach ($tag in $apkTag, $moduleTag) {
        if ((gh release view $tag --repo $repository --json isPrerelease --jq .isPrerelease).Trim() -ne 'true') { Fail "$tag is a prerelease" }
    }
    if ((gh release view --repo $repository --json tagName --jq .tagName).Trim() -ne $previousLatest) { Fail "Latest is still $previousLatest" }
    Pass "both releases are prereleases; Latest is still $previousLatest and magisk/update.json is unchanged"
    Write-Output "RESULT PASS publish-release ${version} (prerelease): $releases/$apkTag, $releases/$moduleTag, public $publicRevision"
    return
}
foreach ($manifestName in 'release.json', 'release-x86_64.json') {
    $latest = Join-Path $check "latest-$manifestName"
    Invoke-WebRequest -UseBasicParsing -OutFile $latest "https://github.com/$repository/releases/latest/download/$manifestName"
    if ((Get-FileHash $latest).Hash -ne (Get-FileHash (Join-Path $apkDist $manifestName)).Hash) { Fail "the App update check reads this $manifestName" }
    Pass "releases/latest/download/$manifestName is this release"
}
# raw.githubusercontent.com caches for a few minutes, so the new updateJson may take a moment.
$update = Join-Path $check 'update.json'
$deadline = (Get-Date).AddMinutes(6)
do {
    Invoke-WebRequest -UseBasicParsing -OutFile $update -Headers @{ 'Cache-Control' = 'no-cache' } `
        "https://raw.githubusercontent.com/$repository/main/magisk/update.json"
    $served = (Get-FileHash $update).Hash -eq (Get-FileHash magisk/update.json).Hash
    if (-not $served) { Start-Sleep -Seconds 20 }
} until ($served -or (Get-Date) -gt $deadline)
if (-not $served) { Fail 'magisk/update.json on main is this release' }
$zipUrl = (Get-Content -Raw $update | ConvertFrom-Json).zipUrl
if ($zipUrl -ne "https://github.com/$repository/releases/download/$moduleTag/droidbridge-magisk-$version.zip") {
    Fail 'the updateJson zipUrl serves this module'
}
Pass 'Magisk updateJson offers this module'
Write-Output "RESULT PASS publish-release ${version}: $releases/$apkTag (Latest), $releases/$moduleTag, public $publicRevision"
