# Restore the .NET Framework 4.7.2 helper's actual x64 assembly references.
# System.Management, System.IO.Compression and System.Numerics ship with Windows.
param([Parameter(Mandatory = $true)][string]$Destination)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Add-Type -AssemblyName System.IO.Compression.FileSystem

$Destination = [IO.Directory]::CreateDirectory($Destination).FullName
$cache = $env:LITEPULSE_SENSOR_CACHE
if (!$cache) { $cache = Join-Path $env:LOCALAPPDATA 'LitePulse\build\nuget' }

function Test-FileDigest([string]$Path, [string]$Digest) {
    if (![IO.File]::Exists($Path)) { return $false }
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $bytes = $sha.ComputeHash([IO.File]::ReadAllBytes($Path))
        [BitConverter]::ToString($bytes).Replace('-', '') -eq $Digest
    } finally { $sha.Dispose() }
}

foreach ($item in Import-Csv -LiteralPath (Join-Path $PSScriptRoot 'packages.lock')) {
    $dll = Join-Path $Destination ($item.Package + '.dll')
    if (Test-FileDigest $dll $item.AssetSHA256) { continue }

    $id = $item.Package.ToLowerInvariant()
    $version = $item.Version
    $file = "$id.$version.nupkg"
    $package = Join-Path $cache $file
    $tmp = [IO.Path]::GetRandomFileName()
    $download = Join-Path $cache $tmp
    $staged = Join-Path $Destination $tmp
    try {
        if (!(Test-FileDigest $package $item.PackageSHA256)) {
            if ($env:CARGO_NET_OFFLINE -in 'true', '1') {
                throw "Offline and no verified package in $cache"
            }
            [void][IO.Directory]::CreateDirectory($cache)
            $url = "https://api.nuget.org/v3-flatcontainer/$id/$version/$file"
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $download -TimeoutSec 90
            if (!(Test-FileDigest $download $item.PackageSHA256)) {
                throw "Package SHA256 mismatch for $url"
            }
            Move-Item -LiteralPath $download -Destination $package -Force
        }

        $zip = [IO.Compression.ZipFile]::OpenRead($package)
        try {
            $entry = $zip.GetEntry($item.Asset)
            if (!$entry) { throw "Missing $($item.Asset)" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $staged)
        } finally {
            $zip.Dispose()
        }
        if (!(Test-FileDigest $staged $item.AssetSHA256)) {
            throw "DLL SHA256 mismatch for $($item.Asset)"
        }
        Move-Item -LiteralPath $staged -Destination $dll -Force
    } catch {
        throw "LitePulse sensors could not restore $file. $($_.Exception.Message)"
    } finally {
        Remove-Item -LiteralPath $download, $staged -Force -ErrorAction SilentlyContinue
    }
}
