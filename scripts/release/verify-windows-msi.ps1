param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Executable,
    [switch]$RequireSignature
)

$ErrorActionPreference = 'Stop'
$msi = (Resolve-Path -LiteralPath $Installer).Path
$binary = (Resolve-Path -LiteralPath $Executable).Path

if ($RequireSignature) {
    $signatures = foreach ($file in $msi, $binary) {
        $signature = Get-AuthenticodeSignature -LiteralPath $file
        if ($signature.Status -ne 'Valid' -or !$signature.TimeStamperCertificate) {
            throw "Expected a valid, timestamped Authenticode signature on $([IO.Path]::GetFileName($file))."
        }
        $signature
    }
    if ($signatures[0].SignerCertificate.Subject -ne $signatures[1].SignerCertificate.Subject) {
        throw 'The Windows installer and executable have different publishers.'
    }
}

$target = Join-Path ([IO.Path]::GetTempPath()) "rowquill-msi-$([Guid]::NewGuid())"
New-Item -ItemType Directory -Path $target | Out-Null
try {
    $process = Start-Process -FilePath msiexec.exe -ArgumentList @(
        '/a', ('"{0}"' -f $msi), ('TARGETDIR="{0}"' -f $target), '/qn', '/norestart'
    ) -WindowStyle Hidden -PassThru -Wait
    if ($process.ExitCode -ne 0) {
        throw "Windows Installer could not extract the MSI (exit $($process.ExitCode))."
    }
    $embedded = @(Get-ChildItem -LiteralPath $target -Filter ([IO.Path]::GetFileName($binary)) -File -Recurse)
    if ($embedded.Count -ne 1 -or
        (Get-FileHash -LiteralPath $embedded[0].FullName).Hash -ne (Get-FileHash -LiteralPath $binary).Hash) {
        throw 'The MSI payload differs from the supplied Rowquill executable.'
    }
    Write-Output 'Verified the executable embedded in the Windows MSI.'
} finally {
    $resolvedTarget = (Resolve-Path -LiteralPath $target).Path
    if ($resolvedTarget -eq $target) {
        Remove-Item -LiteralPath $resolvedTarget -Recurse -Force
    }
}
