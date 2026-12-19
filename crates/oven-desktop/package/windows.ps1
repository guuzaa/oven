# Run after cargo build --release --locked -p oven-desktop.
[CmdletBinding()]
param(
    [switch]$Distribution,
    [string]$BuildDir = $(if ($env:CARGO_TARGET_DIR) {
        Join-Path $env:CARGO_TARGET_DIR 'release'
    } else {
        Join-Path $PSScriptRoot '..\..\..\target\release'
    })
)
$ErrorActionPreference = 'Stop'
$BuildDir = (Resolve-Path -LiteralPath $BuildDir).Path
$exe = Join-Path $BuildDir 'oven-desktop.exe'
$installer = Join-Path $BuildDir 'Oven-Windows-x64.exe'
$iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
$package = cargo pkgid --locked --manifest-path (Join-Path $PSScriptRoot '../Cargo.toml') -p oven-desktop
$version = ($package -split '[@#]')[-1]
if ($LASTEXITCODE -ne 0 -or $version -notmatch '^\d+\.\d+\.\d+$') {
    throw 'Cannot determine the desktop version'
}
$compile = @("/DBuildDir=$BuildDir", "/DAppVersion=$version")

if ($Distribution) {
    $thumbprint = $env:OVEN_WINDOWS_THUMBPRINT
    if ($thumbprint -notmatch '^[0-9a-fA-F]{40}$') {
        throw 'Set OVEN_WINDOWS_THUMBPRINT to the signing certificate thumbprint'
    }
    $tool = (Get-Command signtool.exe -CommandType Application).Source
    $sign = @('sign', '/sha1', $thumbprint, '/fd', 'SHA256',
              '/tr', 'http://timestamp.digicert.com', '/td', 'SHA256')
    & $tool @sign $exe
    if ($LASTEXITCODE) { throw 'Application signing failed' }
    # Inno substitutes $f with the quoted installer or uninstaller path.
    $compile += '/DSigned'
    $compile += '/Soven="' + $tool + '" ' + ($sign -join ' ') + ' $f'
}

& $iscc @compile (Join-Path $PSScriptRoot 'windows.iss')
if ($LASTEXITCODE) { throw 'Installer compilation failed' }

if ($Distribution) {
    foreach ($file in @($exe, $installer)) {
        & $tool verify /pa /all /v $file
        if ($LASTEXITCODE) { throw "Signature verification failed for $file" }
        $sig = Get-AuthenticodeSignature -LiteralPath $file
        if ($sig.SignerCertificate.Thumbprint -ne $thumbprint -or !$sig.TimeStamperCertificate) {
            throw "Unexpected signer or missing timestamp on $file"
        }
    }
}
