param(
    [ValidateSet('patch', 'minor', 'major')]
    [string]$Bump = 'patch',
    [string]$Date = (Get-Date -Format 'yyyy-MM-dd')
)

# Releases the "Belum dirilis" notes in CHANGELOG.md: when that section has entries,
# the version in Cargo.toml and Cargo.lock goes up and the section becomes the new release.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$changelogPath = Join-Path $root 'CHANGELOG.md'
$cargoPath = Join-Path $root 'Cargo.toml'
$lockPath = Join-Path $root 'Cargo.lock'
$utf8 = New-Object System.Text.UTF8Encoding $false

$cargo = [IO.File]::ReadAllText($cargoPath)
$versionPattern = '(?m)^(version\s*=\s*")(\d+)\.(\d+)\.(\d+)(")'
$match = [regex]::Match($cargo, $versionPattern)
if (!$match.Success) { throw 'Versi tiga angka tidak ditemukan di Cargo.toml.' }
$current = '{0}.{1}.{2}' -f $match.Groups[2].Value, $match.Groups[3].Value, $match.Groups[4].Value

$changelog = [IO.File]::ReadAllText($changelogPath)
$unreleased = [regex]::Match($changelog, '(?ms)^## Belum dirilis[ \t]*\r?\n(.*?)(?=^## |\z)')
if (!$unreleased.Success) { throw 'Bagian "## Belum dirilis" tidak ditemukan di CHANGELOG.md.' }
$hasNotes = $unreleased.Groups[1].Value -match '(?m)^\s*- \S'

if (!$hasNotes) {
    if ($changelog -notmatch "(?m)^## $([regex]::Escape($current))\b") {
        throw "CHANGELOG.md belum punya catatan untuk $current. Tulis perubahan di bawah '## Belum dirilis'."
    }
    Write-Host "Versi tetap $current (tidak ada catatan baru di 'Belum dirilis')."
    return
}

$major = [int]$match.Groups[2].Value
$minor = [int]$match.Groups[3].Value
$patch = [int]$match.Groups[4].Value
switch ($Bump) {
    'major' { $major++; $minor = 0; $patch = 0 }
    'minor' { $minor++; $patch = 0 }
    default { $patch++ }
}
$next = "$major.$minor.$patch"
$newline = if ($changelog.Contains("`r`n")) { "`r`n" } else { "`n" }

$released = "## Belum dirilis$newline$newline## $next ($Date)$newline$newline" + $unreleased.Groups[1].Value.TrimStart("`r", "`n")
$changelog = $changelog.Remove($unreleased.Index, $unreleased.Length).Insert($unreleased.Index, $released)
$cargo = [regex]::new($versionPattern).Replace($cargo, "`${1}$next`${5}", 1)
$lock = [IO.File]::ReadAllText($lockPath)
$lockPattern = '(name = "hubbypdf"\r?\nversion = ")' + [regex]::Escape($current) + '"'
if ($lock -notmatch $lockPattern) { throw 'Entri hubbypdf tidak ditemukan di Cargo.lock.' }
$lock = [regex]::new($lockPattern).Replace($lock, "`${1}$next`"", 1)

[IO.File]::WriteAllText($cargoPath, $cargo, $utf8)
[IO.File]::WriteAllText($lockPath, $lock, $utf8)
[IO.File]::WriteAllText($changelogPath, $changelog, $utf8)
Write-Host "Versi naik $current -> $next."
