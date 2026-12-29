# Signs the setup of a drafted release and adds karfunkel-update.txt to it. Installed copies only accept updates with this file, so run it before publishing the draft.
#
# The private key is not in the repository. Installed copies only know its public half (crates/core/src/update.rs), so without the key they never update again: keep a backup.
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Key = "$HOME\.karfunkel\update-key.pem",
    # A setup on this computer instead of the one in the release. Then nothing is uploaded.
    [string]$Setup
)
$ErrorActionPreference = 'Stop'
$folder = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid()))).FullName
try {
    $upload = -not $Setup
    if ($upload) {
        gh release download "v$Version" --repo rabakilgur/karfunkel --pattern "karfunkel-$Version-setup.exe" --dir $folder
        if ($LASTEXITCODE) { throw 'Could not download the setup' }
        $Setup = Join-Path $folder "karfunkel-$Version-setup.exe"
    }
    $line = '{0} {1} {2}' -f $Version, (Get-Item $Setup).Length, (Get-FileHash $Setup -Algorithm SHA256).Hash.ToLower()

    $ecdsa = [Security.Cryptography.ECDsa]::Create()
    $ecdsa.ImportFromPem((Get-Content $Key -Raw))
    $signature = $ecdsa.SignData([Text.Encoding]::ASCII.GetBytes($line), [Security.Cryptography.HashAlgorithmName]::SHA256)

    $text = "$line`n$([Convert]::ToHexString($signature).ToLower())`n"
    if (-not $upload) { return $text }
    $file = Join-Path $folder 'karfunkel-update.txt'
    [IO.File]::WriteAllText($file, $text)
    gh release upload "v$Version" $file --repo rabakilgur/karfunkel --clobber
    if ($LASTEXITCODE) { throw 'Could not upload karfunkel-update.txt' }
    $line
} finally {
    Remove-Item $folder -Recurse -Force
}
