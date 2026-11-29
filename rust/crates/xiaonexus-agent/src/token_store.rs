use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
#[cfg(all(unix, test))]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidToken {
    #[serde(default)]
    pub ssecurity: String,
    #[serde(default)]
    pub service_token: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XiaomiTokens {
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub c_user_id: String,
    #[serde(default)]
    pub pass_token: String,
    #[serde(default)]
    pub sids: std::collections::BTreeMap<String, SidToken>,
}

#[derive(Debug)]
pub struct FileTokenStore {
    path: PathBuf,
}

impl FileTokenStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn load(&self) -> io::Result<Option<XiaomiTokens>> {
        let data = match fs::read(&self.path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        serde_json::from_slice(&data)
            .map(Some)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn save(&self, tokens: Option<&XiaomiTokens>) -> io::Result<()> {
        let Some(tokens) = tokens else {
            return match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            };
        };

        let data = serde_json::to_vec_pretty(tokens)?;
        xiaonexus_platform::atomic_write(&self.path, &data, 0o600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_legacy_token_json_with_omitted_fields() {
        let tokens: XiaomiTokens = serde_json::from_str(r#"{"sids":{"micoapi":{}}}"#).unwrap();
        assert_eq!(tokens.user_name, "");
        assert_eq!(tokens.device_id, "");
        assert_eq!(tokens.user_id, "");
        assert_eq!(tokens.pass_token, "");
        assert_eq!(tokens.sids.len(), 1);
        assert_eq!(tokens.sids["micoapi"], SidToken::default());
    }

    #[test]
    fn saves_to_a_bare_relative_filename() {
        let name = format!(".xiaonexus-token-relative-{}.json", std::process::id());
        let path = PathBuf::from(&name);
        let _ = fs::remove_file(&path);
        let store = FileTokenStore::new(path.clone());
        let tokens = XiaomiTokens {
            user_name: "relative".into(),
            ..Default::default()
        };
        store.save(Some(&tokens)).unwrap();
        assert_eq!(store.load().unwrap(), Some(tokens));
        store.save(None).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn token_store_round_trip_and_remove() {
        let root = std::env::temp_dir().join(format!("xiaonexus-token-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join(".mi.token");
        let store = FileTokenStore::new(&path);
        let tokens = XiaomiTokens {
            user_name: "account".into(),
            device_id: "DEVICE".into(),
            user_id: "123".into(),
            c_user_id: "cuid".into(),
            pass_token: "secret".into(),
            sids: [(
                "micoapi".into(),
                SidToken {
                    ssecurity: "security".into(),
                    service_token: "service".into(),
                },
            )]
            .into_iter()
            .collect(),
        };

        assert_eq!(store.load().unwrap(), None);
        store.save(Some(&tokens)).unwrap();
        assert_eq!(store.load().unwrap(), Some(tokens));
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        store.save(None).unwrap();
        assert_eq!(store.load().unwrap(), None);
        let _ = fs::remove_dir_all(root);
    }
}
