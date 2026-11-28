"""Verify current DA session against the saved backup. No flash writes."""
import hashlib
import json
import struct
import sys
from pathlib import Path
from mtkclient.Library.Connection.usblib import UsbClass
from mtkclient.config.mtk_config import MtkConfig
from mtkclient.Library.mtk_class import Mtk

old_init = UsbClass.__init__
def usb_init(self, *args, **kwargs):
    old_init(self, *args, **kwargs)
    if self.backend is None:
        raise RuntimeError('No USB backend')
    if self.backend.lib.libusb_set_option(self.backend.ctx, 1) != 0:
        raise RuntimeError('UsbDk initialization failed')
UsbClass.__init__ = usb_init

root = Path('lx04-backup-20261027')
manifest = json.loads((root/'critical/manifest.json').read_text())
config = MtkConfig()
config.reconnect = False
mtk = Mtk(config=config)
mtk.port.cdc.portconfig = {0x0E8D: {0x2001: -1}}
if not mtk.port.wait_for_device(max_attempts=1, wait=False):
    raise SystemExit('No existing DA session; no changes made')
mtk.daloader.reinit()
if mtk.config.hwcode != 0x8167:
    raise SystemExit('Wrong chip')
results = {}
try:
    for name in ('seccfg', 'para', 'boot_b'):
        part = manifest[name]
        data = mtk.daloader.readflash(part['offset'], part['length'], '', 'user', display=False)
        if not isinstance(data, (bytes, bytearray)) or len(data) != part['length']:
            raise RuntimeError('Incomplete read: '+name)
        if hashlib.sha256(data).hexdigest() != part['sha256']:
            raise RuntimeError('Backup mismatch: '+name)
        results[name] = True
        print('Independent read matches: '+name, flush=True)
    (root/'independent-read.json').write_text(json.dumps(results, indent=2))
    if sys.argv[1:] == ['--prepare-unlock']:
        from mtkclient.Library.Hardware.seccfg import SecCfgV4
        raw = (root/'critical/seccfg.bin').read_bytes()
        extension = mtk.daloader.xft or mtk.daloader.lft
        assert extension is not None
        hwc = extension.cryptosetup()
        original = SecCfgV4(hwc, mtk)
        assert original.parse(raw) and original.lock_state == 1 and original.seccfg_size == 60
        ok, block = original.create(lockflag='unlock', critical=False)
        assert ok and len(block) == 512
        candidate = bytes(block[:60])+raw[60:]
        assert struct.unpack_from('<I',candidate,12)[0] == 3
        assert candidate[:12] == raw[:12] and candidate[16:28] == raw[16:28]
        assert candidate[60:] == raw[60:]
        check = SecCfgV4(hwc,mtk)
        assert check.parse(candidate) and check.lock_state == 3
        ok, restored = check.create(lockflag='lock',critical=False)
        assert ok and bytes(restored[:60]) == raw[:60]
        out = root/'candidates';out.mkdir(exist_ok=True)
        (out/'seccfg-unlocked.bin').write_bytes(candidate)
        (out/'seccfg-validation.json').write_text(json.dumps({'original_sha256':hashlib.sha256(raw).hexdigest(),'candidate_sha256':hashlib.sha256(candidate).hexdigest(),'round_trip_matches':True,'tail_preserved':True,'flashed':False},indent=2))
        print('Unlock candidate cryptographic round-trip verified; not flashed',flush=True)
finally:
    mtk.port.close(reset=False)
