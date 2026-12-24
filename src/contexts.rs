//! The contexts of a person: the servers where they logged in, and as whom.

use std::collections::BTreeMap;
use std::env::{self, VarError};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Failure, Result};

const FILE: &str = "contexts.json";

/// The folder of the files of the command, which only the user can read.
#[derive(Debug, Clone)]
pub(crate) struct Home(PathBuf);

/// Where the session of a context is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Place {
    Keychain,
    File,
}

/// A server, and the user logged in there. The session is not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Context {
    pub(crate) address: String,
    pub(crate) email: String,
    /// The fingerprint of the key of the server, when the person trusted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
    pub(crate) session: Place,
}

/// All the contexts, and the one in use.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Contexts {
    #[serde(default)]
    pub(crate) current: Option<String>,
    #[serde(default)]
    pub(crate) contexts: BTreeMap<String, Context>,
}

impl Home {
    /// `COKUYO_CONFIG`, or the usual place of the operating system.
    pub(crate) fn find() -> Result<Self> {
        let given = |name| env::var_os(name).filter(|value| !value.is_empty());
        let folder = if let Some(folder) = given("COKUYO_CONFIG") {
            PathBuf::from(folder)
        } else if cfg!(windows) {
            let folder = given("APPDATA").ok_or_else(|| Failure::new("APPDATA is missing"))?;
            Path::new(&folder).join("cokuyo")
        } else if let Some(folder) = given("XDG_CONFIG_HOME") {
            Path::new(&folder).join("cokuyo")
        } else {
            let home = env::home_dir().ok_or_else(|| Failure::new("HOME is missing"))?;
            home.join(".config/cokuyo")
        };
        Ok(Self(folder))
    }

    #[cfg(test)]
    pub(crate) fn at(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Opens a file only to lock it.
    pub(crate) fn lock_file(&self, name: &str) -> std::io::Result<File> {
        self.create()?;
        let mut options = private();
        options.create(true).truncate(false).write(true);
        options.open(self.path(name))
    }

    /// Writes a file whole, or leaves the one there was.
    pub(crate) fn write(&self, name: &str, content: &[u8]) -> std::io::Result<()> {
        self.create()?;
        let new = self.path(&format!("{name}.new"));
        let mut file = private()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&new)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(new, self.path(name))
    }

    /// Reads a file, or nothing when there is none.
    pub(crate) fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        none_if_missing(fs::read(self.path(name)))
    }

    pub(crate) fn remove(&self, name: &str) -> std::io::Result<()> {
        none_if_missing(fs::remove_file(self.path(name))).map(Option::unwrap_or_default)
    }

    fn create(&self) -> std::io::Result<()> {
        let mut folder = fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(&self.0)
    }
}

