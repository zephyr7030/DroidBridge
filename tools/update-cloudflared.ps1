# Moves the bundled cloudflared to the newest release that Cloudflare's own update service names.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$newest = Invoke-RestMethod 'https://update.argotunnel.com/?os=linux&arch=arm64'
if ($newest.version -notmatch '^\d{4}\.\d+\.\d+$' -or $newest.checksum -notmatch '^[0-9a-f]{64}$' -or
    $newest.url -ne "https://github.com/cloudflare/cloudflared/releases/download/$($newest.version)/cloudflared-linux-arm64") {
    throw "unexpected answer from Cloudflare's update service: $($newest | ConvertTo-Json -Compress)"
}
$utf8 = [Text.UTF8Encoding]::new($false)
[IO.File]::WriteAllText("$root/gradle/cloudflared.properties", "version=$($newest.version)`nsha256=$($newest.checksum)`n", $utf8)
$inventory = "$root/tools/third-party-direct.tsv"
$rows = [IO.File]::ReadAllText($inventory) -replace '(?m)^(program\tcloudflared\t)[^\t]+', "`${1}$($newest.version)"
[IO.File]::WriteAllText($inventory, $rows, $utf8)
Write-Output "cloudflared $($newest.version)"
