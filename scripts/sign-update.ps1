# Signs the setup of a drafted release and adds karfunkel-update.txt to it. Installed copies only accept updates with this file, so run it before publishing the draft.
#
# It only signs what GitHub has built from the commit that the tag names on this computer, so nobody else can slip in a setup.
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
        $commit = git -C $PSScriptRoot rev-parse --verify "refs/tags/v$Version^{commit}"
        if ($LASTEXITCODE) { throw "There is no tag v$Version on this computer" }
        gh attestation verify $Setup --repo rabakilgur/karfunkel --signer-workflow rabakilgur/karfunkel/.github/workflows/build.yml --source-ref "refs/tags/v$Version" --source-digest $commit --deny-self-hosted-runners
        if ($LASTEXITCODE) { throw 'This setup is not the one that GitHub has built from the tag' }
    }
    $line = '{0} {1} {2}' -f $Version, (Get-Item $Setup).Length, (Get-FileHash $Setup -Algorithm SHA256).Hash.ToLower()

    $ecdsa = [Security.Cryptography.ECDsa]::Create()
    $ecdsa.ImportFromPem((Get-Content $Key -Raw))
    if ($upload) {
        $public = $ecdsa.ExportParameters($false).Q
        $source = Get-Content "$PSScriptRoot\..\crates\core\src\update.rs" -Raw
        if ($source -cnotmatch "const KEY: &str = `"$([Convert]::ToHexString([byte[]]($public.X + $public.Y)).ToLower())`"") { throw 'The program knows another key' }
    }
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
