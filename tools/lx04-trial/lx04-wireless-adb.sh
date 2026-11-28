#!/system/bin/sh
# Keep authenticated ADB reachable over the trusted LAN after boot.
(
    while [ "$(getprop sys.boot_completed)" != "1" ]; do sleep 2; done
    setprop persist.adb.tcp.port 5555
    setprop service.adb.tcp.port 5555
    stop adbd
    start adbd
) </dev/null >/dev/null 2>&1 &
