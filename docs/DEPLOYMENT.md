# LX04 部署

1. 按 [部署前先获取RootAdb步骤](部署前先获取RootAdb步骤.md) 准备已开启 root ADB 的 LX04。
2. 在 [官方 Releases](https://github.com/jarod520/XiaoNexus/releases) 下载并完整解压 Rust ARMv7 安装包。带门铃联动的设备使用 Doorbell，其他设备使用 Standard。
3. 在解压后的目录启动安装器，填入电脑上的 adb.exe 完整路径和设备序列号。

   ~~~powershell
   .\XiaoNexus-Install.exe install --adb 'D:\LX04\platform-tools\adb.exe' --device '<ADB 序列号>'
   ~~~

4. 打开安装器输出的本机配置页。初次安装时按 [README 的安装流程](../README.md#从安装到第一次使用) 配置管理密码、小米账号和 DeepSeek，再测试播报。
5. 已部署设备可用管理页「检查更新」「下载并校验」「空闲时安装」。设备会在空闲时试运行新版，启动检查失败后回退。

安装器保留现有配置并输出设备备份路径。
