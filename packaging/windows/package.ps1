# Run after cargo build --release --locked. No machine-wide tool install needed.
param(
    [string] $Executable = 'target\release\litepulse.exe',
    [string] $OutputDirectory = 'dist'
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.IO.Compression.FileSystem

$root = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..").Path
Push-Location -LiteralPath $root
try {
    $inputFile = Get-Item -LiteralPath $Executable
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'litepulse').version
    if (!$version -or $inputFile.VersionInfo.ProductName -ne 'LitePulse' -or
        $inputFile.VersionInfo.ProductVersion -cne $version) {
        throw 'Expected a LitePulse executable matching Cargo.toml. Rebuild the release first.'
    }

    # Verify the entire NuGet package before extracting the compiler, setup
    # engines and translations. Only the pinned archive is reused across runs.
    $cache = (New-Item -ItemType Directory -Path 'target\packaging' -Force).FullName
    $archive = Join-Path $cache 'tools.innosetup.7.1.1.nupkg'
    $digest = '116CC1548C861F2F9BB9AEF9B3017ED834E49804B6435853A8B6BA2E8F76BA67'
    if (!(Test-Path -LiteralPath $archive)) {
        $uri = 'https://api.nuget.org/v3-flatcontainer/tools.innosetup/7.1.1/tools.innosetup.7.1.1.nupkg'
        Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $archive -TimeoutSec 120
    }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $digest) {
        throw "Unexpected installer compiler checksum. Remove $archive and retry."
    }

    $out = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
    $app = Join-Path $out 'LitePulse.exe'
    $setup = Join-Path $out 'LitePulse-Setup-x64.exe'
    Copy-Item -LiteralPath $inputFile.FullName -Destination $app -Force
    $tools = Join-Path $cache ([guid]::NewGuid().ToString('N'))
    try {
        [IO.Compression.ZipFile]::ExtractToDirectory($archive, $tools)
        & "$tools\tools\ISCC.exe" --quiet --no-ide-signtools "--define=SourceExe=$app" "--output-dir=$out" "$PSScriptRoot\LitePulse.iss"
        if ($LASTEXITCODE -ne 0 -or (Get-Item -LiteralPath $setup).VersionInfo.ProductVersion.Trim() -cne $version) {
            throw 'Installer compilation or version check failed.'
        }
    } finally {
        if ((Test-Path -LiteralPath $tools) -and (Split-Path (Resolve-Path -LiteralPath $tools).Path -Parent) -eq $cache) {
            Remove-Item -LiteralPath $tools -Recurse -Force
        }
    }
    foreach ($file in $app, $setup) {
        $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        $name = Split-Path $file -Leaf
        # Release verification runs on Linux. Always write one LF, including on Windows.
        [IO.File]::WriteAllText("$file.sha256", "$hash  $name" + [char]10, [Text.Encoding]::ASCII)
        Write-Output "$name $version  $hash"
    }
} finally {
    Pop-Location
}
