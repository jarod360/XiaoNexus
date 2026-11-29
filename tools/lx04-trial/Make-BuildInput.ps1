param([string]$Root = 'D:\LX04', [Parameter(Mandatory=$true)][string]$Backup)
$ErrorActionPreference = 'Stop'
$Backup = (Resolve-Path $Backup).Path
& "$Root\platform-tools\adb.exe" start-server
if ($LASTEXITCODE -ne 0) { throw 'ADB failed' }
$publicKey = Join-Path $env:USERPROFILE '.android\adbkey.pub'
if (!(Test-Path $publicKey)) { throw 'ADB public key missing. Check ADB initialization.' }
$magisk = Join-Path $Root 'Magisk-v30.7.apk'
if ((Get-FileHash -LiteralPath $magisk -Algorithm SHA256).Hash -ne 'E0D32D2123532860F97123D927B1BB86C4E08E6FD8A48BFC6B5BEE0AFAE9EBD5') { throw 'Magisk APK hash mismatch' }
$stock = Join-Path $Backup 'critical\boot_b.bin'
if ((Get-FileHash -LiteralPath $stock -Algorithm SHA256).Hash -ne 'abf6d12481188b4ae08b1ed2573c2f12f9efe7b9b3d6fc651d686be9cc65ddd4') { throw 'Stock boot hash mismatch' }
$inputDir = Join-Path $Backup ('build-input-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $inputDir | Out-Null
$output = Join-Path $Backup 'lx04-build-input.zip'
$temp = "$inputDir.zip"
try {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $files = @{
        'lib/armeabi-v7a/libmagisk.so' = 'magisk'
        'lib/armeabi-v7a/libmagiskinit.so' = 'magiskinit'
        'lib/armeabi-v7a/libinit-ld.so' = 'init-ld'
        'lib/x86_64/libmagiskboot.so' = 'magiskboot'
        'assets/boot_patch.sh' = 'boot_patch.sh'
        'assets/stub.apk' = 'stub.apk'
    }
    $archive = [System.IO.Compression.ZipFile]::OpenRead($magisk)
    try {
        foreach ($name in $files.Keys) {
            $entry = $archive.GetEntry($name)
            if ($null -eq $entry -or $entry.Length -eq 0) { throw "Missing APK entry: $name" }
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $inputDir $files[$name]), $false)
        }
    } finally {
        $archive.Dispose()
    }
    Copy-Item -LiteralPath $stock -Destination $inputDir
    Copy-Item -LiteralPath $publicKey -Destination (Join-Path $inputDir 'adb_keys')
    [System.IO.Compression.ZipFile]::CreateFromDirectory($inputDir, $temp)
    Move-Item -LiteralPath $temp -Destination $output -Force
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Force }
    if (Test-Path -LiteralPath $inputDir) { Remove-Item -LiteralPath $inputDir -Recurse -Force }
}
Write-Host "Created $Backup\lx04-build-input.zip. Continue with WSL build."
