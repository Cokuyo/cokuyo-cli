//! Where the session of each context is kept: in the keychain of the operating
//! system, or in a file that only the user can read.

use std::any::Any;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use cokuyo::{Session, SessionStore};
use keyring::Entry;

use crate::contexts::{Home, Place};
use crate::output::note;

/// The name of the command in the keychain.
const SERVICE: &str = "cokuyo";

/// The lock of the session in use, for [`wait_until_kept`].
static IN_USE: OnceLock<PathBuf> = OnceLock::new();

/// The session of one context. Its clones are the same.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    home: Home,
    /// The name of the context.
    name: String,
    /// What the keychain knows it by.
    account: String,
    is_in_keychain: Arc<AtomicBool>,
    /// Whether it may go to a file if the keychain does not take it, which is
    /// only when logging in.
    may_change: bool,
}

impl Kept {
    /// The session of a context that exists.
    pub(crate) fn new(home: &Home, name: &str, address: &str, place: Place) -> Self {
        let kept = Self {
            home: home.clone(),
            name: name.to_owned(),
            account: format!("{name} ({address})"),
            is_in_keychain: Arc::new((place == Place::Keychain).into()),
            may_change: false,
        };
        let _ = IN_USE.set(home.path(&kept.lock_name()));
        kept
    }

    /// The session of a context that is being created. It goes to a file when
    /// there is no keychain that takes it.
    pub(crate) fn of_login(home: &Home, name: &str, address: &str, place: Place) -> Self {
        Self {
            may_change: true,
            ..Self::new(home, name, address, place)
        }
    }

    pub(crate) fn place(&self) -> Place {
        if self.is_in_keychain.load(Ordering::Relaxed) {
            Place::Keychain
        } else {
            Place::File
        }
    }

    pub(crate) fn file_name(&self) -> String {
        format!("{}.session", self.name)
    }

    fn lock_name(&self) -> String {
        format!("{}.lock", self.name)
    }

    fn entry(&self) -> io::Result<Entry> {
        Entry::new(SERVICE, &self.account).map_err(of_keychain)
    }

    fn save_in_keychain(&self, session: Option<&Session>) -> io::Result<()> {
        let entry = self.entry()?;
        let saved = match session {
            Some(session) => entry.set_secret(&session.to_bytes()),
            None => entry.delete_credential(),
        };
        match saved {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(of_keychain(error)),
        }
    }

    fn save_in_file(&self, session: Option<&Session>) -> io::Result<()> {
        match session {
            Some(session) => self.home.write(&self.file_name(), &session.to_bytes()),
            None => self.home.remove(&self.file_name()),
        }
    }
}

impl SessionStore for Kept {
    fn lock(&self) -> io::Result<Box<dyn Any + Send>> {
        let file = self.home.lock_file(&self.lock_name())?;
        file.lock()?;
        Ok(Box::new(file))
    }

    fn load(&self) -> io::Result<Option<Session>> {
        let bytes = match self.place() {
            Place::Keychain => match self.entry()?.get_secret() {
                Ok(bytes) => Some(bytes),
                Err(keyring::Error::NoEntry) => None,
                Err(error) => return Err(of_keychain(error)),
            },
            Place::File => self.home.read(&self.file_name())?,
        };
        let session = bytes.map(|bytes| Session::from_bytes(&bytes));
        session.transpose().map_err(io::Error::other)
    }

    fn save(&self, session: Option<&Session>) -> io::Result<()> {
        if self.place() == Place::File {
            return self.save_in_file(session);
        }
        match self.save_in_keychain(session) {
            Err(error) if self.may_change => {
                note(format_args!("The keychain cannot be used: {error}."));
                self.save_in_file(session)?;
                self.is_in_keychain.store(false, Ordering::Relaxed);
                Ok(())
            }
            saved => saved,
        }
    }
}

fn of_keychain(error: keyring::Error) -> io::Error {
    // The first one hides why there is no keychain.
    if let (keyring::Error::NoDefaultStore, Err(why)) = (&error, Entry::store_status()) {
        return io::Error::other(why.to_string());
    }
    io::Error::other(error.to_string())
}

/// Waits until the session that is being changed, if there is one, is kept.
pub(crate) async fn wait_until_kept() {
    const PATIENCE: Duration = Duration::from_secs(5);
    let Some(path) = IN_USE.get() else {
        return;
    };
    let kept = tokio::task::spawn_blocking(move || {
        // Without a lock file, no session was changed.
        std::fs::File::open(path).and_then(|file| file.lock())
    });
    let _ = tokio::time::timeout(PATIENCE, kept).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session of the protocol, with this refresh token.
    fn session(refresh: &str) -> Session {
        let length = u8::try_from(refresh.len()).expect("short");
        let bytes = [&[0x1a, length], refresh.as_bytes()].concat();
        Session::from_bytes(&bytes).expect("a session")
    }

    #[test]
    fn a_session_is_kept_in_a_file_of_the_user() {
        let folder = std::env::temp_dir().join(format!("cokuyo-cli-{}", std::process::id()));
        let kept = Kept::new(&Home::at(folder.clone()), "a", "https://a", Place::File);
        assert!(kept.load().expect("read").is_none());
        {
            let _lock = kept.lock().expect("locked");
            kept.save(Some(&session("one"))).expect("saved");
            kept.save(Some(&session("two"))).expect("saved");
        }
        let loaded = kept.load().expect("read").expect("there is one");
        assert_eq!(loaded.to_bytes(), session("two").to_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: PathBuf| {
                let metadata = std::fs::metadata(path).expect("there");
                metadata.permissions().mode() & 0o777
            };
            assert_eq!(mode(folder.clone()), 0o700);
            assert_eq!(mode(folder.join("a.session")), 0o600);
        }
        kept.save(None).expect("removed");
        kept.save(None).expect("nothing to remove");
        assert!(kept.load().expect("read").is_none());
        std::fs::remove_dir_all(folder).expect("removed");
    }
}
