"""Offline boot-image build. Runs official static magiskboot on a Linux host."""
import hashlib,json,os,struct,subprocess,zipfile
from pathlib import Path

root=Path('/config/maintenance/lx04-offline')
root.mkdir(exist_ok=True)
work=root/'build-b'
work.mkdir(exist_ok=True)

os.chmod(work/'magiskboot',0o755)
log=(work/'build.log').open('ab')
def run(*args,cwd=work,env=None):
    subprocess.run(args,cwd=cwd,env=env,stdout=log,stderr=subprocess.STDOUT,check=True,timeout=45)
def mb(*args,cwd=work):run(str(work/'magiskboot'),*args,cwd=cwd)
def entries(path):
    data=path.read_bytes();result={};pos=0
    while pos+110<=len(data):
        h=data[pos:pos+110];assert h[:6] in (b'070701',b'070702')
        fields=[int(h[6+i*8:14+i*8],16) for i in range(13)]
        size,n=fields[6],fields[11];name=data[pos+110:pos+110+n-1].decode()
        start=(pos+110+n+3)&~3;end=start+size;assert end<=len(data)
        if name=='TRAILER!!!':return result
        result[name]=data[start:end];pos=(end+3)&~3
    raise ValueError('CPIO trailer missing')
stock=work/'boot_b.bin'
original_dir=work/'original-verify'
original_dir.mkdir(exist_ok=True)
mb('unpack',str(stock),cwd=original_dir)
kernel=(original_dir/'kernel').read_bytes()
original=entries(original_dir/'ramdisk.cpio')
rc=(work/'lx04-adb.rc').read_bytes()
candidate=work/'boot_b-adb.img'
verify=work/'verify';verify.mkdir(exist_ok=True);mb('unpack',str(candidate),cwd=verify)
assert (verify/'kernel').read_bytes()==kernel.replace(b'skip_initramfs\0',b'want_initramfs\0')
new=entries(verify/'ramdisk.cpio')
for name,data in original.items():
    if name!='init':assert new[name]==data,name
assert new['init']==(work/'magiskinit').read_bytes()
assert new['overlay.d/lx04-adb.rc']==rc
assert new['overlay.d/sbin/lx04-adb-keys']==(work/'adb_keys').read_bytes()
assert b'KEEPFORCEENCRYPT=true\n' in new['.backup/.magisk']
assert b'KEEPVERITY=true\n' in new['.backup/.magisk']
old,updated=stock.read_bytes(),candidate.read_bytes()
assert len(updated)==len(old)==0x1000000
for offset in (12,20,24,28,32,36,40,44):assert old[offset:offset+4]==updated[offset:offset+4]
assert old[48:576]==updated[48:576]
report={'stock_sha256':hashlib.sha256(old).hexdigest(),'candidate_sha256':hashlib.sha256(updated).hexdigest(),'candidate_size':len(updated),'checks':['original_ramdisk_entries_preserved_except_init','adb_auth_preserved','factory_and_host_keys_present','encryption_preserved','verity_preserved','kernel_only_legacy_sar_marker_changed','boot_header_preserved','fits_partition'],'flashed':False}
(work/'manifest.json').write_text(json.dumps(report,indent=2))
log.close()
print(json.dumps(report))
