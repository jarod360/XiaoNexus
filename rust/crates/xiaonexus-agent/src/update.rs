//! Signed release verification and bounded extraction. Private state is never archived.
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};
pub const MAX_ARCHIVE: u64 = 48 << 20;
pub const MAX_UNPACKED: u64 = 96 << 20;
pub const RELEASE_KEY: &str = "6cab32a653717b8888a7389e85e83a71c164a3e8fe4206ddc57467e1d904d08c";
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Manifest {
    pub version: String,
    pub hardware: String,
    pub arch: String,
    pub flavor: String,
    pub size: u64,
    pub sha256: String,
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(text: &str) -> Result<Vec<u8>, String> {
    if text.len() % 2 != 0 || !text.is_ascii() {
        return Err("invalid hex".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex".into()))
        .collect()
}
pub fn version(value: &str) -> Result<[u32; 3], String> {
    let parts: Vec<_> = value
        .strip_prefix('V')
        .ok_or("invalid version")?
        .split('.')
        .collect();
    if parts.len() != 3 {
        return Err("invalid version".into());
    }
    let mut result = [0; 3];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty()
            || p.len() > 6
            || !p.bytes().all(|b| b.is_ascii_digit())
            || (p.len() > 1 && p.starts_with('0'))
        {
            return Err("invalid version".into());
        }
        result[i] = p.parse().map_err(|_| "invalid version")?;
    }
    Ok(result)
}
pub fn verify_manifest(
    raw: &[u8],
    sig: &[u8],
    key: &[u8],
    current: &str,
    flavor: &str,
) -> Result<Manifest, String> {
    if raw.len() > 4096 {
        return Err("invalid update signature".into());
    }
    let key = VerifyingKey::from_bytes(key.try_into().map_err(|_| "invalid release key")?)
        .map_err(|_| "invalid release key")?;
    let sig = Signature::from_slice(sig).map_err(|_| "invalid update signature")?;
    key.verify_strict(raw, &sig)
        .map_err(|_| "invalid update signature")?;
    let m: Manifest = serde_json::from_slice(raw).map_err(|_| "invalid update manifest")?;
    if m.hardware != "LX04"
        || m.arch != "armv7"
        || !matches!(flavor, "standard" | "doorbell")
        || m.flavor != flavor
        || !(1..=MAX_ARCHIVE).contains(&m.size)
        || unhex(&m.sha256)?.len() != 32
    {
        return Err("incompatible update".into());
    }
    if version(&m.version)? <= version(current)? {
        return Err("update must be newer than installed version".into());
    }
    Ok(m)
}
pub fn save_verified_archive(
    mut src: impl Read,
    mut dst: impl Write,
    m: &Manifest,
) -> Result<(), String> {
    let mut source = (&mut src).take(m.size + 1);
    let mut digest = Sha256::new();
    let mut size = 0u64;
    let mut b = [0; 16384];
    loop {
        let n = source.read(&mut b).map_err(|_| "update download failed")?;
        if n == 0 {
            break;
        }
        size += n as u64;
        digest.update(&b[..n]);
        dst.write_all(&b[..n]).map_err(|_| "update write failed")?;
    }
    if size != m.size || hex(&digest.finalize()) != m.sha256 {
        return Err("update size or digest mismatch".into());
    }
    Ok(())
}
pub fn extract_update(dst: &Path, src: impl Read) -> Result<(), String> {
    let gzip = flate2::read::GzDecoder::new(src);
    let mut bounded = gzip.take(MAX_UNPACKED + 1);
    let mut seen = std::collections::HashSet::new();
    {
        let mut archive = tar::Archive::new(&mut bounded);
        for entry in archive.entries().map_err(|_| "invalid update archive")? {
            let mut entry = entry.map_err(|_| "invalid update entry")?;
            let path = entry.path().map_err(|_| "invalid archive path")?;
            let path = path
                .to_str()
                .ok_or("invalid archive path")?
                .strip_prefix("./")
                .unwrap_or(path.to_str().unwrap())
                .to_string();
            let mode = match path.as_str() {
                "bin/xiaonexus-agent" | "bin/xiaonexus-supervisor" | "frida/xiaonexus-frida" => {
                    0o700
                }
                "frida/lx04_nexus_gate.js" => 0o600,
                _ => continue,
            };
            let size = entry.size();
            if !entry.header().entry_type().is_file()
                || size == 0
                || size > MAX_UNPACKED
                || !seen.insert(path.clone())
            {
                return Err("invalid archive entry".into());
            }
            let target = dst.join(&path);
            fs::create_dir_all(target.parent().unwrap()).map_err(|_| "update directory failed")?;
            let mut file = xiaonexus_platform::private_options(mode)
                .open(target)
                .map_err(|_| "update file allocation failed")?;
            io::copy(&mut entry, &mut file).map_err(|_| "update extraction failed")?;
            file.sync_all().map_err(|_| "update sync failed")?;
        }
    }
    io::copy(&mut bounded, &mut io::sink()).map_err(|_| "invalid compressed update")?;
    let required = [
        "bin/xiaonexus-agent",
        "bin/xiaonexus-supervisor",
        "frida/lx04_nexus_gate.js",
    ];
    if bounded.limit() == 0 || required.iter().any(|name| !seen.contains(*name)) {
        return Err("incomplete or oversized runtime archive".into());
    }
    for name in [
        "bin/xiaonexus-agent",
        "bin/xiaonexus-supervisor",
        "frida/xiaonexus-frida",
    ] {
        if name == "frida/xiaonexus-frida" && !seen.contains(name) {
            continue;
        }
        let mut header = [0; 20];
        fs::File::open(dst.join(name))
            .and_then(|mut f| f.read_exact(&mut header))
            .map_err(|_| "invalid update executable")?;
        if &header[..4] != b"\x7fELF"
            || header[4] != 1
            || header[5] != 1
            || u16::from_le_bytes([header[18], header[19]]) != 40
        {
            return Err("update executable is not ARM".into());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn signed_manifest_rejects_tampering_rollback_and_wrong_flavor() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let m = Manifest {
            version: "V52.0.23".into(),
            hardware: "LX04".into(),
            arch: "armv7".into(),
            flavor: "doorbell".into(),
            size: 3,
            sha256: hex(&Sha256::digest(b"abc")),
        };
        let mut raw = serde_json::to_vec(&m).unwrap();
        let sig = key.sign(&raw).to_bytes();
        assert!(verify_manifest(
            &raw,
            &sig,
            key.verifying_key().as_bytes(),
            "V52.0.22",
            "doorbell"
        )
        .is_ok());
        assert!(verify_manifest(
            &raw,
            &sig,
            key.verifying_key().as_bytes(),
            "V52.0.23",
            "doorbell"
        )
        .is_err());
        assert!(verify_manifest(
            &raw,
            &sig,
            key.verifying_key().as_bytes(),
            "V52.0.22",
            "standard"
        )
        .is_err());
        raw[0] ^= 1;
        assert!(verify_manifest(
            &raw,
            &sig,
            key.verifying_key().as_bytes(),
            "V52.0.22",
            "doorbell"
        )
        .is_err());
        let mut output = Vec::new();
        assert!(save_verified_archive(&b"abcX"[..], &mut output, &m).is_err());
    }
    #[test]
    fn extraction_rejects_duplicate_runtime_files() {
        let mut tar = tar::Builder::new(Vec::new());
        for _ in 0..2 {
            let mut h = tar::Header::new_gnu();
            h.set_size(1);
            h.set_mode(0o700);
            h.set_cksum();
            tar.append_data(&mut h, "bin/xiaonexus-agent", &b"x"[..])
                .unwrap();
        }
        let bytes = tar.into_inner().unwrap();
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&bytes).unwrap();
        let zip = zip.finish().unwrap();
        let path = std::env::temp_dir().join(format!("xn-extract-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        assert_eq!(
            extract_update(&path, &zip[..]).unwrap_err(),
            "invalid archive entry"
        );
        let _ = fs::remove_dir_all(path);
    }
    #[test]
    fn extraction_checks_optional_frida_host_architecture() {
        let mut arm = [0u8; 20];
        arm[..6].copy_from_slice(b"\x7fELF\x01\x01");
        arm[18] = 40;
        let path = std::env::temp_dir().join(format!("xn-extract-host-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        for (name, host) in [
            ("legacy", None),
            ("arm", Some(&arm[..])),
            ("invalid", Some(&b"x"[..])),
        ] {
            let dst = path.join(name);
            let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(encoder);
            for (member, content) in [
                ("bin/xiaonexus-agent", Some(&arm[..])),
                ("bin/xiaonexus-supervisor", Some(&arm[..])),
                ("frida/lx04_nexus_gate.js", Some(&b"js"[..])),
                ("frida/xiaonexus-frida", host),
            ] {
                if let Some(content) = content {
                    let mut header = tar::Header::new_gnu();
                    header.set_size(content.len() as u64);
                    header.set_mode(0o700);
                    header.set_cksum();
                    tar.append_data(&mut header, member, content).unwrap();
                }
            }
            let zip = tar.into_inner().unwrap().finish().unwrap();
            let result = extract_update(&dst, &zip[..]);
            assert_eq!(result.is_ok(), name != "invalid");
            if name == "arm" {
                assert_eq!(fs::read(dst.join("frida/xiaonexus-frida")).unwrap(), arm);
            }
        }
        fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn strict_release_versions() {
        for v in ["V1.0.0", "V52.0.22"] {
            assert!(version(v).is_ok());
        }
        for v in ["V01.0.0", "1.2.3", "V1.2.3/..", "V1.2.3.4", "V1000000.0.0"] {
            assert!(version(v).is_err());
        }
    }
}
