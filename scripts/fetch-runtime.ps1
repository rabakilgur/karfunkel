# Downloads the pinned libmpv and ffmpeg builds into runtime/, checking their SHA-256 hashes.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot
$runtime = Join-Path $root 'runtime'

# Files: the name in runtime/ and the name in the archive.
$packages = @(
    @{
        Url = 'https://github.com/mpv-player/mpv/releases/download/v0.42.0/libmpv-v0.42.0-x86_64-w64-mingw32-gpl.zip'
        Sha256 = 'b99e0d183024ae479d1b36a93fa262c0297dfb025b99715b98da377ffb6c2913'
        Files = @{ 'libmpv-2.dll' = 'libmpv-2.dll' }
    },
    @{
        Url = 'https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z'
        Sha256 = '835b9a733445ba7a56a37a26cf7bde84e2f3ce7da2a8ec984276bb2abb1b922c'
        # The readme lists the versions of the libraries in ffmpeg.exe, which its licence asks for.
        Files = @{ 'ffmpeg.exe' = 'ffmpeg.exe'; 'ffmpeg-README.txt' = 'README.txt' }
    }
)

New-Item -ItemType Directory -Force $runtime | Out-Null
foreach ($package in $packages) {
    $missing = $package.Files.Keys | Where-Object { -not (Test-Path (Join-Path $runtime $_)) }
    if (-not $missing) { continue }

    $name = Split-Path $package.Url -Leaf
    $temp = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
    New-Item -ItemType Directory $temp | Out-Null
    try {
        $archive = Join-Path $temp $name
        Write-Host "Downloading $name"
        Invoke-WebRequest $package.Url -OutFile $archive
        $hash = (Get-FileHash $archive -Algorithm SHA256).Hash
        if ($hash -ne $package.Sha256) { throw "Hash mismatch for ${name}: $hash" }

        $unpacked = New-Item -ItemType Directory (Join-Path $temp 'unpacked')
        # The tar that ships with Windows reads both zip and 7z.
        & "$env:SystemRoot\System32\tar.exe" -xf $archive -C $unpacked
        if ($LASTEXITCODE) { throw "Could not unpack $name" }
        foreach ($file in $package.Files.Keys) {
            $found = Get-ChildItem $unpacked -Recurse -File -Filter $package.Files[$file] | Select-Object -First 1
            if (-not $found) { throw "$($package.Files[$file]) is not in $name" }
            Move-Item $found.FullName (Join-Path $runtime $file) -Force
        }
    } finally {
        Remove-Item $temp -Recurse -Force
    }
}
Get-ChildItem $runtime | Select-Object Name, Length
