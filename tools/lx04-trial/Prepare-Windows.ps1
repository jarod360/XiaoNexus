param([string]$Root = 'D:\LX04')
$ErrorActionPreference = 'Stop'
function CheckExit { if ($LASTEXITCODE -ne 0) { throw "Command failed, exit code $LASTEXITCODE" } }
New-Item -ItemType Directory -Force $Root | Out-Null
Set-Location $Root
Get-Command curl.exe -ErrorAction Stop | Out-Null
function Download($Url, $Name, $Hash) {
    $p = Join-Path $Root $Name
    if (Test-Path $p) {
        if (!$Hash -or (Get-FileHash $p -Algorithm SHA256).Hash -eq $Hash) {
            Write-Host "Using existing $Name"
            return
        }
        Write-Host "Hash mismatch; downloading again: $Name"
    }
    Write-Host "Downloading $Name from $Url"
    $temp = "$p.part"
    try {
        & curl.exe --location --fail --retry 3 --retry-delay 2 --connect-timeout 30 --output $temp $Url
        CheckExit
        if ($Hash -and (Get-FileHash $temp -Algorithm SHA256).Hash -ne $Hash) { throw "Hash mismatch: $Name" }
        Move-Item -LiteralPath $temp -Destination $p -Force
    } finally {
        if (Test-Path $temp) { Remove-Item -LiteralPath $temp -Force }
    }
}
Download 'https://github.com/daynix/UsbDk/releases/download/v1.00-22/UsbDk_1.0.22_x64.msi' 'UsbDk_1.0.22_x64.msi' '91F6F695E1E13C656024E6D3B55620BF08D8835EF05EE0496935BA6BB62466A5'
Download 'https://github.com/topjohnwu/Magisk/releases/download/v30.7/Magisk-v30.7.apk' 'Magisk-v30.7.apk' 'E0D32D2123532860F97123D927B1BB86C4E08E6FD8A48BFC6B5BEE0AFAE9EBD5'
Download 'https://dl.google.com/android/repository/platform-tools_r37.0.1-win.zip' 'platform-tools.zip' ''
if (!(Test-Path '.\platform-tools\adb.exe')) { Expand-Archive '.\platform-tools.zip' -DestinationPath $Root }
if (!(Test-Path '.\mtkclient')) {
    git clone https://github.com/bkerler/mtkclient.git
    CheckExit
    git -C mtkclient checkout 7cb40e727727dfe3faa065eefb29b16ed29bbdf1
    CheckExit
}
$revision = git -C mtkclient rev-parse HEAD
CheckExit
if ($revision -ne '7cb40e727727dfe3faa065eefb29b16ed29bbdf1') { throw 'Unexpected mtkclient revision' }
Copy-Item (Join-Path $PSScriptRoot 'compat\usblib.py') '.\mtkclient\mtkclient\Library\Connection\usblib.py' -Force
if (!(Test-Path '.\mtk-venv\Scripts\python.exe')) { py -3.13 -m venv mtk-venv; CheckExit }
& '.\mtk-venv\Scripts\python.exe' -m pip install pyusb pycryptodome pycryptodomex colorama pyserial capstone keystone-engine unicorn
CheckExit
& '.\platform-tools\adb.exe' start-server
CheckExit
Write-Host 'Ready. Install UsbDk_1.0.22_x64.msi, then follow the tutorial.'
