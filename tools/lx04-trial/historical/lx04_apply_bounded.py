"""Apply locally verified LX04 candidates. Only boot_b and seccfg first sector."""
import hashlib,json,struct,sys
from datetime import datetime
from pathlib import Path
from mtkclient.Library.Connection.usblib import UsbClass
from mtkclient.config.mtk_config import MtkConfig
from mtkclient.Library.mtk_class import Mtk

def require(value,message):
    if not value:raise RuntimeError(message)
def digest(data):return hashlib.sha256(data).hexdigest()
root=Path('lx04-backup-20261027')
manifest=json.loads((root/'critical/manifest.json').read_text())
boot_meta=json.loads((root/'candidates/manifest.json').read_text())
sec_meta=json.loads((root/'candidates/seccfg-validation.json').read_text())
original={name:(root/'critical'/f'{name}.bin').read_bytes() for name in ('boot_a','boot_b','seccfg','para')}
for name,data in original.items():require(digest(data)==manifest[name]['sha256'],'Original hash mismatch: '+name)
boot=(root/'candidates/boot_b-adb.img').read_bytes()
sec=(root/'candidates/seccfg-unlocked.bin').read_bytes()
require(digest(boot)==boot_meta['candidate_sha256'],'Boot candidate hash mismatch')
require(boot_meta['stock_sha256']==digest(original['boot_b']),'Wrong boot source')
require(len(boot)==len(original['boot_b'])==0x1000000,'Wrong boot size')
require(digest(sec)==sec_meta['candidate_sha256'] and sec_meta['round_trip_matches'],'Lock candidate validation missing')
require(sec_meta['original_sha256']==digest(original['seccfg']),'Wrong lock source')
require(len(sec)==len(original['seccfg'])==0x40000,'Wrong lock size')
require(sec[:12]==original['seccfg'][:12] and sec[16:28]==original['seccfg'][16:28] and sec[60:]==original['seccfg'][60:],'Unexpected lock changes')
require(struct.unpack_from('<I',sec,12)[0]==3,'Wrong candidate lock state')
require(manifest['boot_b']['offset']==0x5dc0000 and manifest['seccfg']['offset']==0x4c80000,'Unexpected partition offsets')
print('Local candidate checks passed',flush=True)
if sys.argv[1:]!=['--apply']:
    print('Check-only; no device communication');raise SystemExit(0)
old_init=UsbClass.__init__
def usb_init(self,*args,**kwargs):
    old_init(self,*args,**kwargs)
    require(self.backend is not None,'No USB backend')
    require(self.backend.lib.libusb_set_option(self.backend.ctx,1)==0,'UsbDk initialization failed')
UsbClass.__init__=usb_init
config=MtkConfig();config.reconnect=False
mtk=Mtk(config=config);mtk.port.cdc.portconfig={0x0e8d:{0x2001:-1}}
require(mtk.port.wait_for_device(max_attempts=1,wait=False),'No live DA session')
mtk.daloader.reinit();require(mtk.config.hwcode==0x8167,'Wrong chip')
def read(offset,size):
    data=mtk.daloader.readflash(offset,size,'','user',display=False)
    require(isinstance(data,(bytes,bytearray)) and len(data)==size,'Incomplete device read')
    return bytes(data)
def write(offset,data):
    require((offset==0x5dc0000 and len(data)==0x1000000) or (offset==0x4c80000 and len(data)==512),'Write outside allowed regions')
    require(mtk.daloader.writeflash(offset,len(data),'',parttype='user',wdata=data,display=False),'Flash write failed')
    require(read(offset,len(data))==data,'Flash readback mismatch')
report={'started':datetime.now().isoformat(),'boot_sha256':digest(boot),'lock_sha256':digest(sec),'written':False}
try:
    gpt=(root/'gpt.bin').read_bytes();require(read(0,len(gpt))==gpt,'Wrong device GPT')
    for name in original:
        require(read(manifest[name]['offset'],manifest[name]['length'])==original[name],'Device differs from backup: '+name)
        print('Device matches backup: '+name,flush=True)
    para=original['para'];require(not para[:32].strip(b'\0'),'Pending boot command')
    require(struct.unpack_from('<I',para,0x800)[0]==0x19191100 and (para[0x806]&7)>(para[0x805]&7),'B slot not preferred')
    print('All prewrite checks passed; writing only boot_b and lock first sector',flush=True)
    try:
        write(0x5dc0000,boot)
        print('boot_b written and readback verified',flush=True)
        write(0x4c80000,sec[:512])
        require(read(0x4c80000,len(sec))==sec,'Lock tail mismatch')
        print('Lock sector written and full lock partition verified',flush=True)
    except Exception:
        print('Write failed; attempting original boot_b and lock restoration',flush=True)
        write(0x5dc0000,original['boot_b'])
        write(0x4c80000,original['seccfg'][:512])
        report['restored_after_error']=True
        raise
    report['written']=True
    (root/'candidates/flash-result.json').write_text(json.dumps(report,indent=2))
    report['normal_boot_requested']=bool(mtk.daloader.shutdown(bootmode=1))
    (root/'candidates/flash-result.json').write_text(json.dumps(report,indent=2))
    print(json.dumps(report),flush=True)
finally:
    mtk.port.close(reset=False)
