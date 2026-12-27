# Installs, updates and uninstalls for real, and looks at what is there after each step. It changes
# the machine, so it only runs on a CI runner that is thrown away afterwards.
#
#   smoke-test.ps1 -Setup <installer> -Arch x64 -Programs <folder> -ThirdParty <file> -Iscc <ISCC.exe>
param(
    [Parameter(Mandatory)][string]$Setup,
    [Parameter(Mandatory)][string]$Arch,
    [Parameter(Mandatory)][string]$Programs,
    [Parameter(Mandatory)][string]$ThirdParty,
    [Parameter(Mandatory)][string]$Iscc
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') {
    throw 'This test installs and uninstalls programs, so it only runs on GitHub'
}

$app = "$env:ProgramFiles\Purrametric"
$shared = "$env:ProgramData\Purrametric"
$settings = "$env:APPDATA\Purrametric"
$uninstallKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{82bc7ff7-0bca-4737-88ba-8c00f7b4be1a}_is1'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$work = Join-Path $env:RUNNER_TEMP 'smoke-test'
$longestStep = [TimeSpan]::FromMinutes(4)
$prepareFailed = 7

function Assert($IsTrue, [string]$What) {
    if (-not $IsTrue) { throw "Not true: $What" }
    Write-Host "  $What"
}

function Wait-Until([scriptblock]$IsDone, [int]$Seconds = 30) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not (& $IsDone) -and $clock.Elapsed.TotalSeconds -lt $Seconds) {
        Start-Sleep -Milliseconds 250
    }
    [bool](& $IsDone)
}

# "Start-Process -Wait" would also wait for the app that Setup starts.
function Invoke-Setup([string]$Program, [string[]]$More, [int]$Expected = 0) {
    $log = Join-Path $work ("setup-{0:HHmmssfff}.log" -f (Get-Date))
    $arguments = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$log") + $More
    $process = Start-Process $Program -ArgumentList $arguments -PassThru
    $null = $process.Handle
    $hasEnded = $process.WaitForExit([int]$longestStep.TotalMilliseconds)
    if (-not $hasEnded -or $process.ExitCode -ne $Expected) {
        Get-Content $log -Tail 80 -ErrorAction SilentlyContinue | Out-Host
        Get-Content "$shared\setup.log" -Tail 40 -ErrorAction SilentlyContinue | Out-Host
        throw "$Program ended with code $($process.ExitCode), not $Expected"
    }
}

function Get-RegisteredDlls {
    $classes = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SOFTWARE\Classes\CLSID')
    foreach ($id in $classes.GetSubKeyNames()) {
        try { $server = $classes.OpenSubKey("$id\InprocServer32") } catch [Security.SecurityException] { continue }
        if ($server) {
            $dll = [string]$server.GetValue('')
            if ($dll -like '*purrametric_apo.dll') { $dll }
            $server.Dispose()
        }
    }
    $classes.Dispose()
}

function Get-App {
    Get-Process purrametric -ErrorAction SilentlyContinue
}

function Test-StartsWithWindows {
    [bool](Get-ItemProperty $runKey).PSObject.Properties['Purrametric']
}

function Assert-Installed([string]$Version) {
    $dll = "$app\apo\$Version\purrametric_apo.dll"
    Assert ((Get-ItemProperty $uninstallKey).DisplayVersion -eq $Version) "Windows lists $Version"
    Assert (Test-Path $dll) 'the audio part is there'
    Assert (@(Get-ChildItem "$app\apo").Count -eq 1) 'no other version of it is'
    $registered = @(Get-RegisteredDlls | Select-Object -Unique)
    Assert ($registered.Count -eq 1 -and $registered[0] -eq $dll) 'Windows would load exactly this one'
    foreach ($name in 'purrametric.exe', 'purrametric-host.exe') {
        $isOurs = (Get-FileHash "$app\$name").Hash -eq (Get-FileHash "$Programs\$name").Hash
        Assert $isOurs "$name is complete"
    }
}

