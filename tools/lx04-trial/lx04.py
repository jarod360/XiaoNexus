"""LX04 backup, candidate preparation, bounded trial and recovery."""
import argparse
import hashlib
import json
import os
import runpy
import struct
import sys
from pathlib import Path

def require(value, message):
    if not value:
        raise RuntimeError(message)

def digest(data):
    return hashlib.sha256(data).hexdigest()

parser = argparse.ArgumentParser()
parser.add_argument('action', choices=['backup', 'prepare', 'apply', 'restore'])
parser.add_argument('--root', type=Path, default=Path(r'D:\LX04'))
parser.add_argument('--backup', type=Path, required=True)
options = parser.parse_args()
root = options.root.resolve()
backup = options.backup.resolve()
package = Path(__file__).resolve().parent
if options.action == 'backup':
    require(not backup.exists(), 'Choose a NEW backup directory')
    backup.mkdir(parents=True)
else:
    require((backup / 'complete.json').is_file(), 'Complete backup is required')
os.chdir(root / 'mtkclient')
sys.path.insert(0, str(root / 'mtkclient'))
from mtkclient.Library.DA.mtk_da_handler import DaHandler
from mtkclient.Library.Connection.usblib import UsbClass

original_init = UsbClass.__init__
def usbdk_init(self, *args, **kwargs):
    original_init(self, *args, **kwargs)
    require(self.backend is not None, 'USB backend unavailable')
    require(self.backend.lib.libusb_set_option(self.backend.ctx, 1) == 0, 'UsbDk initialization failed')
UsbClass.__init__ = usbdk_init

def handle(self, mtk, cmd, args):
    require(mtk.config.hwcode == 0x8167, 'Unsupported chip')
    def read(offset, length):
        data = mtk.daloader.readflash(offset, length, '', 'user', display=False)
        require(isinstance(data, (bytes, bytearray)) and len(data) == length, 'Incomplete read')
        return bytes(data)
    if options.action == 'backup':
        raw_gpt, gpt = mtk.daloader.get_gpt()
        require(raw_gpt and gpt is not None, 'GPT read failed')
        (backup / 'gpt.bin').write_bytes(raw_gpt)
        critical = backup / 'critical'
        critical.mkdir()
        manifest = {}
        for name in ['boot_a', 'boot_b', 'seccfg', 'para', 'proinfo', 'nvram', 'protect1', 'protect2', 'persist', 'lk_a', 'lk_b']:
            entry = next((p for p in gpt.partentries if p.name == name), None)
            require(entry is not None, 'Missing partition ' + name)
            offset = entry.sector * mtk.config.pagesize
            length = entry.sectors * mtk.config.pagesize
            print('Reading ' + name, flush=True)
            data = read(offset, length)
            (critical / (name + '.bin')).write_bytes(data)
            require(read(offset, length) == data, 'Independent read mismatch ' + name)
            manifest[name] = dict(offset=offset, length=length, sha256=digest(data))
        (critical / 'manifest.json').write_text(json.dumps(manifest, indent=2))
        (backup / 'complete.json').write_text(json.dumps({'critical_backup_complete': True, 'full_emmc_backup': False}))
        print('BACKUP_COMPLETE. Keep this directory private.', flush=True)
        return
    if options.action == 'prepare':
        manifest = json.loads((backup / 'critical/manifest.json').read_text())
        for name in ['boot_a', 'boot_b', 'seccfg', 'para']:
            part = manifest[name]
            require(digest(read(part['offset'], part['length'])) == part['sha256'], 'Device mismatch ' + name)
        from mtkclient.Library.Hardware.seccfg import SecCfgV4
        raw = (backup / 'critical/seccfg.bin').read_bytes()
        extension = mtk.daloader.xft or mtk.daloader.lft
        require(extension is not None, 'Missing DA extension')
        crypto = extension.cryptosetup()
        original = SecCfgV4(crypto, mtk)
        require(original.parse(raw) and original.lock_state == 1 and original.seccfg_size == 60, 'Unexpected lock format')
        ok, block = original.create(lockflag='unlock', critical=False)
        require(ok and len(block) == 512, 'Unlock candidate creation failed')
        candidate = bytes(block[:60]) + raw[60:]
        check = SecCfgV4(crypto, mtk)
        require(check.parse(candidate) and check.lock_state == 3, 'Candidate check failed')
        ok, restored = check.create(lockflag='lock', critical=False)
        require(ok and bytes(restored[:60]) == raw[:60], 'Round-trip failed')
        out = backup / 'candidates'
        out.mkdir(exist_ok=True)
        (out / 'seccfg-unlocked.bin').write_bytes(candidate)
        (out / 'seccfg-validation.json').write_text(json.dumps(dict(original_sha256=digest(raw), candidate_sha256=digest(candidate), round_trip_matches=True), indent=2))
        print('PREPARE_COMPLETE. Candidate saved locally.', flush=True)
        return
    source = (package / 'historical/lx04_apply_bounded.py').read_text()
    source = source.replace("root=Path('lx04-backup-20261027')", 'root=backup_path')
    start = source.index('config=MtkConfig();config.reconnect=False')
    marker = "mtk.daloader.reinit();require(mtk.config.hwcode==0x8167,'Wrong chip')"
    end = source.index(marker, start) + len(marker)
    source = source[:start] + "mtk=active_mtk\nrequire(mtk.config.hwcode==0x8167,'Wrong chip')" + source[end:]
    if options.action == 'restore':
        manifest = json.loads((backup / 'critical/manifest.json').read_text())
        require(read(0, len((backup / 'gpt.bin').read_bytes())) == (backup / 'gpt.bin').read_bytes(), 'GPT mismatch')
        saved = {}
        for name in ['boot_b', 'seccfg']:
            part = manifest[name]
            data = (backup / 'critical' / (name + '.bin')).read_bytes()
            require(digest(data) == part['sha256'], 'Corrupt backup ' + name)
            require(part['offset'] == {'boot_b': 0x5dc0000, 'seccfg': 0x4c80000}[name], 'Unexpected offset')
            require(len(data) == {'boot_b': 0x1000000, 'seccfg': 0x40000}[name], 'Unexpected size')
            saved[name] = data
        recovery = backup / 'before-restore'
        recovery.mkdir(exist_ok=False)
        for name, data in saved.items():
            part = manifest[name]
            current = read(part['offset'], len(data))
            (recovery / (name + '.bin')).write_bytes(current)
        for name, data in saved.items():
            part = manifest[name]
            payload = data if name == 'boot_b' else data[:512]
            require(mtk.daloader.writeflash(part['offset'], len(payload), '', parttype='user', wdata=payload, display=False), 'Restore write failed')
            require(read(part['offset'], len(data)) == data, 'Restore readback failed')
        print('RESTORE_VERIFIED', flush=True)
        mtk.daloader.shutdown(bootmode=1)
        return
    sys.argv = ['lx04_apply_bounded.py', '--apply']
    exec(compile(source, 'bounded-trial-connected', 'exec'), {'active_mtk': mtk, 'backup_path': backup})

DaHandler.handle_da_cmds = handle
sys.argv = ['mtk.py', 'printgpt', '--noreconnect']
runpy.run_path('mtk.py', run_name='__main__')
