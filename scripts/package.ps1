# Builds dist/karfunkel-<version>-windows-x64.zip, and karfunkel-<version>-setup.exe where Inno Setup 6.7 is installed. -SkipBuild packages the release build that is already there.
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

# Cargo reads .cargo/config.toml from the current directory upwards.
Push-Location $root
try {
    & "$PSScriptRoot\fetch-runtime.ps1" | Out-Host

    $metadata = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'cargo metadata failed' }
    $version = ($metadata.packages | Where-Object name -EQ 'karfunkel').version

    if (-not $SkipBuild) {
        cargo build --release --locked
        if ($LASTEXITCODE) { throw 'The release build failed' }
    }
    $program = Join-Path $metadata.target_directory 'release\karfunkel.exe'
    if (-not (Test-Path $program)) { throw "$program is missing. Run without -SkipBuild." }

    $name = "karfunkel-$version-windows-x64"
    $dist = Join-Path $root 'dist'
    $stage = Join-Path $dist $name
    $zip = "$stage.zip"
    $setup = Join-Path $dist "karfunkel-$version-setup.exe"
    foreach ($old in $stage, $zip, $setup) {
        if (Test-Path $old) { Remove-Item $old -Recurse -Force }
    }
    $licenses = (New-Item -ItemType Directory -Force (Join-Path $stage 'licenses')).FullName

    Copy-Item $program, 'runtime\libmpv-2.dll', 'runtime\rife.dll', 'runtime\rife-4.25.lite-exits.gguf', 'runtime\ffmpeg.exe', 'runtime\speech.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.md' $stage
    Copy-Item 'assets\library-licenses.txt' $licenses
    if (Test-Path 'assets\shaders') {
        Copy-Item 'assets\shaders' (Join-Path $stage 'shaders') -Recurse
    } else {
        Write-Warning 'assets\shaders is missing, so the package has no upscaling shaders.'
    }

    # The licence of JavaScript that is compiled into the program.
    if (Test-Path 'crates\core\src\share') {
        $web = Get-ChildItem 'crates\core\src\share' -Recurse -File
        $webLicenses = @($web | Where-Object Name -Match 'LICEN[CS]E')
        if (($web | Where-Object Name -Match '^hls.*\.js$') -and -not $webLicenses) { throw 'hls.js is bundled without its licence file' }
        foreach ($file in $webLicenses) { Copy-Item $file.FullName (Join-Path $licenses $file.Name) }
    }

    # The crates in the program, with the licence texts their packages carry.
    $shipped = cargo tree --locked -e normal --target x86_64-pc-windows-msvc --prefix none --format '{p}'
    if ($LASTEXITCODE) { throw 'cargo tree failed' }
    $packages = @{}
    foreach ($package in $metadata.packages) { $packages["$($package.name) $($package.version)"] = $package }
    $list = foreach ($key in $shipped | ForEach-Object { $crate, $number = ($_ -split ' ')[0, 1]; "$crate $($number.TrimStart('v'))" } | Sort-Object -Unique) {
        $package = $packages[$key]
        if (-not $package) { throw "cargo metadata does not know $key" }
        if ($package.name -in 'karfunkel', 'karfunkel-core') { continue }
        $source = Split-Path $package.manifest_path
        $texts = @(Get-ChildItem $source -File | Where-Object Name -Match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)')
        if ($package.license_file) { $texts += Get-Item (Join-Path $source $package.license_file) }
        if ($texts) {
            $target = (New-Item -ItemType Directory -Force (Join-Path $licenses "rust\$($package.name)-$($package.version)")).FullName
            $texts | ForEach-Object { Copy-Item $_.FullName $target -Force }
        }
        $note = if ($texts) { '' } else { "  (no licence file in the package; authors: $($package.authors -join ', '))" }
        "$key  $($package.license)  $($package.repository)$note"
    }
    $header = @(
        "Rust crates built into Karfunkel $version, as name, version, licence and source."
        'Their licence texts are in the folder rust. The sources are also at https://crates.io/crates/<name>/<version>.'
        ''
    )
    # Some packages lack the text. Apache-2.0 is in other folders; MIT is short enough to repeat.
    $mit = @'

The MIT licence, for crates above that offer it and carry no licence file. Copyright (c) their authors.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
'@
    Set-Content (Join-Path $licenses 'rust-crates.txt') ($header + $list + $mit) -Encoding utf8

    & "$env:SystemRoot\System32\tar.exe" -a -cf $zip -C $dist $name
    if ($LASTEXITCODE) { throw 'Could not write the zip' }
    Write-Host ('{0}  {1:N1} MiB, {2} crates' -f $zip, ((Get-Item $zip).Length / 1MB), @($list).Count)

    $inno = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    if (Test-Path $inno) {
        & $inno /Qp "/DVersion=$version" "/DStage=$stage" "/O$dist" "$PSScriptRoot\setup.iss" | Out-Host
        if ($LASTEXITCODE) { throw 'Could not build the setup' }
        Write-Host ('{0}  {1:N1} MiB' -f $setup, ((Get-Item $setup).Length / 1MB))
    } else {
        Write-Warning 'Inno Setup is missing, so there is no setup.'
    }
} finally {
    Pop-Location
}
