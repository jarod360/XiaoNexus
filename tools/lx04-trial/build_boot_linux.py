"""Offline boot-image build. Runs official static magiskboot on a Linux host."""
import hashlib,json,os,struct,subprocess,zipfile,sys
from pathlib import Path

root=Path(sys.argv[1]).resolve()
root.mkdir(exist_ok=True)
work=root/'build-b'
work.mkdir(exist_ok=False)
with zipfile.ZipFile(str(root/"lx04-build-input.zip")) as z:
    z.extractall(work)
os.chmod(work/'magiskboot',0o755)
log=(work/'build.log').open('wb')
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
assert hashlib.sha256(stock.read_bytes()).hexdigest()=='abf6d12481188b4ae08b1ed2573c2f12f9efe7b9b3d6fc651d686be9cc65ddd4'
mb('unpack',str(stock))
kernel=(work/'kernel').read_bytes();original=entries(work/'ramdisk.cpio')
assert kernel.count(b'skip_initramfs\0')==1
assert b'ro.adb.secure=1\n' in original['prop.default']
env=dict(os.environ,SOURCEDMODE='true',BOOTMODE='false',KEEPVERITY='true',KEEPFORCEENCRYPT='true',PATCHVBMETAFLAG='false',RECOVERYMODE='false',LEGACYSAR='true')
run('/bin/sh','-c','ui_print() { printf "%s\\n" "$*"; }; abort() { printf "%s\\n" "$*" >&2; exit 1; }; . ./boot_patch.sh "$1"','patch',str(stock),env=env)
rc=b'''on post-fs-data
    start lx04-adb-authorize
    restorecon /adb_keys
    setprop service.adb.tcp.port -1
    setprop persist.sys.usb.config accessory,adb

on property:sys.boot_completed=1
    exec_background u:r:magisk:s0 root root -- /system/bin/settings put global adb_enabled 1

service lx04-adb-authorize /system/bin/sh ${MAGISKTMP}/lx04-adb-auth.sh ${MAGISKTMP}/lx04-adb-keys
    user root
    group root shell
    seclabel u:r:magisk:s0
    disabled
    oneshot
'''
auth=b'''#!/system/bin/sh
set -eu
src=$1
[ -r "$src" ]
/system/bin/mount -o bind "$src" /adb_keys
/system/bin/restorecon /adb_keys
'''
(work/'lx04-adb.rc').write_bytes(rc);(work/'lx04-adb-auth.sh').write_bytes(auth)
mb('cpio','ramdisk.cpio','add 0644 overlay.d/lx04-adb.rc lx04-adb.rc','add 0750 overlay.d/sbin/lx04-adb-auth.sh lx04-adb-auth.sh','add 0644 overlay.d/sbin/lx04-adb-keys adb_keys')
candidate=work/'boot_b-adb.img'
mb('repack',str(stock),str(candidate))
verify=work/'verify';verify.mkdir();mb('unpack',str(candidate),cwd=verify)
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
