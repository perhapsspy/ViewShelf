<#
.SYNOPSIS
  개인 사용 전용: 자체 서명 인증서를 만들어 viewshelf.exe에 서명하고,
  이 PC의 신뢰 저장소(신뢰할 수 있는 루트 + 신뢰할 수 있는 게시자)에 등록한다.
  이 PC에서만 SmartScreen/게시자 경고가 사라진다. 다른 PC에서는 효과 없음.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\scripts\sign-selfsigned.ps1 -ExePath .\viewshelf.exe
#>
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$Subject = "CN=ViewShelf (Personal)"
)
$ErrorActionPreference = "Stop"

if (-not (Test-Path $ExePath)) { throw "exe를 찾을 수 없습니다: $ExePath" }

# 1) 인증서 재사용 또는 생성 (CurrentUser\My, 코드 서명 용도)
$cert = Get-ChildItem Cert:\CurrentUser\My |
    Where-Object { $_.Subject -eq $Subject -and $_.NotAfter -gt (Get-Date) } |
    Select-Object -First 1
if (-not $cert) {
    Write-Host "자체 서명 인증서 생성 중: $Subject"
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $Subject `
        -CertStoreLocation "Cert:\CurrentUser\My" `
        -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 `
        -NotAfter (Get-Date).AddYears(5)
}

# 2) 이 PC 신뢰 저장소에 등록 (관리자 권한 불필요: CurrentUser 범위)
$cerPath = Join-Path $env:TEMP "viewshelf-selfsigned.cer"
Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
foreach ($store in @("Root", "TrustedPublisher")) {
    $existing = Get-ChildItem "Cert:\CurrentUser\$store" |
        Where-Object { $_.Thumbprint -eq $cert.Thumbprint }
    if (-not $existing) {
        Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\CurrentUser\$store" | Out-Null
        Write-Host "신뢰 저장소 등록: CurrentUser\$store"
    }
}

# 3) signtool 찾기 (Windows SDK)
$signtool = Get-Command signtool.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
if (-not $signtool) {
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $signtool) {
    throw "signtool.exe를 찾을 수 없습니다. Windows SDK(서명 도구)를 설치하세요: https://developer.microsoft.com/windows/downloads/windows-sdk/"
}

# 4) 서명 (SHA-256 + 타임스탬프)
& $signtool sign /fd SHA256 /sha1 $cert.Thumbprint /tr http://timestamp.digicert.com /td SHA256 $ExePath
if ($LASTEXITCODE -ne 0) { throw "서명 실패 (exit $LASTEXITCODE)" }

# 5) 검증
& $signtool verify /pa /v $ExePath
Write-Host ""
Write-Host "완료. 이 PC에서는 게시자 경고 없이 실행됩니다."
Write-Host "주의: 다른 PC에서는 이 인증서를 신뢰하지 않으므로 경고가 그대로 뜹니다."
Write-Host "exe를 새로 받으면 이 스크립트를 다시 실행해 서명하세요 (인증서는 재사용됩니다)."
