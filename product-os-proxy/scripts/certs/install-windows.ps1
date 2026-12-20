param(
    [Parameter(Mandatory = $true)][string]$CertPath,
    [switch]$Trust
)

if (-not (Test-Path $CertPath)) {
    Write-Error "certificate not found: $CertPath"
    exit 1
}

if ($Trust) {
    certutil -addstore -user Root $CertPath
} else {
    certutil -addstore -user CA $CertPath
}

Write-Host "installed CA: $CertPath"
