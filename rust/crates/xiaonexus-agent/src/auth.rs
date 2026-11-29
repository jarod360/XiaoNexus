use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::{io, path::Path};
use subtle::ConstantTimeEq;
#[derive(Clone, Deserialize, Serialize)]
pub struct Credential {
    #[serde(rename = "Salt", with = "b64")]
    pub salt: Vec<u8>,
    #[serde(rename = "Hash", with = "b64")]
    pub hash: Vec<u8>,
    #[serde(rename = "Initial")]
    pub initial: bool,
}
mod b64 {
    use super::*;
    pub fn serialize<S: serde::Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&B64.encode(v))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        B64.decode(String::deserialize(d)?)
            .map_err(serde::de::Error::custom)
    }
}
pub fn random_hex() -> io::Result<String> {
    let mut bytes = [0; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(io::Error::other)?;
    Ok(crate::update::hex(&bytes))
}
pub fn password_hash(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, 600000, &mut out);
    out
}
impl Credential {
    pub fn create(password: &str, initial: bool) -> io::Result<Self> {
        let mut salt = vec![0; 16];
        rand::rngs::OsRng
            .try_fill_bytes(&mut salt)
            .map_err(io::Error::other)?;
        Ok(Self {
            hash: password_hash(password, &salt).to_vec(),
            salt,
            initial,
        })
    }
    pub fn verify(&self, password: &str) -> bool {
        self.hash.len() == 32
            && self.salt.len() == 16
            && bool::from(
                self.hash
                    .as_slice()
                    .ct_eq(password_hash(password, &self.salt).as_slice()),
            )
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let value: Self = serde_json::from_slice(&std::fs::read(path)?)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid admin credential"))?;
        if value.hash.len() != 32 || value.salt.len() != 16 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid admin credential",
            ));
        }
        Ok(value)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        xiaonexus_platform::atomic_write(path, &serde_json::to_vec(self)?, 0o600)
    }
}
pub fn control_token(path: &Path) -> io::Result<String> {
    if !path.exists() {
        let key = random_hex()?;
        match xiaonexus_platform::private_options(0o600).open(path) {
            Ok(mut f) => {
                use std::io::Write;
                writeln!(f, "{key}")?;
                f.sync_all()?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let key = std::fs::read_to_string(path)?.trim().to_string();
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid receiver token",
        ));
    }
    Ok(key)
}
pub fn constant_equal(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_json_is_compatible_with_go_byte_slices() {
        let c = Credential {
            salt: vec![1; 16],
            hash: vec![2; 32],
            initial: false,
        };
        let value = serde_json::to_value(&c).unwrap();
        assert!(value["Salt"].is_string());
        let loaded: Credential = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.salt, c.salt);
        assert_eq!(loaded.hash, c.hash);
    }
    #[test]
    fn unequal_length_secrets_are_rejected() {
        assert!(!constant_equal("abc", "abcd"));
        assert!(constant_equal("abc", "abc"));
    }
}
