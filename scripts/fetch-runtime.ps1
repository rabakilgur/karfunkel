# Downloads the pinned libmpv-2.dll, rife.dll with its network, ffmpeg.exe and speech.exe into runtime/, checking the SHA-256 hash.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$runtime = Join-Path (Split-Path $PSScriptRoot) 'runtime'
$files = 'libmpv-2.dll', 'rife.dll', 'rife-4.25.lite-exits.gguf', 'ffmpeg.exe', 'speech.exe'

# They come from build-runtime.sh, build-rife.ps1 and build-speech.sh, and fetch-sources.sh collects the source of exactly these builds, so change them together.
$url = 'https://github.com/rabakilgur/karfunkel/releases/download/runtime-3/libmpv-and-ffmpeg.zip'
$sha256 = '1ce07c657fc95c31bbcecf51b472abe2c8c6c12be0cd861c24d26e1569db36b6'

New-Item -ItemType Directory -Force $runtime | Out-Null
if ($files | Where-Object { -not (Test-Path (Join-Path $runtime $_)) }) {
    $archive = Join-Path ([IO.Path]::GetTempPath()) "$([Guid]::NewGuid()).zip"
    try {
        Write-Host "Downloading $url"
        Invoke-WebRequest $url -OutFile $archive
        $hash = (Get-FileHash $archive -Algorithm SHA256).Hash
        if ($hash -ne $sha256) { throw "Hash mismatch for ${url}: $hash" }
        & "$env:SystemRoot\System32\tar.exe" -xf $archive -C $runtime $files
        if ($LASTEXITCODE) { throw "Could not unpack $url" }
    } finally {
        Remove-Item $archive -ErrorAction Ignore
    }
}
Get-ChildItem $runtime | Select-Object Name, Length
