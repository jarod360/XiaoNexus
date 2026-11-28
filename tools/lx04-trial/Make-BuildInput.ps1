param([string]$Root = 'D:\LX04', [Parameter(Mandatory=$true)][string]$Backup)
$ErrorActionPreference = 'Stop'
$Backup = (Resolve-Path $Backup).Path
& "$Root\platform-tools\adb.exe" start-server
if ($LASTEXITCODE -ne 0) { throw 'ADB failed' }
$publicKey = Join-Path $env:USERPROFILE '.android\adbkey.pub'
if (!(Test-Path $publicKey)) { throw 'ADB public key missing. Check ADB initialization.' }
$inputDir = Join-Path $Backup 'build-input'
New-Item -ItemType Directory $inputDir | Out-Null
$zip = Join-Path $Backup 'magisk-extract.zip'
Copy-Item "$Root\Magisk-v30.7.apk" $zip
Expand-Archive $zip (Join-Path $Backup 'magisk-extract')
$apk = Join-Path $Backup 'magisk-extract'
foreach ($name in 'magisk','magiskinit','init-ld') { Copy-Item "$apk\lib\armeabi-v7a\lib$name.so" "$inputDir\$name" }
Copy-Item "$apk\lib\x86_64\libmagiskboot.so" "$inputDir\magiskboot"
Copy-Item "$apk\assets\boot_patch.sh" $inputDir
Copy-Item "$apk\assets\stub.apk" $inputDir
Copy-Item "$Backup\critical\boot_b.bin" $inputDir
Copy-Item $publicKey "$inputDir\adb_keys"
Compress-Archive "$inputDir\*" "$Backup\lx04-build-input.zip"
Write-Host "Created $Backup\lx04-build-input.zip. Continue with WSL build."
