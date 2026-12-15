//! Where the PSN tokens rest between runs: a file beside the pairing keys
//! (`<config>/rp/psn-sign-in.json`, as the Mac and iPad apps keep it), or a store the app
//! supplies (Android's keystore) through [`Account::with_store`].
//!
//! [`Account::with_store`]: crate::psn::Account::with_store

use crate::psn::Error;
use std::path::PathBuf;

/// Holds one opaque blob (the serialized tokens). Implementations must keep it readable by
/// this user only and must not log it. Errors are words for a person: no blob, no paths.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, Error>;
    fn save(&self, blob: &[u8]) -> Result<(), Error>;
    fn clear(&self) -> Result<(), Error>;
}

/// The sign-in file in this user's `rp` folder (0600, its folder 0700): one file `rp`, the Mac
/// app and the iPad app all read, and no Keychain asking when a rebuilt binary reads it.
pub(crate) struct SignInFile {
    path: PathBuf,
}

impl SignInFile {
    /// `$XDG_CONFIG_HOME/rp`, else `$HOME/.config/rp`: where `rp` and the apps keep the pairings.
    pub(crate) fn new() -> SignInFile {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
        SignInFile { path: base.join("rp/psn-sign-in.json") }
    }
}

impl TokenStore for SignInFile {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        match std::fs::read(&self.path) {
            Ok(blob) => Ok(Some(blob)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Error::Store("the sign-in could not be read".into())),
        }
    }

    fn save(&self, blob: &[u8]) -> Result<(), Error> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let failed = |_| Error::Store("the sign-in could not be saved".into());
        if let Some(dir) = self.path.parent() {
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            b.mode(0o700);
            b.recursive(true).create(dir).map_err(failed)?;
        }
        // Written whole beside it, then put in its place: never half a sign-in.
        let temporary = self.path.with_extension("json.new");
        let mut o = std::fs::OpenOptions::new();
        #[cfg(unix)]
        o.mode(0o600);
        let mut file = o.write(true).create(true).truncate(true).open(&temporary).map_err(failed)?;
        file.write_all(blob).map_err(failed)?;
        std::fs::rename(&temporary, &self.path).map_err(failed)
    }

    fn clear(&self) -> Result<(), Error> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::Store("the sign-in could not be removed".into())),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_file_keeps_one_blob_for_this_user_only() {
        let dir = std::env::temp_dir().join(format!("psn-store-{}", std::process::id()));
        let store = SignInFile { path: dir.join("rp/psn-sign-in.json") };
        assert_eq!(store.load().unwrap(), None);
        store.save(b"first").unwrap();
        store.save(b"second").unwrap();
        assert_eq!(store.load().unwrap().as_deref(), Some(&b"second"[..]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&store.path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        store.clear().unwrap();
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
pub(crate) mod memory {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// In-memory store for tests; clones share the blob so a test can inspect it.
    #[derive(Clone, Default)]
    pub(crate) struct MemoryStore(pub Arc<Mutex<Option<Vec<u8>>>>);

    impl TokenStore for MemoryStore {
        fn load(&self) -> Result<Option<Vec<u8>>, Error> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn save(&self, blob: &[u8]) -> Result<(), Error> {
            *self.0.lock().unwrap() = Some(blob.to_vec());
            Ok(())
        }

        fn clear(&self) -> Result<(), Error> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }
}
