# 部署前先获取RootAdb步骤

本文从中国版小爱触屏音箱 LX04 的原厂 **2.42.118** 开始，讲解 Windows 电脑准备工具、接住下载窗口、备份、生成本机启动镜像、试装、验证 ADB/root，以及立即屏蔽系统升级的方法。

**2026-11-28 实机验证：Windows + 独立 Debian 11（x86_64）构建路线已按本教程完整走通。** 已完成原厂关键分区及全盘 eMMC（USER、BOOT1、BOOT2，包含 userdata）备份、启动候选与锁配置候选生成、试装及读回校验、正常 B 槽启动、USB ADB/root 验证、系统升级屏蔽和无线 ADB 连接。WSL 构建及完整备份回写恢复仍需单独验证；XiaoNexus 服务与门铃业务恢复另行验收。

本教程的设备范围是 LX04、MT8167、Android 8.1，且原厂 B 槽镜像符合下文 SHA256。**2.42.206 尚未验证**，遇到版本、镜像或分区检查失败就停在该步。

## 1. 先准备这些东西

- 一台 Windows 10/11 x64 电脑，预留至少 15 GB 空间。
- LX04 原装供电和一根确定能传数据的 USB 线。
- 能访问 GitHub、Google 下载站和 Python 包源的网络。
- 从 [Python 官网](https://www.python.org/downloads/windows/) 安装 Python 3.13 x64，安装时勾选 Python Launcher。
- 从 [Git 官网](https://git-scm.com/download/win) 安装 Git for Windows，安装选项保持默认。
- 首次生成候选镜像时需要 Linux 构建环境。复用本机已有且核验通过的候选镜像时，可以跳过构建。

本流程会修改启动分区与启动锁配置。每台机器必须先保存自己的备份。备份里有校准、账号和设备信息，请保存在自己的电脑及另一份离线副本中。

## 2. 下载项目，打开正确的窗口

按 Win 键，输入 PowerShell，打开“Windows PowerShell”。下面每一整块命令都可以复制到该窗口，按 Enter 执行。执行策略参数只对这次启动的脚本进程生效。

```powershell
New-Item -ItemType Directory -Force D:\LX04 | Out-Null
if (Test-Path 'D:\LX04\XiaoNexus\.git') {
    git -C D:\LX04\XiaoNexus pull --ff-only origin main
} else {
    git clone https://github.com/jarod520/XiaoNexus.git D:\LX04\XiaoNexus
}
if ($LASTEXITCODE -ne 0) { throw 'XiaoNexus repository preparation failed' }
Set-Location D:\LX04
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\XiaoNexus\tools\lx04-trial\Prepare-Windows.ps1 -Root D:\LX04
```

最后应显示 `Ready`。红字、下载失败或哈希不匹配时，保留报错并停下。准备脚本使用 Windows 自带的 curl.exe 下载，自动跟随重定向，遇到临时网络错误最多重试 3 次，并显示正在下载的文件名。下载先写入临时文件，成功后才保存为正式文件。网络恢复后可以重新执行上面整块命令，已有仓库会更新，已下载且校验通过的文件会复用。若网络持续无法访问 GitHub 或 Google 下载站，仍需先恢复网络连接。脚本固定 mtkclient 提交，下载 Magisk 与 UsbDk 时校验已记录的 SHA256。

准备后目录如下。

```text
D:\LX04\
  XiaoNexus\tools\lx04-trial\  本教程全部项目脚本
  mtkclient\                   固定版本下载工具
  mtk-venv\                    Python 独立环境
  platform-tools\adb.exe       Android 调试工具
  UsbDk_1.0.22_x64.msi          USB 驱动安装包
  Magisk-v30.7.apk              构建启动镜像使用
```

### 工具下载链接和提供方式

准备脚本会完成下表中的下载或创建操作。需要手动下载时，点击对应链接。先安装 Python 3.13 和 Git，之后再运行准备脚本。

| 文件或目录 | 仓库如何提供 | 手动下载 |
| --- | --- | --- |
| XiaoNexus 工具脚本 | 仓库直接包含 | [打开脚本目录](../tools/lx04-trial) |
| mtkclient 固定版本 | 准备脚本下载固定提交 | [源码 ZIP](https://github.com/bkerler/mtkclient/archive/7cb40e727727dfe3faa065eefb29b16ed29bbdf1.zip) |
| mtk-venv | 准备脚本在本机创建，自动下载依赖 | 无需单独下载，先安装 [Python 3.13](https://www.python.org/downloads/windows/) |
| platform-tools | 准备脚本从 Google 下载 | [37.0.1 Windows ZIP](https://dl.google.com/android/repository/platform-tools_r37.0.1-win.zip) |
| UsbDk 驱动 | 准备脚本下载并校验 | [1.0.22 x64 MSI](https://github.com/daynix/UsbDk/releases/download/v1.00-22/UsbDk_1.0.22_x64.msi) |
| Magisk APK | 准备脚本下载并校验 | [30.7 APK](https://github.com/topjohnwu/Magisk/releases/download/v30.7/Magisk-v30.7.apk) |

手动下载 mtkclient 后仍要应用本工具包的 Windows 兼容文件，准备脚本会自动完成这一步。`mtk-venv` 不能从别人的电脑直接复制使用，因为虚拟环境会记录本机路径。

工具的来源、许可与验证范围见 [SOURCES.md](../tools/lx04-trial/SOURCES.md)。外部工具由准备脚本从原发布地址取得；设备镜像、备份与授权文件由后续步骤在本地生成。

## 3. 安装 UsbDk 驱动

在资源管理器打开 `D:\LX04`，双击 `UsbDk_1.0.22_x64.msi`，按提示安装。出现 Windows 权限提示时选择“是”。若安装器要求重启，先重启电脑。

重新打开 PowerShell，执行下面命令检查驱动。

```powershell
& 'C:\Program Files\UsbDk Runtime Library\UsbDkController.exe' -n
```

看到 `Enumerate USB devices` 和 USB 列表表示工具能运行。这里暂时没有小爱也可以继续。`Enumeration failed` 或找不到文件时，先修复驱动安装。

## 4. 确认镜像来源

**本次 Windows 电脑没有安装 WSL 或 Ubuntu。** 本次恢复复用了同一台 LX04 的旧候选镜像。旧镜像曾通过 `build_lx04_offline.py` 在 Home Assistant 的 Linux 环境构建，随后回传 Windows 保存。本次先读取现场分区与旧备份比对，完全一致后试装成功。

请按自己的材料选择路径。

- 有这台机器自己的原始备份与候选文件时，先完成第 6 节现场备份。比对本次 `boot_a.bin`、`boot_b.bin`、`seccfg.bin`、`para.bin` 与旧原件的 SHA256 全部相同后，将旧候选目录里的 `boot_b-adb.img`、`manifest.json`、`seccfg-unlocked.bin`、`seccfg-validation.json` 复制到本次备份的 `candidates` 目录，然后跳到第 10 节。构建候选时所用的 ADB 私钥必须仍在当前电脑上。
- 首次处理这台音箱、没有可复用候选文件时，按第 6～9 节生成本机候选。第 9 节需要 Linux。可以使用已有的 Linux 机器，也可以选择下面的 Ubuntu WSL 环境。

### 可选的 Ubuntu WSL 环境

以下是给没有 Linux 环境的读者提供的替代准备方案，尚未在本次 Windows 电脑安装和端到端验证。首次安装可能要求重启 Windows，应在设备读写开始前完成。

以管理员身份打开 PowerShell，执行。

```powershell
wsl --install -d Ubuntu
```

按 Windows 提示重启，打开 Ubuntu，建立 Linux 用户名和密码。输入密码时屏幕没有字符回显属于正常现象。在 Ubuntu 中**逐行执行**下面两条命令。

```bash
sudo apt update
sudo apt install -y python3 unzip
```

后续 USB 操作在 Windows PowerShell 中运行。Linux 环境用于离线构建镜像。

## 5. 理解 10 秒窗口与插拔顺序

原厂系统正常开机时，ADB 列表可能为空。设备下载接口只短暂出现，所以必须**先运行程序等待，再触发接口**。

每次本文写“重新进入下载模式”时，都按下面顺序操作。

1. 确认 PowerShell 已显示 `Waiting for PreLoader VCOM`。
2. USB 数据线保持连接电脑与音箱。
3. 给音箱断电。
4. 按住音量＋，重新接上供电。
5. 看到 `Device detected` 后可以松开按键，保持电源和 USB 连接。

Windows 中的接口会从 `MediaTek USB Port`、`0E8D:0003`，变成 `MediaTek DA USB VCOM`、`0E8D:2001`。COM 端口编号因电脑而异。程序会自动握手，无需在接口出现后再手动输入命令。

若音箱进入普通桌面，而程序仍在输出等待提示，说明这一轮没有接住，保持程序运行再按上述顺序触发。

## 6. 读取本机关键备份

打开 Windows PowerShell，执行。

```powershell
Set-Location D:\LX04
& .\mtk-venv\Scripts\python.exe .\XiaoNexus\tools\lx04-trial\lx04.py backup --backup D:\LX04\private\first-118
```

现在按第 5 节重新进入下载模式。程序读取 GPT 和 11 个关键分区，并独立再读一次进行比对。它需要数分钟，保持连接直到出现 `BACKUP_COMPLETE`。

备份目录必须是新目录。程序拒绝覆盖已有备份。中途失败的目录应保留，下一次使用另一个新名称，并把后续命令中的目录一起改成新名称。

`complete.json` 标志关键备份完成。该脚本保存启动与身份相关分区，**userdata 和全盘 eMMC 备份还需另外做**。如果要保留全部原厂个人数据，可在这个阶段完成全盘备份再往下走，方法见本节末尾。

```powershell
Get-FileHash D:\LX04\private\first-118\critical\boot_b.bin
```

本教程接受的原厂 B 槽启动镜像 SHA256 为。

```text
abf6d12481188b4ae08b1ed2573c2f12f9efe7b9b3d6fc651d686be9cc65ddd4
```

不同就停止，不能删除构建脚本里的校验来强行继续。请把整个 `private\first-118` 目录再复制到另一个离线存储位置。

完整备份需要额外空间和时间。先 Ctrl+C 退出已完成任务，在 `D:\LX04\mtkclient` 运行本工具包 `historical\lx04_read_gpt.py` 的只读 `rf` 命令，分别指定三个新文件，完成一项后下一项需重新进入下载模式。

```powershell
Set-Location D:\LX04\mtkclient
$env:PYTHONPATH = 'D:\LX04\mtkclient'
& ..\mtk-venv\Scripts\python.exe ..\XiaoNexus\tools\lx04-trial\historical\lx04_read_gpt.py rf D:\LX04\private\first-118\emmc-user.bin --parttype user
& ..\mtk-venv\Scripts\python.exe ..\XiaoNexus\tools\lx04-trial\historical\lx04_read_gpt.py rf D:\LX04\private\first-118\emmc-boot1.bin --parttype boot1
& ..\mtk-venv\Scripts\python.exe ..\XiaoNexus\tools\lx04-trial\historical\lx04_read_gpt.py rf D:\LX04\private\first-118\emmc-boot2.bin --parttype boot2
```

先执行前两行设置工作目录和 Python 模块搜索路径（每次新开 PowerShell 窗口都需重新设置），否则历史脚本可能报 `ModuleNotFoundError: No module named 'mtkclient'`。随后三条备份命令逐条执行，每一条都先等待程序，再触发接口。USER 全区可能需要数小时。全部成功后记录三个文件的 `Get-FileHash` 输出。这里使用的三个文件名必须事先不存在。

## 7. 生成本机锁配置候选

在 Windows PowerShell 执行，再按第 5 节重新进入下载模式。

```powershell
Set-Location D:\LX04
& .\mtk-venv\Scripts\python.exe .\XiaoNexus\tools\lx04-trial\lx04.py prepare --backup D:\LX04\private\first-118
```

出现 `PREPARE_COMPLETE` 才算成功。该步骤读取设备并核对备份，生成 `candidates\seccfg-unlocked.bin` 和校验信息。候选从这台设备的锁配置产生。

本机实际观察到的锁配置是 V3 格式标记，旧工具使用类名 `SecCfgV4` 处理。以解析、候选校验和往返重建通过为准。格式或状态不符合时会停止。

## 8. 准备本机 ADB 授权和 Linux 构建输入

在 Windows PowerShell 执行。

```powershell
Set-Location D:\LX04
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\XiaoNexus\tools\lx04-trial\Make-BuildInput.ps1 -Root D:\LX04 -Backup D:\LX04\private\first-118
```

成功后应出现 `lx04-build-input.zip`。它包含本机原厂 boot_b、Magisk 组件和本电脑的 ADB 公钥。对应私钥仍在 Windows 用户目录 `.android\adbkey`。保留这个私钥；换电脑时需要重新授权或重建授权列表。

该入口使用本电脑的公钥。历史构建中还合并过已有的厂方公钥；新入口的授权列表以本电脑的公钥为准。不要把他人的授权列表或候选镜像当作通用安装包。

## 9. 首次生成候选镜像时，在 Linux 离线构建

以下 A、B 两种方式任选一种，不需要重复执行。构建工具 magiskboot 需要 Linux x86_64 环境。

### 方式 A：独立 Linux 服务器（Debian、Ubuntu 或已有的 Home Assistant Linux 环境）

1. 将 Windows 上的两个文件上传到 Linux 服务器的同一个目录：

   - `D:\LX04\private\first-118\lx04-build-input.zip`
   - `D:\LX04\XiaoNexus\tools\lx04-trial\build_boot_linux.py`

   以下以 Linux 目录 `/root/123` 为例，实际使用其他目录时替换路径。

2. 在 Linux 终端执行：

```bash
cd /root/123
python3 build_boot_linux.py .
```

3. 成功后会生成以下两个文件：

```text
/root/123/build-b/boot_b-adb.img
/root/123/build-b/manifest.json
```

4. 使用 SCP、SFTP 或现有文件传输工具，将上述两个文件直接下载到 Windows 的以下目录（保留原文件名）：

```text
D:\LX04\private\first-118\candidates\
```

**独立 Linux 服务器方式不需要在 Windows 创建 build-b 目录，也不需要执行方式 B 中的 Copy-Item 命令。** 下载完成后直接进行本节末尾的文件检查。

### 方式 B：Windows 本地 WSL（Ubuntu）

如果选择第 4 节的 WSL 方案，打开 Ubuntu 执行：

```bash
python3 /mnt/d/LX04/XiaoNexus/tools/lx04-trial/build_boot_linux.py /mnt/d/LX04/private/first-118
```

此时构建产物直接保存在 Windows 的 `D:\LX04\private\first-118\build-b` 目录中。构建成功后回到 Windows PowerShell 执行：

```powershell
Copy-Item D:\LX04\private\first-118\build-b\boot_b-adb.img D:\LX04\private\first-118\candidates\boot_b-adb.img
Copy-Item D:\LX04\private\first-118\build-b\manifest.json D:\LX04\private\first-118\candidates\manifest.json
```

### 两种方式的统一完成检查

构建成功后会打印 JSON，其中 `flashed` 为 `false`，表示完成离线构建，尚未刷写设备。脚本检查原厂哈希、镜像大小、启动头、原 ramdisk、加密与 verity 保留设置；ADB 仍保留认证。

在 Windows PowerShell 执行：

```powershell
Get-ChildItem D:\LX04\private\first-118\candidates
```

确认以下四个文件均已存在：

```text
boot_b-adb.img
manifest.json
seccfg-unlocked.bin
seccfg-validation.json
```

前两个来自第 9 节构建，后两个来自第 7 节。四个文件齐全后进入第 10 节，试装脚本仍会校验文件及设备状态。缺少文件时不要继续。

重复构建时，脚本拒绝覆盖 Linux 构建目录中的 build-b。先保留旧结果，另选新的构建目录并复制构建输入 ZIP，或由维护者检查失败原因后再处理。

## 10. 在同一连接内完成试装

先读清楚本步范围。脚本重新核对 GPT、两槽 boot、seccfg 和 para 与备份相同，并要求 B 槽优先。通过后写入 boot_b 和 seccfg 首个 512 字节，分别读回比较。若 B 槽不优先会拒绝继续，需要先分析本机启动状态。

```powershell
Set-Location D:\LX04
& .\mtk-venv\Scripts\python.exe .\XiaoNexus\tools\lx04-trial\lx04.py apply --backup D:\LX04\private\first-118
```

程序已等待后，按第 5 节重新进入下载模式。等待以下标志依次出现。

```text
Local candidate checks passed
Device matches backup: boot_a
Device matches backup: boot_b
Device matches backup: seccfg
Device matches backup: para
All prewrite checks passed; writing only boot_b and lock first sector
boot_b written and readback verified
Lock sector written and full lock partition verified
```

最后 JSON 中应有 `written: true`。试装结果同时写入本地 `candidates\flash-result.json`。写入期间保持连接。如果写入失败，原脚本会尝试恢复本机 boot_b 与锁配置原件，仍需查看恢复是否成功。

本轮实机遇到过这样的错误链。第一次握手和读取成功，但进程结束后重新打开 `0E8D:2001` 会报 `Couldn't get device configuration`。管理员权限也没有解决。本工具入口把核验和试装衔接在首次连接里，避免在中间关闭再打开接口。

## 11. 普通启动并验证 ADB/root

写入、读回校验都成功后松开所有按键。普通断电再通电，保持 USB 连接。等待音箱进入桌面后执行。

```powershell
Set-Location D:\LX04
& .\platform-tools\adb.exe devices -l
& .\platform-tools\adb.exe shell getprop sys.boot_completed
& .\platform-tools\adb.exe shell getprop ro.boot.slot_suffix
& .\platform-tools\adb.exe shell su -c id
```

成功结果包括设备状态 `device`、开机状态 `1`、槽位 `_b`，以及 `uid=0(root)`。如果显示 `unauthorized`，检查当前电脑是否仍使用构建候选时的 ADB 密钥，并查看音箱是否弹出授权提示。


### 补齐 Magisk 运行环境，确保开机脚本生效

2026-11-28 的恢复验证发现，刷入带 Magisk 的启动镜像后，ADB 与 `su` 可以立即工作，但新 userdata 下的 `/data/adb/magisk` 可能为空。日志会出现 `Magisk environment incomplete, abort`。此时无线 ADB、XiaoNexus 和门铃接收器的 service.d 开机脚本无法执行。

在第 11 节 root 验证成功后、配置开机常驻之前，运行工具包的运行环境补全脚本。示例以本文 D 盘目录为准，其他目录按实际路径替换。把设备序列号换成 `adb devices -l` 列出的 USB 序列号。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File D:\LX04\XiaoNexus\tools\lx04-trial\Complete-MagiskRuntime.ps1 -AdbPath D:\LX04\platform-tools\adb.exe -Device '你的USB序列号' -MagiskApk D:\LX04\Magisk-v30.7.apk
```

脚本验证官方 APK 的 SHA256，提取对应 ARM 运行文件，保存现有运行目录备份，逐文件上传并校验，再原子替换文件。出现 `MAGISK_RUNTIME_READY` 后，完成需要的 service.d 脚本配置，再普通重启音箱。

重启后核验。

```powershell
& D:\LX04\platform-tools\adb.exe -d shell su -c 'tail -n 30 /cache/magisk.log'
```

应看到 `Running service.d scripts` 及自己安装的脚本名称。本轮补齐运行文件后，已实测开机执行无线 ADB、门铃接收器、XiaoNexus 和勿扰脚本。此步骤使用官方 30.7 APK，保持与本教程构建的启动镜像版本相同。

## 12. 立即屏蔽小爱系统升级

root 验证成功后先做本步，避免自动升级覆盖启动改造。执行。

```powershell
& D:\LX04\platform-tools\adb.exe shell su -c 'pm disable-user --user 0 com.xiaomi.mico.romupdate'
& D:\LX04\platform-tools\adb.exe shell su -c 'am force-stop --user 0 com.xiaomi.mico.romupdate'
& D:\LX04\platform-tools\adb.exe shell pm list packages -d --user 0
```

应看到 `new state: disabled-user`，禁用列表包含 `package:com.xiaomi.mico.romupdate`。这是 118 实机核实的升级组件，禁用状态由 Android 保存，重启后保留。屏幕已经显示的升级提示可点取消。已经进入 recovery 安装阶段的更新需要另行判断。

需要恢复原厂升级时执行。

```powershell
& D:\LX04\platform-tools\adb.exe shell su -c 'pm enable --user 0 com.xiaomi.mico.romupdate'
```

后续装有 Web 开关的 XiaoNexus 版本，可在“系统升级”中勾选“屏蔽系统升级”，点“保存系统升级设置”。页面重新读取设备状态，显示“已屏蔽系统升级”。取消勾选并保存会恢复升级组件。

## 13. 可选，开启局域网无线 ADB

先确认小爱已连接 Wi-Fi，并保持 USB 数据线连接。下面的命令自动获取当前小爱的 wlan0 IPv4 地址，再开启无线 ADB 并连接，不需要手动填写 IP。每一步出错都会停止。

```powershell
$adb = 'D:\LX04\platform-tools\adb.exe'
$addr = & $adb -d shell ip -4 addr show wlan0
if ($LASTEXITCODE -ne 0) { throw 'USB ADB failed' }
$match = [regex]::Match(($addr -join "`n"), '\binet\s+(\d{1,3}(?:\.\d{1,3}){3})/')
if (!$match.Success) { throw 'No wlan0 IPv4 address. Connect the speaker to Wi-Fi first.' }
$ip = $match.Groups[1].Value
Write-Host "Speaker IP: $ip"
& $adb -d tcpip 5555
if ($LASTEXITCODE -ne 0) { throw 'Failed to enable TCP ADB' }
& $adb connect "${ip}:5555"
if ($LASTEXITCODE -ne 0) { throw 'Wireless ADB connection failed' }
& $adb devices -l
```

看到实际 IP 对应的 `connected to`（或 `already connected to`），且设备列表中该 IP 的状态为 `device` 才算成功。网络 ADB 仍需要密钥认证，请只在可信局域网使用。若没有获取到 IP，请先检查小爱的 Wi-Fi 连接；若存在多台 USB ADB 设备，请只保留本次操作的音箱。

要开机后也开启，将工具包中的开机脚本安装到 Magisk service.d。

```powershell
& D:\LX04\platform-tools\adb.exe -d push D:\LX04\XiaoNexus\tools\lx04-trial\lx04-wireless-adb.sh /data/local/tmp/lx04-wireless-adb.sh
& D:\LX04\platform-tools\adb.exe -d shell su -c 'cp /data/local/tmp/lx04-wireless-adb.sh /data/adb/service.d/00-lx04-wireless-adb.sh'
& D:\LX04\platform-tools\adb.exe -d shell su -c 'chmod 700 /data/adb/service.d/00-lx04-wireless-adb.sh'
```

`-d` 选择 USB 设备。USB 和无线设备同时在线后，其他命令也需添加 `-d` 或 `-s IP:5555` 选择目标。关闭持久无线 ADB 时删除这个开机脚本，将 `persist.adb.tcp.port` 设为 `-1`，然后通过 USB 执行 `adb usb`。

### 视频推送勿扰

V52.0.21 的管理页提供“视频推送勿扰”。勾选启用，选择开始和结束时间，点击“保存勿扰设置”。时间按北京时间计算，22:00 到次日 08:00 这类跨午夜时段也支持。开始时间和结束时间需要不同。

设置仅屏蔽小爱的门铃视频和来访语音。手机与电视继续推送。默认关闭，起止时间预填 22:00 和 08:00。规则保存在开机脚本中，Android 内核负责时段匹配。重启后由 Magisk 自动恢复。

当前恢复使用 HA 的 mi_cateye 集成。小爱 PiPup 0.29.2 接收器已恢复，用户确认来访语音与视频正常。首次生成镜像与恢复门铃是不同步骤，部署后仍应通过真实按铃检查三端显示、音量恢复与勿扰时段。

## 14. 需要回退时

只有自己的完整关键备份才能用于回退。以下命令在同连接内验证 GPT 和原件哈希，先保存待恢复区域现场，然后恢复 boot_b 和 seccfg 首扇区，并读回完整分区核验。

```powershell
Set-Location D:\LX04
& .\mtk-venv\Scripts\python.exe .\XiaoNexus\tools\lx04-trial\lx04.py restore --backup D:\LX04\private\first-118
```

程序等待后再按第 5 节触发接口。出现 `RESTORE_VERIFIED` 后普通断电通电。这个入口适用于启动镜像试装的回退，其他分区或 userdata 损坏需要另外分析。出现 `before-restore` 已存在时，保留现场并由维护者检查，避免覆盖第一次恢复现场。

## 15. 下一步部署 XiaoNexus

只有第 11 节全部通过，才进入项目安装阶段。从 [jarod520 Releases](https://github.com/jarod520/XiaoNexus/releases) 下载对应 ARMv7 安装包。原有门铃并发推送设备使用 Doorbell 包。按 [项目首页安装步骤](../README.md#从安装到第一次使用) 和安装器提示完成配置。

试装和 root 完成后，DeepSeek 密钥、小米登录态、门铃接收 APK、HA 推送配置仍需分别恢复。刷回原厂导致丢失的数据只能从自己的私有备份取回。

## 16. 常见情况

| 看到的情况 | 下一步 |
| --- | --- |
| 等待点一直输出，音箱进桌面 | 保持程序运行，再按第 5 节触发下载窗口 |
| 有 MediaTek COM 口但工具看不见 | 检查数据线、UsbDk 安装与 USB 口；关闭其他占用刷机口的软件 |
| 只显示 fuse library not installed | 本流程使用 USB/eMMC 读写，该提示本身不代表读写失败 |
| Couldn't get device configuration | 本轮会话打不开，重新触发下载窗口，使用同连接入口 |
| Backup mismatch / Device differs / B slot not preferred | 停止，保留日志，请维护者分析本机状态 |
| 镜像 SHA256 与教程不同 | 停止，可能是固件或启动镜像不同，需要适配 |
| 写入成功但 ADB 暂未出现 | 普通断电通电，等桌面启动，检查密钥和 USB 线 |
| 已 root 后又提示升级 | 立即执行第 12 节，核验禁用列表，取消屏幕提示 |
| more than one device/emulator | 添加 `-d` 选择 USB，或 `-s IP:5555` 选择无线连接 |

## 17. 实机验证记录与适用范围

### 2026-11-28：Windows + 独立 Debian 11 路线完整试装通过

维护者确认按修订后的教程完成全部试装步骤，包括原厂所有数据备份。实际验证范围如下：

| 项目 | 验证结果 |
| --- | --- |
| Windows 工具下载、依赖准备、UsbDk 驱动 | 通过 |
| GPT 及 11 个关键分区备份 | 通过 |
| eMMC USER、BOOT1、BOOT2 全盘读取备份（含 userdata） | 通过 |
| 原厂 B 槽启动镜像 SHA256 校验 | 通过 |
| 本机锁配置候选生成及校验 | 通过 |
| Windows 构建输入准备、Debian 11 独立离线构建 | 通过 |
| boot_b、锁配置首扇区写入及读回校验 | 通过 |
| 正常启动、B 槽启动、USB ADB 和 root | 通过 |
| 系统升级屏蔽、局域网无线 ADB 连接 | 通过 |

本次验证使用实际音箱和本机生成的 ADB 授权密钥，未使用通用预编译启动镜像。教程已根据试装过程中发现的问题修订下载、Python 模块路径、Magisk APK 提取、Linux 构建产物传输、成功日志及无线 ADB IP 获取说明。

### 尚未单独验证的范围

- WSL 本地构建路线尚未完成实机端到端验证。
- 完整 eMMC 备份已完成读取，但不等同于全盘回写恢复已通过；第 14 节回退入口的独立恢复验收仍需记录。
- 无线 ADB 开机脚本的重启后持久性仍需单独记录验收结果。
- 其他固件版本（包括 2.42.206）及其他硬件型号不在本次验证范围内。
- XiaoNexus 服务及门铃三端并发推送属于后续业务验收，不等同于本教程试装通过。

历史原脚本在 `tools/lx04-trial/historical` 保留，其中固定路径为历史维护路径。
