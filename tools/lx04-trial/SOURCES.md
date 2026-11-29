# 工具来源与验证范围

- mtkclient 固定提交 7cb40e727727dfe3faa065eefb29b16ed29bbdf1，GPL-3.0，来源 https://github.com/bkerler/mtkclient 。compat/usblib.py 是本机使用的完整兼容实现，同目录保留许可证。其 Windows 后端选择、接口类型回退和 USB 端点处理沿用既有本地实现。
- UsbDk 1.0.22 x64，来源 https://github.com/daynix/UsbDk/releases/tag/v1.0.22 。准备脚本从原发布地址下载并验证本机已使用安装包的 SHA256。
- Android Platform Tools 37.0.1，来源 https://developer.android.com/tools/releases/platform-tools 。使用时须接受 Google 对应许可。通过官方地址下载。
- Magisk 30.7，来源 https://github.com/topjohnwu/Magisk/releases/tag/v30.7 ，按上游 GPL-3.0 条款获取源码和构建资料。准备脚本校验 APK SHA256。
- Python 3.13，来源 https://www.python.org/downloads/windows/ 。Git 来源 https://git-scm.com/download/win 。Ubuntu WSL 用于运行 Linux magiskboot。
- historical/ 保存本轮读取、核验、受限写入及 Linux 构建原脚本。其旧路径和日期属于实机复现材料，主教程使用外层脚本。
- lx04.py、Prepare-Windows.ps1、Make-BuildInput.ps1 和参数化构建脚本是本次整理的新入口，经过语法和离线检查，尚未在另一台全新 LX04 上走完全部流程。实机已验证的是历史读取/构建/受限写入逻辑，以及同连接衔接后的恢复试装。
- 官方下载文件、Python 依赖和上游源码通过准备脚本取得。设备备份、授权公钥列表和候选镜像在本地生成。仓库提供所有项目脚本及取得外部工具的方法。
