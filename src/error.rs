//! What can go wrong, as whoever runs the command reads it.

use std::fmt;
use std::io;
use std::process::ExitCode;

use cokuyo::{Error, ServerError, Target};

pub(crate) type Result<T> = std::result::Result<T, Failure>;

/// Why the command did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Failure {
    #[error("{}", explain(.0))]
    Sdk(#[from] Error),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the JSON cannot be written: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the YAML cannot be written: {0}")]
    Yaml(#[from] serde_saphyr::ser::Error),
    /// Somebody changed a journal of events, or it is damaged.
    #[error("{0}")]
    NotWhole(String),
    /// It is about something that the command itself knows.
    #[error("{0}")]
    Other(String),
}

impl Failure {
    pub(crate) fn new(why: impl fmt::Display) -> Self {
        Self::Other(why.to_string())
    }

    /// Whether nobody reads the output any more.
    pub(crate) fn is_closed_pipe(&self) -> bool {
        match self {
            Self::Io(error) => error.kind() == io::ErrorKind::BrokenPipe,
            Self::Json(error) => error.io_error_kind() == Some(io::ErrorKind::BrokenPipe),
            Self::Sdk(_) | Self::Yaml(_) | Self::NotWhole(_) | Self::Other(_) => false,
        }
    }

    /// 3 for a write, or something done to an alarm, that may be done or not, which a script must not take for
    /// one that failed, and 4 for a journal that is not whole. Clap gives 2 when the
    /// command is not well written.
    pub(crate) fn exit_code(&self) -> ExitCode {
        match self {
            Self::Sdk(Error::WriteUnknown) => ExitCode::from(3),
            Self::NotWhole(_) => ExitCode::from(4),
            _ => ExitCode::FAILURE,
        }
    }
}

fn explain(error: &Error) -> String {
    match error {
        Error::Server(refused) => refusal(refused),
        Error::WriteUnknown => format!("{error}. Look at how it is before doing it again."),
        _ => error.to_string(),
    }
}

/// Why the server refused something. When several items are wrong, each has its
/// line.
fn refusal(error: &ServerError) -> String {
    match error.items.as_slice() {
        [] => about(error),
        [(_, item)] => about(item),
        items => {
            let lines = items.iter().map(|(_, item)| format!("\n  {}", about(item)));
            format!(
                "{} things are wrong{}",
                items.len(),
                lines.collect::<String>()
            )
        }
    }
}

/// The error alone, with what it is about.
fn about(error: &ServerError) -> String {
    let message = &error.message;
    let mut text = match &error.target {
        Some(Target::Variable(id)) => format!("variable {id}: {message}"),
        Some(Target::Path(what) | Target::Field(what)) => format!("{what}: {message}"),
        _ => message.clone(),
    };
    if let Some(wait) = error.retry_after {
        text = format!("{text}; try again in {} s", wait.as_secs_f64().ceil());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_script_must_tell_apart_has_its_own_code() {
        let code = |failure: Failure| format!("{:?}", failure.exit_code());
        let of = |code: u8| format!("{:?}", ExitCode::from(code));
        assert_eq!(code(Error::WriteUnknown.into()), of(3));
        assert_eq!(code(Failure::NotWhole("changed".to_owned())), of(4));
        assert_eq!(code(Error::Timeout.into()), of(1));
        assert_eq!(code(Failure::new("no")), of(1));
    }
}
