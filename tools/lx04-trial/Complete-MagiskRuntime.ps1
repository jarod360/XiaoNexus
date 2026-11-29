param(
    [Parameter(Mandatory=$true)][string]$AdbPath,
    [Parameter(Mandatory=$true)][string]$Device,
    [Parameter(Mandatory=$true)][string]$MagiskApk
)
$ErrorActionPreference = 'Stop'
if ($Device -notmatch '^[A-Za-z0-9_./:-]+$') { throw 'Invalid ADB device' }
if ((Get-FileHash -LiteralPath $MagiskApk -Algorithm SHA256).Hash -ne 'E0D32D2123532860F97123D927B1BB86C4E08E6FD8A48BFC6B5BEE0AFAE9EBD5') {
    throw 'Supply the verified official Magisk v30.7 APK used by the boot build.'
}
function Adb {
    param([Parameter(ValueFromRemainingArguments=$true)][string[]]$Arguments)
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $AdbPath
    $quoted = @('-s', $Device) + $Arguments | ForEach-Object { '"' + $_.Replace('"','\"') + '"' }
    $info.Arguments = $quoted -join ' '
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($info)
    try {
        $process.StandardInput.Close()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(120000)) { $process.Kill(); throw 'ADB timed out. Check the USB or wireless connection.' }
        $message = $stderr.Result
        if ($process.ExitCode -ne 0) { throw "ADB failed: $message" }
        if ($message) { Write-Host $message.Trim() }
        return $stdout.Result.Trim()
    } finally { $process.Dispose() }
}
if ((Adb shell su -c 'id -u').Trim() -ne '0') { throw 'Root is required' }
$stage = Join-Path (Split-Path (Resolve-Path $MagiskApk).Path -Parent) ('magisk-runtime-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $MagiskApk).Path)
try {
    $entries = @{
        'busybox'='lib/armeabi-v7a/libbusybox.so'
        'magisk'='lib/armeabi-v7a/libmagisk.so'
        'magiskboot'='lib/armeabi-v7a/libmagiskboot.so'
        'magiskinit'='lib/armeabi-v7a/libmagiskinit.so'
        'magiskpolicy'='lib/armeabi-v7a/libmagiskpolicy.so'
        'addon.d.sh'='assets/addon.d.sh'
        'boot_patch.sh'='assets/boot_patch.sh'
        'util_functions.sh'='assets/util_functions.sh'
        'stub.apk'='assets/stub.apk'
    }
    foreach ($name in $entries.Keys) {
        $entry = $zip.GetEntry($entries[$name])
        if (!$entry -or $entry.Length -eq 0) { throw "Missing official APK entry: $name" }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,(Join-Path $stage $name))
    }
} finally { $zip.Dispose() }
$stamp = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0,8)
$remote = '/data/local/tmp/xn-magisk-' + [Guid]::NewGuid().ToString('N')
Adb push $stage $remote | Out-Host
Adb shell su -c "mkdir -p /data/adb/magisk; tar -cf /data/adb/magisk-before-$stamp.tar -C /data/adb magisk" | Out-Null
foreach ($file in Get-ChildItem -LiteralPath $stage -File) {
    $name = $file.Name
    $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    Adb shell su -c "cp $remote/$name /data/adb/magisk/$name.new" | Out-Null
    Adb shell su -c "chmod 700 /data/adb/magisk/$name.new" | Out-Null
    $actual = (Adb shell su -c "sha256sum /data/adb/magisk/$name.new").Split()[0]
    if ($actual -ne $hash) { throw "Runtime readback mismatch: $name" }
    Adb shell su -c "mv /data/adb/magisk/$name.new /data/adb/magisk/$name" | Out-Null
}
Write-Host 'MAGISK_RUNTIME_READY. Reboot normally, then verify service.d and /cache/magisk.log.'
Write-Host "Official APK extraction retained at $stage"

