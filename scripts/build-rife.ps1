# Builds rife.dll, which computes new frames for libmpv's filter, and fetches its network. Both end up in dist\.
# The revision belongs to the filter in libmpv-2.dll: change it in build-runtime.sh and fetch-sources.sh as well.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Split-Path $PSScriptRoot
$dist = (New-Item -ItemType Directory -Force (Join-Path $root 'dist')).FullName
$source = Join-Path ([IO.Path]::GetTempPath()) 'rife.cpp'

git init -q $source
git -C $source fetch -q --depth=1 https://github.com/playeriv65/rife.cpp.git bf43d9e4a77968c826b776215ceccae1b597eb72
if ($LASTEXITCODE) { throw 'Could not fetch rife.cpp' }
git -C $source checkout -q FETCH_HEAD

cmake -S $source -B "$source\build" -DRIFE_CLI=OFF
if ($LASTEXITCODE) { throw 'cmake failed' }
cmake --build "$source\build" --config Release --target rife --parallel
if ($LASTEXITCODE) { throw 'The build failed' }
Copy-Item "$source\build\Release\rife.dll" $dist

$model = Join-Path $dist 'rife-4.25.lite-exits.gguf'
Invoke-WebRequest https://github.com/playeriv65/rife.cpp/releases/download/models-20261223/rife-4.25.lite-exits.gguf -OutFile $model
$hash = (Get-FileHash $model -Algorithm SHA256).Hash
if ($hash -ne '272865839c49405985e58851e9ffaf49024c0d9509e14db5138dbd6403c9befb') { throw "Hash mismatch for the model: $hash" }
Get-ChildItem $dist | Select-Object Name, Length
