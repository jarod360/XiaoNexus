//! Host build, signing and ADB installation tools. No Go/Python runtime dependency.
use ed25519_dalek::{pkcs8::DecodePrivateKey, Signer, SigningKey};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const KEY: &str = "6cab32a653717b8888a7389e85e83a71c164a3e8fe4206ddc57467e1d904d08c";
const FRIDA_SHA: &str = "7a2d047f3c6453c5e5cd66468418f7fd0317634692d6b87b57231cb0f912531c";
const RUST_FRIDA: &str = "frida/xiaonexus-frida";
fn executable(name: &str) -> bool {
    name.starts_with("bin/") || matches!(name, "frida/frida-inject" | RUST_FRIDA)
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}
fn valid_version(s: &str) -> bool {
    s.strip_prefix('V').is_some_and(|s| {
        let p: Vec<_> = s.split('.').collect();
        p.len() == 3
            && p.iter().all(|p| {
                !p.is_empty()
                    && p.len() <= 6
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && (p.len() == 1 || !p.starts_with('0'))
            })
    })
}
fn member(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        && Path::new(s)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && s.split('/').all(|p| !matches!(p, "." | ".." | ""))
}
fn checked(command: &mut Command, seconds: u64) -> Result<Vec<u8>, String> {
    xiaonexus_platform::bounded_command(command, Duration::from_secs(seconds), 4 << 20)
        .map_err(|e| format!("command failed: {e}"))
}
fn package(
    root: &Path,
    bins: &Path,
    out: &Path,
    version: &str,
    flavor: &str,
    injector: &Path,
    installer: &Path,
) -> Result<PathBuf, String> {
    if !valid_version(version) || !matches!(flavor, "standard" | "doorbell") {
        return Err("invalid package version or flavor".into());
    }
    let frida = fs::read(injector).map_err(|_| "official frida-inject unavailable")?;
    if hex(&Sha256::digest(&frida)) != FRIDA_SHA {
        return Err("official Frida digest mismatch".into());
    }
    let mut files = BTreeMap::new();
    for (name, path) in [
        ("bin/xiaonexus-agent", bins.join("xiaonexus-agent")),
        (
            "bin/xiaonexus-supervisor",
            bins.join("xiaonexus-supervisor"),
        ),
        (
            "frida/lx04_nexus_gate.js",
            root.join("runtime/frida/lx04_nexus_gate.js"),
        ),
        (
            "resident/efs_recover.js",
            root.join("runtime/device-resident/efs_recover.js"),
        ),
        ("XiaoNexus-Install.exe", installer.to_path_buf()),
        ("LICENSE", root.join("LICENSE")),
        ("NOTICE", root.join("NOTICE")),
        ("THIRD_PARTY.md", root.join("THIRD_PARTY.md")),
    ] {
        files.insert(
            name.to_string(),
            fs::read(path).map_err(|_| format!("package file missing: {name}"))?,
        );
    }
    files.insert("frida/frida-inject".into(), frida);
    if let Some(path) = std::env::var_os("XIAONEXUS_RUST_FRIDA") {
        let binary = fs::read(path).map_err(|_| "Rust Frida host unavailable")?;
        if !binary.starts_with(b"\x7fELF\x01\x01") || binary.get(18..20) != Some(&[40, 0]) {
            return Err("Rust Frida host is not Android ARM".into());
        }
        files.insert(RUST_FRIDA.into(), binary);
    }
    files.insert("VERSION".into(), format!("{version}\n").into_bytes());
    let frida_host = if files.contains_key(RUST_FRIDA) {
        "This version uses the Rust Frida 16.6.6 host. Older slots use frida-inject."
    } else {
        "This version uses frida-inject 16.6.6."
    };
    files.insert("README_TEST.txt".into(),format!("XiaoNexus {version} Rust {flavor} candidate\nRoot/ADB is required. Unpack the entire archive.\nWindows: XiaoNexus-Install.exe install --adb D:\\LX04\\platform-tools\\adb.exe --device <IP>:5555\nThis installs the Rust Agent, Supervisor and resident, preserving private configuration and a device-side backup.\nUse the local setup URL printed by the installer; change the initial password before entering account/model credentials.\n{frida_host}\n").into_bytes());
    let sums = files
        .iter()
        .map(|(name, data)| format!("{}  {name}\n", hex(&Sha256::digest(data))))
        .collect::<String>();
    files.insert("SHA256SUMS".into(), sums.into_bytes());
    fs::create_dir_all(out).map_err(|_| "output directory unavailable")?;
    let archive = out.join(format!("XiaoNexus-{version}-LX04-{flavor}-armv7.tar.gz"));
    let zip = flate2::write::GzEncoder::new(
        fs::File::create(&archive).map_err(|_| "archive output unavailable")?,
        flate2::Compression::best(),
    );
    let mut tar = tar::Builder::new(zip);
    for (name, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_mode(if executable(&name) || name.ends_with(".exe") {
            0o700
        } else {
            0o600
        });
        header.set_cksum();
        tar.append_data(&mut header, name, &data[..])
            .map_err(|_| "archive write failed")?;
    }
    tar.into_inner()
        .map_err(|_| "archive completion failed")?
        .finish()
        .map_err(|_| "archive compression failed")?;
    Ok(archive)
}
fn build(root: &Path, out: &Path, injector: &Path, installer: &Path) -> Result<(), String> {
    let version = fs::read_to_string(root.join("rust/VERSION"))
        .map_err(|_| "VERSION unavailable")?
        .trim()
        .to_string();
    if !valid_version(&version) {
        return Err("invalid VERSION".into());
    }
    let ndk = std::env::var_os("ANDROID_NDK_HOME").ok_or("ANDROID_NDK_HOME is required")?;
    let host = if cfg!(windows) {
        "windows-x86_64"
    } else if cfg!(target_os = "macos") {
        "darwin-x86_64"
    } else {
        "linux-x86_64"
    };
    let compiler = PathBuf::from(ndk)
        .join("toolchains/llvm/prebuilt")
        .join(host)
        .join("bin");
    let clang = compiler.join(if cfg!(windows) {
        "armv7a-linux-androideabi27-clang.cmd"
    } else {
        "armv7a-linux-androideabi27-clang"
    });
    let ar = compiler.join(if cfg!(windows) {
        "llvm-ar.exe"
    } else {
        "llvm-ar"
    });
    let mut checksums = String::new();
    for flavor in ["standard", "doorbell"] {
        let mut command = Command::new("cargo");
        command
            .current_dir(root.join("rust"))
            .args([
                "build",
                "--locked",
                "--release",
                "--target",
                "armv7-linux-androideabi",
                "-p",
                "xiaonexus-agent",
                "-p",
                "xiaonexus-supervisor",
            ])
            .env("XIAONEXUS_VERSION", &version)
            .env("XIAONEXUS_FLAVOR", flavor)
            .env("CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER", &clang)
            .env("CC_armv7_linux_androideabi", &clang)
            .env("AR_armv7_linux_androideabi", &ar)
            .env_remove("RUSTFLAGS");
        let status = command.status().map_err(|_| "Cargo unavailable")?;
        if !status.success() {
            return Err(format!("Rust ARMv7 {flavor} build failed"));
        }
        let path = package(
            root,
            &root.join("rust/target/armv7-linux-androideabi/release"),
            out,
            &version,
            flavor,
            injector,
            installer,
        )?;
        checksums.push_str(&format!(
            "{}  {}\n",
            hex(&Sha256::digest(
                fs::read(&path).map_err(|_| "archive unavailable")?
            )),
            path.file_name().unwrap().to_string_lossy()
        ));
        println!("BUILD_OK {version} {flavor}");
    }
    fs::write(out.join("SHA256SUMS"), checksums).map_err(|_| "checksums output failed")?;
    Ok(())
}
fn sign(archive: &Path, key_path: &Path) -> Result<(), String> {
    let name = archive
        .file_name()
        .and_then(|p| p.to_str())
        .ok_or("invalid archive path")?;
    let body = name
        .strip_prefix("XiaoNexus-")
        .and_then(|n| n.strip_suffix("-armv7.tar.gz"))
        .ok_or("invalid release archive")?;
    let (version, flavor) = body.split_once("-LX04-").ok_or("invalid release archive")?;
    if !valid_version(version) || !matches!(flavor, "standard" | "doorbell") {
        return Err("invalid release archive".into());
    }
    let key = SigningKey::from_pkcs8_pem(
        &fs::read_to_string(key_path).map_err(|_| "signing key unavailable")?,
    )
    .map_err(|_| "invalid signing key")?;
    if hex(key.verifying_key().as_bytes()) != KEY {
        return Err("signing key does not match LX04 trust anchor".into());
    }
    let bytes = fs::read(archive).map_err(|_| "archive unavailable")?;
    if bytes.is_empty() || bytes.len() > 48 << 20 {
        return Err("archive size is outside the LX04 update limit".into());
    }
    let value = serde_json::json!({"version":version,"hardware":"LX04","arch":"armv7","flavor":flavor,"size":bytes.len(),"sha256":hex(&Sha256::digest(&bytes))});
    let raw = serde_json::to_vec_pretty(&value).map_err(|_| "manifest encoding failed")?;
    let output = archive
        .parent()
        .unwrap()
        .join(format!("lx04-{flavor}.json"));
    fs::write(&output, &raw).map_err(|_| "manifest write failed")?;
    fs::write(output.with_extension("json.sig"), key.sign(&raw).to_bytes())
        .map_err(|_| "signature write failed")?;
    println!("SIGNED {version} {flavor}");
    Ok(())
}
struct Adb {
    path: PathBuf,
    device: String,
}
impl Adb {
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let timeout = if args.first() == Some(&"push") {
            600
        } else {
            120
        };
        let bytes = checked(
            Command::new(&self.path)
                .args(["-s", &self.device])
                .args(args),
            timeout,
        )?;
        String::from_utf8(bytes).map_err(|_| "ADB returned invalid output".into())
    }
    fn shell(&self, command: &str) -> Result<String, String> {
        if command.contains('\'') {
            return Err("invalid installation command".into());
        }
        self.run(&["shell", "su", "-c", &format!("'{command}'")])
    }
}
fn install(options: &BTreeMap<String, String>) -> Result<(), String> {
    let device = options
        .get("device")
        .ok_or("supply --device <IP>:5555 or USB serial")?;
    if device.is_empty()
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./:-".contains(&b))
    {
        return Err("invalid ADB device".into());
    }
    let adb = Adb {
        path: options
            .get("adb")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("adb")),
        device: device.clone(),
    };
    let root = options.get("package").map(PathBuf::from).unwrap_or(
        std::env::current_exe()
            .map_err(|_| "installer path unavailable")?
            .parent()
            .ok_or("installer directory unavailable")?
            .to_path_buf(),
    );
    let manifest = fs::read_to_string(root.join("SHA256SUMS"))
        .map_err(|_| "unpack the entire package before installing")?;
    let mut files = Vec::new();
    for line in manifest.lines() {
        let (digest, name) = line.split_once("  ").ok_or("invalid package checksums")?;
        if digest.len() != 64 || !member(name) {
            return Err("invalid package checksums".into());
        }
        let bytes =
            fs::read(root.join(name)).map_err(|_| format!("package file missing: {name}"))?;
        if hex(&Sha256::digest(&bytes)) != digest {
            return Err(format!("package digest mismatch: {name}"));
        }
        files.push(name.to_string());
    }
    for required in [
        "bin/xiaonexus-agent",
        "bin/xiaonexus-supervisor",
        "frida/frida-inject",
        "frida/lx04_nexus_gate.js",
        "resident/efs_recover.js",
        "VERSION",
    ] {
        if !files.iter().any(|p| p == required) {
            return Err("runtime package is incomplete".into());
        }
    }
    let version = fs::read_to_string(root.join("VERSION"))
        .map_err(|_| "package VERSION unavailable")?
        .trim()
        .to_string();
    if !valid_version(&version) {
        return Err("invalid package VERSION".into());
    }
    if adb.shell("id -u")?.trim() != "0"
        || adb.shell("getprop ro.product.model")?.trim() != "LX04"
        || adb.shell("getprop ro.build.version.sdk")?.trim() != "27"
    {
        return Err("expected a rooted LX04 Android 8.1 device".into());
    }
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "system clock unavailable")?
        .as_nanos()
        .to_string();
    let stage = format!("/data/local/tmp/xn-rust-{id}");
    adb.shell(&format!(
        "mkdir -p {stage}/bin {stage}/frida {stage}/resident && chown -R 2000:2000 {stage}"
    ))?;
    for name in &files {
        let target = format!("{stage}/{name}");
        if let Some(parent) = Path::new(name)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            adb.shell(&format!(
                "mkdir -p {stage}/{} && chown 2000:2000 {stage}/{}",
                parent.to_string_lossy(),
                parent.to_string_lossy()
            ))?;
        }
        adb.run(&[
            "push",
            root.join(name).to_str().ok_or("invalid package path")?,
            &target,
        ])?;
    }
    adb.run(&[
        "push",
        root.join("SHA256SUMS")
            .to_str()
            .ok_or("invalid package path")?,
        &format!("{stage}/SHA256SUMS"),
    ])?;
    let protected_stage = format!("/data/adb/.xn-install-{id}");
    adb.shell(&format!("umask 077; mkdir {protected_stage} && cp -R {stage}/. {protected_stage} && cd {protected_stage} && sha256sum -c SHA256SUMS && chmod 700 bin/* frida/frida-inject"))?;
    let backup = format!("/data/adb/xiaonexus-before-rust-{id}.tar.gz");
    adb.shell(&format!("umask 077; if [ -d /data/adb/xiaonexus ]; then tar -czf {backup} -C /data/adb xiaonexus service.d; else tar -czf {backup} -C /data/adb service.d; fi"))?;
    let old = adb
        .shell("cat /data/adb/xiaonexus/updates/active 2>/dev/null || true")?
        .trim()
        .to_string();
    adb.shell(&format!(
        "{protected_stage}/bin/xiaonexus-agent --stop-runtime"
    ))?;
    let fresh=adb.shell("if [ -f /data/adb/xiaonexus/admin-password.json ]; then echo existing; else echo fresh; fi")?.trim()=="fresh";
    if fresh {
        use rand::RngCore;
        let mut random = [0; 32];
        rand::rngs::OsRng
            .try_fill_bytes(&mut random)
            .map_err(|_| "initial password generation failed")?;
        let password = hex(&random);
        let file = std::env::temp_dir().join(format!("xn-initial-password-{id}"));
        xiaonexus_platform::atomic_write(&file, password.as_bytes(), 0o600)
            .map_err(|_| "initial password file failed")?;
        let pushed = adb.run(&[
            "push",
            file.to_str().ok_or("invalid password path")?,
            &format!("{stage}/initial-password"),
        ]);
        let _ = fs::remove_file(file);
        pushed?;
        adb.shell(&format!("chmod 600 {stage}/initial-password && cat {stage}/initial-password > /data/adb/xiaonexus/initial-password && chmod 600 /data/adb/xiaonexus/initial-password && rm {stage}/initial-password"))?;
        println!("INITIAL_PASSWORD={password}");
    }
    let slot = format!("/data/adb/xiaonexus/updates/{version}");
    adb.shell(&format!("mkdir -p /data/adb/xiaonexus/bin /data/adb/xiaonexus/frida /data/adb/xiaonexus/resident /data/adb/xiaonexus/updates; if [ -d {slot} ]; then mv {slot} /data/adb/xiaonexus/updates/.before-install-{id}; fi; mkdir -p {slot}/bin {slot}/frida"))?;
    for name in files.iter().filter(|n| {
        n.starts_with("bin/")
            || n.starts_with("frida/")
            || n.starts_with("resident/")
            || n.as_str() == "VERSION"
    }) {
        let mode = if executable(name) { "700" } else { "600" };
        if name == RUST_FRIDA {
            adb.shell(&format!(
                "cp {protected_stage}/{name} {slot}/{name} && chmod {mode} {slot}/{name}"
            ))?;
            continue;
        }
        adb.shell(&format!("cp {protected_stage}/{name} /data/adb/xiaonexus/{name}.new && chmod {mode} /data/adb/xiaonexus/{name}.new && mv /data/adb/xiaonexus/{name}.new /data/adb/xiaonexus/{name}"))?;
        if name.starts_with("bin/") || name == "frida/lx04_nexus_gate.js" {
            adb.shell(&format!(
                "cp /data/adb/xiaonexus/{name} {slot}/{name} && chmod {mode} {slot}/{name}"
            ))?;
        }
    }
    if valid_version(&old) && old != version {
        adb.shell(&format!("echo {old} > /data/adb/xiaonexus/updates/manual-previous; echo {version} > /data/adb/xiaonexus/updates/pending"))?;
    } else {
        adb.shell(&format!(
            "echo {version} > /data/adb/xiaonexus/updates/active"
        ))?;
    }
    adb.shell("/data/adb/xiaonexus/bin/xiaonexus-agent --install-resident")?;
    adb.shell("rm -f /data/adb/xiaonexus/disabled; /data/adb/xiaonexus/bin/xiaonexus-resident --start-resident")?;
    adb.shell(&format!("rm -rf {stage} {protected_stage}"))?;
    adb.run(&["forward", "tcp:28865", "tcp:18765"])?;
    println!("INSTALLED {version}; local setup: http://127.0.0.1:28865/; backup: {backup}");
    Ok(())
}
fn entry() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str){
    Some("package") if args.len()==8=>{
        let path=package(Path::new(&args[1]),Path::new(&args[2]),Path::new(&args[3]),&args[4],&args[5],Path::new(&args[6]),Path::new(&args[7]))?;
        println!("{}",path.display());
        Ok(())
    },
    Some("build")if args.len()==5=>build(Path::new(&args[1]),Path::new(&args[2]),Path::new(&args[3]),Path::new(&args[4])),
    Some("sign")if args.len()==3=>sign(Path::new(&args[1]),Path::new(&args[2])),
    Some("install")=>{let mut options=BTreeMap::new();let mut pairs=args[1..].chunks_exact(2);for pair in &mut pairs{let key=pair[0].strip_prefix("--").ok_or("invalid installer option")?;if !matches!(key,"device"|"adb"|"package")||options.insert(key.into(),pair[1].clone()).is_some(){return Err("invalid installer option".into());}}if !pairs.remainder().is_empty(){return Err("missing installer option value".into());}install(&options)},
    _=>Err("usage: install --adb <adb.exe> --device <IP>:5555 [--package <directory>] | build <repository> <output> <official-frida> <Windows-installer.exe> | sign <archive> <private-key.pem>".into())}
}
fn main() {
    if let Err(error) = entry() {
        eprintln!("XiaoNexus tool: {error}");
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_members_and_versions_cannot_escape_root() {
        for p in ["bin/xiaonexus-agent", "frida/lx04_nexus_gate.js"] {
            assert!(member(p));
        }
        for p in [
            "../key.pem",
            "/etc/passwd",
            "C:/secret",
            "bin/../key",
            "bin\\file",
            "bin//file",
        ] {
            assert!(!member(p));
        }
        assert!(valid_version("V53.0.0"));
        assert!(!valid_version("V053.0.0"));
    }
}