/// For a file that only the user can read. In Windows, the folder of the user
/// already gives that.
fn private() -> OpenOptions {
    #[cfg_attr(windows, expect(unused_mut, reason = "it has no mode there"))]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

fn none_if_missing<T>(done: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match done {
        Ok(done) => Ok(Some(done)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl Contexts {
    pub(crate) fn load(home: &Home) -> Result<Self> {
        let path = home.path(FILE);
        let wrong = |error: &dyn std::fmt::Display| {
            Failure::new(format_args!("{}: {error}", path.display()))
        };
        match home.read(FILE).map_err(|error| wrong(&error))? {
            Some(text) => serde_json::from_slice(&text).map_err(|error| wrong(&error)),
            None => Ok(Self::default()),
        }
    }

    /// Changes them while no other command does.
    pub(crate) fn change<T>(home: &Home, change: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let lock = home.lock_file("contexts.lock")?;
        lock.lock()?;
        let mut contexts = Self::load(home)?;
        let changed = change(&mut contexts)?;
        home.write(FILE, &serde_json::to_vec_pretty(&contexts)?)?;
        Ok(changed)
    }

    /// The context with this name, or the one in use.
    pub(crate) fn choose(&self, name: Option<&str>) -> Result<(&str, &Context)> {
        let Some(name) = name.or(self.current.as_deref()) else {
            return Err(Failure::new(if self.contexts.is_empty() {
                "nobody is logged in; use `cokuyo login <address>`"
            } else {
                "no context is in use; choose one with `cokuyo context use <name>`"
            }));
        };
        let context = self.contexts.get_key_value(name);
        context
            .map(|(name, context)| (name.as_str(), context))
            .ok_or_else(|| {
                let why = "see `cokuyo context list`";
                Failure::new(format_args!("there is no context {name}; {why}"))
            })
    }

    /// The name for a login: the one that this server and user already have, or
    /// a new one from the address.
    pub(crate) fn name_for(&self, address: &str, email: &str) -> String {
        let is_same = |context: &Context| context.address == address && context.email == email;
        if let Some((name, _)) = self.contexts.iter().find(|(_, context)| is_same(context)) {
            return name.clone();
        }
        let host = address.split_once("://").map_or(address, |(_, host)| host);
        let short = to_name(host);
        if self.contexts.contains_key(&short) {
            return to_name(&format!("{email}-{host}"));
        }
        short
    }
}

/// A name is also that of a file, in every operating system.
fn is_in_name(letter: char) -> bool {
    letter.is_ascii_lowercase() || letter.is_ascii_digit() || "-_.@".contains(letter)
}

fn to_name(text: &str) -> String {
    let text = text.to_lowercase();
    let name = text.replace(|letter| !is_in_name(letter), "-");
    let name = name.trim_matches(['-', '.']);
    if name.is_empty() { "server" } else { name }.to_owned()
}

/// Checks the name that a person gives to a context.
pub(crate) fn read_name(text: &str) -> std::result::Result<String, String> {
    if text.is_empty() || text != to_name(text) {
        let why = "a name has lowercase letters, digits and . _ - @, and begins with one of the \
                   first two";
        return Err(why.to_owned());
    }
    Ok(text.to_owned())
}

/// An address as it is kept, so that the same server is always written the same.
pub(crate) fn normal_address(address: &str) -> String {
    let address = address.trim().trim_end_matches('/').to_lowercase();
    if address.contains("://") {
        address
    } else {
        format!("https://{address}")
    }
}

/// A variable of the environment, or nothing when it is not there or is empty.
pub(crate) fn variable(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value).filter(|value| !value.is_empty())),
        Err(VarError::NotPresent) => Ok(None),
        Err(VarError::NotUnicode(_)) => Err(Failure::new(format_args!("{name} is not text"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(address: &str, email: &str) -> Context {
        Context {
            address: address.to_owned(),
            email: email.to_owned(),
            key: None,
            session: Place::File,
        }
    }

    #[test]
    fn a_context_is_a_server_and_a_user() {
        let mut contexts = Contexts::default();
        let mut add = |address, email| {
            let name = contexts.name_for(address, email);
            let context = context(address, email);
            contexts.contexts.insert(name.clone(), context);
            name
        };
        assert_eq!(add("https://planta-norte", "ana@a.com"), "planta-norte");
        assert_eq!(
            add("https://planta-norte:8443", "ana@a.com"),
            "planta-norte-8443"
        );
        assert_eq!(
            add("https://planta-norte", "luis@a.com"),
            "luis@a.com-planta-norte"
        );
        assert_eq!(add("https://planta-norte", "ana@a.com"), "planta-norte");
        assert_eq!(add("https://[::1]:8443", "ana@a.com"), "1--8443");
    }

    #[test]
    fn a_name_is_good_for_a_file() {
        assert_eq!(read_name("planta-norte").as_deref(), Ok("planta-norte"));
        for name in ["", "Planta", "a/b", "..", "-a", "a b"] {
            assert!(read_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn an_address_is_always_written_the_same() {
        for address in [
            "planta-norte",
            "https://Planta-Norte/",
            " https://planta-norte",
        ] {
            assert_eq!(normal_address(address), "https://planta-norte");
        }
        assert_eq!(normal_address("http://localhost:80"), "http://localhost:80");
    }

    #[test]
    fn without_a_context_it_says_what_to_do() {
        let mut contexts = Contexts::default();
        let why = |contexts: &Contexts, name| match contexts.choose(name) {
            Err(error) => error.to_string(),
            Ok((name, _)) => panic!("it chose {name}"),
        };
        assert!(why(&contexts, None).contains("cokuyo login"));
        let one = context("https://a", "ana@a.com");
        contexts.contexts.insert("a".to_owned(), one);
        assert!(why(&contexts, None).contains("cokuyo context use"));
        assert!(why(&contexts, Some("b")).contains("there is no context b"));
        contexts.current = Some("a".to_owned());
        assert_eq!(contexts.choose(None).map(|(name, _)| name).ok(), Some("a"));
    }
}
