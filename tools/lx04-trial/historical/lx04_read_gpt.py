"""Read the partition table using the installed Windows UsbDk backend."""
import runpy
import sys
from pathlib import Path
from mtkclient.Library.Connection.usblib import UsbClass

original_init = UsbClass.__init__

def init_with_usbdk(self, *args, **kwargs):
    original_init(self, *args, **kwargs)
    if self.backend is None:
        raise RuntimeError("USB backend unavailable")
    result = self.backend.lib.libusb_set_option(self.backend.ctx, 1)
    if result != 0:
        raise RuntimeError(f"UsbDk backend initialization failed: {result}")

UsbClass.__init__ = init_with_usbdk
arguments = sys.argv[1:] or ["printgpt"]
if arguments == ["--backup"]:
    destination = Path("../lx04-backup-20261027")
    destination.mkdir(exist_ok=True)
    commands = [f"gpt {destination}"]
    for part in ("boot1", "boot2", "user"):
        output = destination / f"emmc-{part}.bin"
        if output.exists():
            raise SystemExit(f"Refusing to overwrite existing backup: {output}")
        commands.append(f"rf {output} --parttype {part}")
    arguments = ["multi", ";".join(commands)]
elif arguments[0] not in {"printgpt", "gpt", "r", "rf"}:
    raise SystemExit("Only partition-table and backup reads are allowed")
sys.argv = ["mtk.py", *arguments, "--noreconnect"]
runpy.run_path("mtk.py", run_name="__main__")
