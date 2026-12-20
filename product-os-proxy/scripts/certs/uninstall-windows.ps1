param(
    [Parameter(Mandatory = $true)][string]$CertPath
)

certutil -delstore -user Root "Product OS development CA" 2>$null
certutil -delstore -user CA "Product OS development CA" 2>$null
Write-Host "attempted removal from user stores"
