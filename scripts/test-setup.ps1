# Installs, updates and uninstalls the setup in dist\ for the current user, and checks what it leaves. For CI, as it would replace a real installation.
$ErrorActionPreference = 'Stop'
$setup = Get-Item "$PSScriptRoot\..\dist\karfunkel-*-setup.exe"
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Karfunkel_is1'
$openWith = 'HKCU:\Software\Classes\.mkv\OpenWithProgids'
$types = 'HKCU:\Software\Karfunkel\Capabilities\FileAssociations'
if ((Test-Path $uninstall) -or (Test-Path (Split-Path $openWith))) { throw 'Karfunkel or another player is set up here already' }

function Assert($what, $ok) {
    if (-not $ok) { throw "Failed: $what" }
    "ok  $what"
}
function Invoke-Silently($program, $more) {
    $process = Start-Process $program (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $more) -Wait -PassThru
    if ($process.ExitCode) { throw "$program ended with $($process.ExitCode)" }
}
# With a mutex that the program holds meanwhile.
function Assert-Refused($what, $program, $mutex) {
    $held = [Threading.Mutex]::new($false, "Local\Karfunkel is $mutex")
    try { Invoke-Silently $program; $refused = $false } catch { $refused = $true } finally { $held.Dispose() }
    Assert $what $refused
}

# Not the default folder, which an update has to remember.
$folder = Join-Path ([IO.Path]::GetTempPath()) 'Karfunkel test ü'
Invoke-Silently $setup "/DIR=`"$folder`""
$program = Join-Path $folder 'karfunkel.exe'
Assert 'the program is there' (Test-Path $program)
Assert 'and what it needs' ((Test-Path "$folder\libmpv-2.dll") -and (Test-Path "$folder\rife.dll") -and (Test-Path "$folder\rife-*.gguf") -and (Test-Path "$folder\speech.exe") -and (Test-Path "$folder\shaders\*") -and (Test-Path "$folder\licenses\rust-crates.txt"))
Assert 'Windows lists it' ((Get-ItemProperty $uninstall).DisplayVersion -eq (Get-Item $program).VersionInfo.ProductVersion)
Assert 'Open with' ((Get-Item $openWith).GetValueNames() -contains 'Karfunkel.Media')
Assert 'the default apps' ((Get-Item $types).ValueCount -gt 40)
Assert 'start menu' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Karfunkel.lnk")

Set-Content "$folder\shaders\old.glsl" 'from an older version'
Set-Content $program 'an older version'
Assert-Refused 'no update during a conversion' $setup 'converting'
Invoke-Silently $setup '/LANG=de'
Assert 'it speaks German' ((Get-ItemProperty 'HKCU:\Software\Karfunkel\Capabilities').ApplicationDescription -eq 'Ein kleiner Videoplayer')
Assert 'an update goes to the same folder' ((Get-Item $program).Length -gt 1MB)
Assert 'and clears old files' (-not (Test-Path "$folder\shaders\old.glsl"))

$settings = New-Item -ItemType File -Force "$env:APPDATA\Karfunkel\settings.json"
New-Item -ItemType File -Force "$env:LOCALAPPDATA\Karfunkel\rife\pipelines.bin", "$env:LOCALAPPDATA\Karfunkel\intros\0" | Out-Null
New-Item -ItemType File -Force "$env:LOCALAPPDATA\Karfunkel\recent\list.json" | Out-Null
Assert-Refused 'no uninstalling while it runs' "$folder\unins000.exe" 'running'
Invoke-Silently "$folder\unins000.exe"
# The uninstaller removes itself a moment after it has ended.
for ($i = 0; $i -lt 50 -and (Test-Path $folder); $i++) { Start-Sleep -Milliseconds 200 }
Assert 'uninstalling leaves no files' (-not (Test-Path $folder))
Assert 'and no keys' (-not (Test-Path $uninstall) -and -not (Test-Path 'HKCU:\Software\Karfunkel') -and -not (Test-Path 'HKCU:\Software\Classes\Karfunkel.Media') -and -not (Test-Path (Split-Path $openWith)))
Assert 'and no cache' (-not (Test-Path "$env:LOCALAPPDATA\Karfunkel"))
Assert 'but the settings' (Test-Path $settings)
