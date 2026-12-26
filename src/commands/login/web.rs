//! Logging in with the web app, where the person may have a second factor or the account of a
//! provider, and lets this command in.

use std::time::Duration;

use cokuyo::{CommandLogin, Error, ErrorCode, ErrorReason, Login};
use tokio::time::timeout;

use super::trust::Server;
use super::way_back::WayBack;
use crate::ask;
use crate::error::{Failure, Result};
use crate::output::note;

/// How long a request lasts in the server.
const LASTS: Duration = Duration::from_secs(10 * 60);

/// What came of it.
pub(super) enum Answer {
    /// Whoever let the command in, and their session.
    Allowed(String, Login),
    /// They want to log in here, with this email if they gave it.
    Password(Option<String>),
}

/// Asks a person to let this command in with their browser, or with that of another device
/// when there is none here.
pub(super) async fn ask(server: &mut Server, is_browser_refused: bool) -> Result<Answer> {
    if !is_browser_refused && has_browser(|name| std::env::var_os(name).is_some()) {
        let way_back = WayBack::open().await?;
        let Some(login) = start(server, Some(way_back.port())).await? else {
            return Ok(Answer::Password(None));
        };
        note(format_args!("Opening {} in your browser.", login.page()));
        let page = login.page().to_owned();
        let opened = tokio::task::spawn_blocking(move || opener::open_browser(page)).await;
        match opened {
            Ok(Ok(())) => {
                note("Waiting for you to allow it there. Press Ctrl+C to stop.");
                return with_browser(&login, &way_back).await;
            }
            Ok(Err(error)) => note(format_args!("It could not be opened: {error}.")),
            Err(error) => note(format_args!("It could not be opened: {error}.")),
        }
    }
    let Some(login) = start(server, None).await? else {
        return Ok(Answer::Password(None));
    };
    if !is_browser_refused {
        note("There is no browser here.");
    }
    with_code(&login).await
}

/// `None` when the server is older than this way to log in.
async fn start(server: &mut Server, port: Option<u16>) -> Result<Option<CommandLogin>> {
    let started = server
        .first(async |builder| builder.start_command_login(port).await)
        .await?;
    match started {
        Err(error) if error.code() == Some(ErrorCode::NotFound) => Ok(None),
        started => Ok(Some(started?)),
    }
}

/// Whether a browser of this computer can be opened, and not that of the one from which
/// somebody uses this terminal.
fn has_browser(is_set: impl Fn(&str) -> bool) -> bool {
    let is_remote = ["SSH_CONNECTION", "SSH_TTY"].into_iter().any(&is_set);
    let desktops = ["DISPLAY", "WAYLAND_DISPLAY", "WSL_DISTRO_NAME", "BROWSER"];
    !is_remote && (!cfg!(target_os = "linux") || desktops.into_iter().any(is_set))
}

async fn with_browser(login: &CommandLogin, way_back: &WayBack) -> Result<Answer> {
    let answered = async {
        loop {
            let returned = way_back.returned(login.request()).await?;
            let Some(code) = &returned.code else {
                returned.go_to(login.page()).await;
                return Err(Failure::new("it was not allowed in the browser"));
            };
            let finished = login.finish(code).await;
            // The page says how it went.
            returned.go_to(login.page()).await;
            match finished {
                Err(error) if is_wrong_code(&error) => {
                    note("It took too long to come back. Allow it again in the browser.");
                }
                finished => {
                    let (email, login) = finished?;
                    return Ok(Answer::Allowed(email, login));
                }
            }
        }
    };
    let late = || Failure::new("nobody allowed it in 10 minutes; use `cokuyo login` again");
    timeout(LASTS, answered).await.map_err(|_| late())?
}

async fn with_code(login: &CommandLogin) -> Result<Answer> {
    note(format_args!(
        "Open this address on another computer or phone, and write here the code that it gives \
         you:\n\n  {}\n\nOr write your email, to log in here with \
         your password.\n",
        login.page()
    ));
    loop {
        let written = ask::line("Code or email", "--email")?;
        if written.contains('@') {
            return Ok(Answer::Password(Some(written)));
        }
        match login.finish(&written).await {
            Err(error) if is_wrong_code(&error) => {
                note("That is not the code, or it is too old. The page can give you another.");
            }
            finished => {
                let (email, login) = finished?;
                return Ok(Answer::Allowed(email, login));
            }
        }
    }
}

fn is_wrong_code(error: &Error) -> bool {
    let reason = match error {
        Error::Server(error) => error.reason,
        _ => None,
    };
    reason == Some(ErrorReason::WrongCommandCode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_is_only_that_of_this_computer() {
        let with = |set: &'static [&str]| has_browser(|name| set.contains(&name));
        assert!(with(&["DISPLAY"]));
        assert!(with(&["WAYLAND_DISPLAY"]));
        assert!(!with(&["DISPLAY", "SSH_CONNECTION"]));
        assert!(!with(&["BROWSER", "SSH_TTY"]));
        assert_eq!(with(&[]), !cfg!(target_os = "linux"));
    }
}
