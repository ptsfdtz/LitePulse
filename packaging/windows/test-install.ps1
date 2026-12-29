# Exercise the real release artifact on a clean Windows runner.
$ErrorActionPreference = 'Stop'
$dist = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..\dist").Path
$setup = Join-Path $dist 'LitePulse-Setup-x64.exe'
$portable = Join-Path $dist 'LitePulse.exe'
$folder = Join-Path ([IO.Path]::GetTempPath()) ("LitePulse test " + [guid]::NewGuid())
$app = Join-Path $folder 'LitePulse.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'LitePulse.lnk'
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{2BED21A8-EA40-4B62-95F7-7755F9621D35}_is1'
if ((Test-Path -LiteralPath $link) -or (Test-Path -LiteralPath $registration)) {
    throw 'Run the installer test with a clean user profile.'
}

function Invoke-SetupTest([string]$File, [string]$Options) {
    $process = Start-Process -FilePath $File -WindowStyle Hidden -Wait -PassThru -ArgumentList (
        '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART ' + $Options)
    if ($process.ExitCode -ne 0) { throw "$File exited with $($process.ExitCode)" }
}

$shell = New-Object -ComObject WScript.Shell
foreach ($language in 'zh', 'en') {
    Invoke-SetupTest $setup ('/LANG=' + $language + ' /DIR="' + $folder + '"')
    $entry = Get-ItemProperty -LiteralPath $registration
    if ($entry.DisplayVersion -ne (Get-Item -LiteralPath $portable).VersionInfo.ProductVersion -or
        $shell.CreateShortcut($link).TargetPath -ne $app -or
        (Get-FileHash -LiteralPath $portable).Hash -ne (Get-FileHash -LiteralPath $app).Hash) {
        throw 'Installed version, shortcut or executable does not match.'
    }
}
Invoke-SetupTest (Join-Path $folder 'unins000.exe') ''
foreach ($path in $link, $registration, $app) {
    if (Test-Path -LiteralPath $path) { throw "Uninstall left $path behind." }
}
