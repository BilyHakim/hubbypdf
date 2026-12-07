param([switch]$Test, [string]$OutputDirectory = 'target/HubbyPDF')

$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $archive = 'target/pdfium-v8-win-x64.tgz'
    $vendor = 'vendor/pdfium-v8'
    $hash = '428163FC15DE8B93BA2212D61414538C3A8A4E2F83E9208D0FA6368A5C6331D1'
    if (!(Test-Path -LiteralPath "$vendor/bin/pdfium.dll")) {
        if (!(Test-Path -LiteralPath $archive)) {
            New-Item -ItemType Directory -Force 'target' | Out-Null
            $url = 'https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F7543/pdfium-v8-win-x64.tgz'
            Invoke-WebRequest -UseBasicParsing $url -OutFile $archive
        }
        if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $hash) {
            throw "Checksum PDFium berbeda. Hapus $archive dan jalankan ulang."
        }
        New-Item -ItemType Directory -Force $vendor | Out-Null
        tar -xzf $archive -C $vendor
        if ($LASTEXITCODE -ne 0) { throw 'Ekstraksi PDFium gagal.' }
    }

    $target = 'x86_64-pc-windows-msvc'
    if ($Test) {
        cargo test --locked --target $target
        if ($LASTEXITCODE -ne 0) { throw 'Pengujian gagal.' }
    }
    cargo build --release --locked --target $target
    if ($LASTEXITCODE -ne 0) { throw 'Build HubbyPDF gagal.' }

    $dist = $OutputDirectory
    New-Item -ItemType Directory -Force $dist | Out-Null
    Copy-Item -LiteralPath "target/$target/release/hubbypdf.exe" -Destination "$dist/HubbyPDF.exe" -Force
    Copy-Item -LiteralPath "$vendor/bin/pdfium.dll" -Destination $dist -Force
    Copy-Item -LiteralPath "$vendor/LICENSE" -Destination "$dist/PDFium-LICENSE.txt" -Force
    Copy-Item -LiteralPath "$vendor/licenses" -Destination $dist -Recurse -Force
    Write-Output (Join-Path (Resolve-Path $dist) 'HubbyPDF.exe')
} finally {
    Pop-Location
}

