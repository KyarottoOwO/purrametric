# Makes the installer for one kind of processor from programs that are built already, and prints
# its path:
#
#   package.ps1 -Arch x64 -Programs target/release -ThirdParty dist/THIRD-PARTY.md -Iscc <ISCC.exe>
param(
    [Parameter(Mandatory)][ValidateSet('x64', 'arm64')][string]$Arch,
    [Parameter(Mandatory)][string]$Programs,
    [Parameter(Mandatory)][string]$ThirdParty,
    [Parameter(Mandatory)][string]$Iscc,
    [string]$Version,
    [string]$Out = 'dist'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
if (-not $Version) {
    $found = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"' |
        Select-Object -First 1
    $Version = $found.Matches[0].Groups[1].Value
}

# People don't have Visual C++'s runtime, and the audio engine shouldn't have to look for it.
foreach ($name in 'purrametric.exe', 'purrametric-host.exe', 'purrametric_apo.dll') {
    $content = [IO.File]::ReadAllBytes((Resolve-Path (Join-Path $Programs $name)))
    if ([Text.Encoding]::ASCII.GetString($content) -match '(?i)(vcruntime|msvcp)\d+\w*\.dll') {
        throw "$name needs $($Matches[0]), so the C runtime isn't built in"
    }
}

New-Item $Out -ItemType Directory -Force | Out-Null
$outPath = (Resolve-Path $Out).Path
$arguments = @(
    '/Qp'
    "/DAppVersion=$Version"
    "/DArch=$Arch"
    "/DPrograms=$((Resolve-Path $Programs).Path)"
    "/DThirdParty=$((Resolve-Path $ThirdParty).Path)"
    "/O$outPath"
    (Join-Path $root 'installer\purrametric.iss')
)
& $Iscc $arguments | Out-Host
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup ended with code $LASTEXITCODE"
}
Join-Path $outPath "purrametric-$Version-$Arch-setup.exe"
