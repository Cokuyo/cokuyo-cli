//! Running the command as a person or a script does.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// A person with files of their own.
pub(crate) struct Person {
    pub(crate) folder: PathBuf,
    /// More variables of the environment.
    pub(crate) variables: Vec<(&'static str, String)>,
}

/// What the command said.
#[derive(Debug)]
pub(crate) struct Said {
    pub(crate) code: Option<i32>,
    /// The result.
    pub(crate) out: String,
    /// What is said apart from it.
    pub(crate) err: String,
}

impl Person {
    pub(crate) fn new(name: &str) -> Self {
        let folder = format!("cokuyo-cli-{}-{name}", std::process::id());
        Self {
            folder: std::env::temp_dir().join(folder),
            variables: Vec::new(),
        }
    }

    pub(crate) fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cokuyo"));
        for name in ["COKUYO_TOKEN", "COKUYO_ADDRESS", "COKUYO_KEY"] {
            command.env_remove(name);
        }
        command
            .args(arguments)
            .env("COKUYO_CONFIG", &self.folder)
            .envs(self.variables.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    pub(crate) fn run(&self, arguments: &[&str]) -> Said {
        self.run_with(arguments, "")
    }

    /// Runs a command with `input` as its standard input.
    pub(crate) fn run_with(&self, arguments: &[&str], input: &str) -> Said {
        let mut child = self.command(arguments).spawn().expect("started");
        let mut stdin = child.stdin.take().expect("piped");
        // One that ends without reading it closes it.
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        child.wait_with_output().expect("ended").into()
    }
}

impl Drop for Person {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl From<Output> for Said {
    fn from(output: Output) -> Self {
        let text = |bytes| String::from_utf8(bytes).expect("text");
        Self {
            code: output.status.code(),
            out: text(output.stdout),
            err: text(output.stderr),
        }
    }
}

impl Said {
    /// It worked, and its result is this.
    #[track_caller]
    pub(crate) fn gives(&self, out: &str) {
        assert_eq!(self.code, Some(0), "{self:?}");
        assert_eq!(self.out.trim_end(), out.trim_end(), "{self:?}");
    }

    /// It worked, and says this somewhere.
    #[track_caller]
    pub(crate) fn says(&self, text: &str) {
        assert_eq!(self.code, Some(0), "{self:?}");
        assert!(
            self.out.contains(text) || self.err.contains(text),
            "{self:?}"
        );
    }

    /// It failed for this reason, and gave no result.
    #[track_caller]
    pub(crate) fn fails(&self, why: &str) {
        assert_eq!(self.code, Some(1), "{self:?}");
        assert!(self.err.contains(why), "{self:?}");
        assert_eq!(self.out, "", "{self:?}");
    }
}
