//! The saved Notion secret. It lives in the system keychain, or in a file where there is none.
//! Version 1.0.0 wrote both places, so the names here have to stay. Development builds use their own.

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

const SERVICE: &str = if cfg!(debug_assertions) { "mnemo-bridge-dev" } else { "mnemo-bridge" };
const USER: &str = "notion-token";

pub trait Keychain {
    /// `Err` means there is no usable keychain.
    fn get(&self) -> Result<Option<String>, ()>;
    fn set(&self, secret: Option<&str>) -> Result<(), ()>;
}

pub struct SystemKeychain {
    service: String,
}

impl Default for SystemKeychain {
    fn default() -> Self {
        Self { service: SERVICE.to_owned() }
    }
}

impl SystemKeychain {
    fn entry(&self) -> Result<keyring::Entry, ()> {
        // 1.0.0 stored the secret under the service name alone, which isn't this library's default.
        #[cfg(windows)]
        let entry = keyring::Entry::new_with_target(&self.service, &self.service, USER);
        #[cfg(not(windows))]
        let entry = keyring::Entry::new(&self.service, USER);
        entry.map_err(drop)
    }
}

impl Keychain for SystemKeychain {
    fn get(&self) -> Result<Option<String>, ()> {
        match self.entry()?.get_password() {
            Ok(secret) => Ok(Some(secret).filter(|s| !s.is_empty())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn set(&self, secret: Option<&str>) -> Result<(), ()> {
        let entry = self.entry()?;
        let done = match secret {
            Some(secret) => entry.set_password(secret),
            None => entry.delete_credential(),
        };
        match done {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }
}

pub struct TokenStore<K> {
    keychain: K,
    path: PathBuf,
}

impl Default for TokenStore<SystemKeychain> {
    fn default() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self { keychain: SystemKeychain::default(), path: home.join(format!(".{SERVICE}")).join("config.json") }
    }
}

impl<K: Keychain> TokenStore<K> {
    pub fn load(&self) -> String {
        let saved = self.config().get("token").and_then(Value::as_str).unwrap_or_default().to_owned();
        match self.keychain.get() {
            Ok(Some(secret)) => secret,
            Ok(None) if !saved.is_empty() => {
                // Early versions kept the secret in the file. This moves it to the keychain.
                self.store(Some(&saved));
                saved
            }
            _ => saved,
        }
    }

    pub fn store(&self, secret: Option<&str>) {
        let in_keychain = self.keychain.set(secret).is_ok();
        let mut config = self.config();
        let changed = match secret.filter(|_| !in_keychain) {
            Some(secret) => config.insert("token".to_owned(), json!(secret)) != Some(json!(secret)),
            None => config.remove("token").is_some(),
        };
        if changed {
            // Without a place to save it, the secret is asked for again next time.
            let _ = self.write(&Value::Object(config));
        }
    }

    fn config(&self) -> Map<String, Value> {
        let data = fs::read(&self.path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        data.unwrap_or_default()
    }

    fn write(&self, config: &Value) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            // Private before the secret goes in, also when an older file was not.
            let file = fs::OpenOptions::new().create(true).append(true).mode(0o600).open(&self.path)?;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        fs::write(&self.path, format!("{config:#}"))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// `None` stands for a computer without a keychain.
    struct Fake(Option<RefCell<Option<String>>>);

    impl Keychain for Fake {
        fn get(&self) -> Result<Option<String>, ()> {
            self.0.as_ref().map(|cell| cell.borrow().clone()).ok_or(())
        }

        fn set(&self, secret: Option<&str>) -> Result<(), ()> {
            self.0.as_ref().map(|cell| *cell.borrow_mut() = secret.map(str::to_owned)).ok_or(())
        }
    }

    fn store(keychain: Fake) -> (tempfile::TempDir, TokenStore<Fake>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.json");
        (dir, TokenStore { keychain, path })
    }

    #[test]
    fn the_keychain_holds_the_secret_and_the_file_does_not() {
        let (_dir, store) = store(Fake(Some(RefCell::default())));
        store.store(Some("ntn_secret"));
        assert_eq!(store.load(), "ntn_secret");
        assert!(!store.path.exists());
    }

    #[test]
    fn a_secret_from_an_older_version_moves_into_the_keychain() {
        let (_dir, store) = store(Fake(Some(RefCell::default())));
        store.write(&json!({ "token": "ntn_old", "other": 1 })).unwrap();
        assert_eq!(store.load(), "ntn_old");
        assert_eq!(store.keychain.get(), Ok(Some("ntn_old".to_owned())));
        assert_eq!(Value::Object(store.config()), json!({ "other": 1 }));
    }

    #[test]
    fn without_a_keychain_the_file_is_used() {
        let (_dir, store) = store(Fake(None));
        store.store(Some("ntn_file"));
        assert_eq!(store.load(), "ntn_file");
        store.store(None);
        assert_eq!(store.load(), "");
    }

    /// Touches the real keychain under its own name. Run it by hand with `--ignored`.
    #[test]
    #[ignore]
    fn the_system_keychain_round_trips() {
        let keychain = SystemKeychain { service: "mnemo-bridge-test".to_owned() };
        println!("found {:?}", keychain.get());
        keychain.set(Some("from-rust-ø")).unwrap();
        assert_eq!(keychain.get(), Ok(Some("from-rust-ø".to_owned())));
        if std::env::var_os("KEEP").is_none() {
            keychain.set(None).unwrap();
            assert_eq!(keychain.get(), Ok(None));
        }
    }
}
