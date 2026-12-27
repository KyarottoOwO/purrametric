# Puts Inno Setup into a folder, without installing it. For CI; prints the path of its compiler.
param([Parameter(Mandatory)][string]$Folder)

$ErrorActionPreference = 'Stop'
$version = '7.1.1'
$sha256 = '8A5A6711C3766A6E5FB74F280BA0E3551E719CE94538D901FDBD1F8F9920B3F0'

$name = "innosetup-$version-x64.exe"
$tag = 'is-' + $version.Replace('.', '_')
$setup = Join-Path ([IO.Path]::GetTempPath()) $name
Invoke-WebRequest "https://github.com/jrsoftware/issrc/releases/download/$tag/$name" -OutFile $setup `
    -MaximumRetryCount 3 -RetryIntervalSec 5
if ((Get-FileHash $setup -Algorithm SHA256).Hash -ne $sha256) {
    throw "$name isn't the file it was when its hash was written down"
}

$arguments = '/PORTABLE=1', '/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', "/DIR=`"$Folder`""
$process = Start-Process $setup -ArgumentList $arguments -Wait -PassThru
if ($process.ExitCode -ne 0) {
    throw "$name ended with code $($process.ExitCode)"
}
Join-Path $Folder 'ISCC.exe'