function Assert-NothingLeft {
    $isGone = Wait-Until { -not (Test-Path $app) }
    if (-not $isGone) { Get-ChildItem $app -Recurse | ForEach-Object FullName | Out-Host }
    Assert $isGone 'the program folder is gone'
    Assert (-not (Test-Path $uninstallKey)) 'Windows no longer lists it'
    Assert (@(Get-RegisteredDlls).Count -eq 0) 'the audio part is no longer registered'
}

New-Item $work -ItemType Directory -Force | Out-Null
$Setup = (Resolve-Path $Setup).Path
$Programs = (Resolve-Path $Programs).Path
$current = [Diagnostics.FileVersionInfo]::GetVersionInfo("$Programs\purrametric.exe").FileVersion
$common = @{ Arch = $Arch; ThirdParty = $ThirdParty; Iscc = $Iscc; Out = $work }
$older = & "$PSScriptRoot\package.ps1" @common -Programs $Programs -Version '0.0.1'

# A host that never succeeds stands for a PC on which the audio part can't be registered.
$broken = Join-Path $work 'broken'
Copy-Item $Programs $broken -Recurse
Copy-Item "$env:SystemRoot\System32\where.exe" "$broken\purrametric-host.exe" -Force
$failing = & "$PSScriptRoot\package.ps1" @common -Programs $broken -Version '99.0.0'

Write-Host 'A first installation that fails'
Invoke-Setup $failing -Expected $prepareFailed
Assert-NothingLeft

Write-Host 'First installation'
Invoke-Setup $older
Assert-Installed '0.0.1'
Assert (Test-Path "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\Purrametric.lnk") 'it is in the Start menu'
$atSignIn = (Get-ItemProperty $runKey).Purrametric
Assert ($atSignIn -like "*$app\purrametric.exe*--tray*") 'it starts with Windows'
$rights = (Get-Acl "$shared\devices").Access | Where-Object {
    $_.IdentityReference -eq 'BUILTIN\Users' -and $_.FileSystemRights -match 'Modify'
}
Assert $rights 'everyone may write what the audio part should do'
$otherRights = (Get-Acl $shared).Access | Where-Object {
    $_.IdentityReference -notin 'BUILTIN\Administrators', 'NT AUTHORITY\SYSTEM' -and
    $_.FileSystemRights -notin 'ReadAndExecute', 'ReadAndExecute, Synchronize'
}
Assert (-not $otherRights) 'only administrators may change the folder around it'

Write-Host 'Update while the app runs and the audio part is loaded'
Remove-ItemProperty $runKey Purrametric
[void][Runtime.InteropServices.NativeLibrary]::Load("$app\apo\0.0.1\purrametric_apo.dll")
$first = Start-Process "$app\purrametric.exe" '--tray' -PassThru
Start-Sleep -Seconds 5
$canRun = -not $first.HasExited
if (-not $canRun) {
    Write-Host '::warning::The app does not run on this machine, so ending and restarting it was not tried.'
}
Invoke-Setup $Setup '/UPDATE=1'
Assert-Installed $current
Assert (-not (Test-StartsWithWindows)) 'starting with Windows stays off'
if ($canRun) {
    Assert $first.HasExited 'the old app has ended'
    Assert (Wait-Until { Get-App }) 'the new one runs'
}

Write-Host 'The same version once more'
Invoke-Setup $Setup
Assert-Installed $current

Write-Host 'An update that fails'
Invoke-Setup $failing '/UPDATE=1' -Expected $prepareFailed
Assert-Installed $current
if ($canRun) { Assert (Wait-Until { Get-App }) 'the old version runs again' }

Write-Host 'Uninstalling'
New-Item $settings -ItemType Directory -Force | Out-Null
Set-Content "$settings\smoke-test.txt" 'kept'
Set-ItemProperty $runKey Purrametric 'left over'
Invoke-Setup "$app\unins000.exe"
Assert-NothingLeft
Assert (-not (Get-App)) 'the app has ended'
Assert (Wait-Until { -not (Test-Path $shared) }) 'the shared folder is gone'
Assert (Wait-Until { -not (Test-StartsWithWindows) }) 'it does not start with Windows'
Assert (Test-Path "$settings\smoke-test.txt") 'settings and presets are still there'
