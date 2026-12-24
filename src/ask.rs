//! What is asked to the person at the terminal.

use std::io::{self, IsTerminal, Read, Write};

use crate::error::{Failure, Result};
use crate::output::note;

/// Whether there is somebody to ask.
pub(crate) fn is_somebody_there() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// Asks for a line. `option` is what gives it when nobody is there.
pub(crate) fn line(question: &str, option: &str) -> Result<String> {
    if !is_somebody_there() {
        return Err(Failure::new(format_args!("{option} is missing")));
    }
    let mut error = io::stderr();
    write!(error, "{question}: ")?;
    error.flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    match answer.trim() {
        "" => Err(Failure::new("there was no answer")),
        answer => Ok(answer.to_owned()),
    }
}

/// Asks whether to go on. Only a clear yes is one.
pub(crate) fn is_sure(question: &str) -> Result<bool> {
    let answer = line(&format!("{question} [y/N]"), "the answer");
    let is_yes = |answer: String| ["y", "yes"].contains(&answer.to_lowercase().as_str());
    Ok(answer.is_ok_and(is_yes))
}

/// Before removing something. A script says that it is sure with `--yes`.
pub(crate) fn before_removing(question: &str, is_yes_given: bool) -> Result<()> {
    if is_yes_given {
        return Ok(());
    }
    if !is_somebody_there() {
        return Err(Failure::new("nobody is here to confirm it; add --yes"));
    }
    if is_sure(question)? {
        return Ok(());
    }
    Err(Failure::new("nothing was removed"))
}

/// The passwords that a command needs, from the terminal or from the standard
/// input. They are never an option, which the other users of the machine would
/// see.
pub(crate) struct Passwords {
    /// Those of the standard input, one on each line, when they come from there.
    given: Option<std::vec::IntoIter<String>>,
}

impl Passwords {
    pub(crate) fn new(is_stdin: bool) -> Result<Self> {
        let given = if is_stdin {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            let lines: Vec<String> = text.lines().map(str::to_owned).collect();
            Some(lines.into_iter())
        } else {
            None
        };
        Ok(Self { given })
    }

    /// One that already exists.
    pub(crate) fn current(&mut self, question: &str) -> Result<String> {
        let password = match &mut self.given {
            Some(lines) => lines.next().unwrap_or_default(),
            None => prompt(question)?,
        };
        if password.is_empty() {
            return Err(Failure::new("there is no password"));
        }
        Ok(password)
    }

    /// A new one, which is asked twice.
    pub(crate) fn new_one(&mut self, question: &str) -> Result<String> {
        if self.given.is_some() {
            return self.current(question);
        }
        loop {
            let password = self.current(question)?;
            if prompt("The same again")? == password {
                return Ok(password);
            }
            note("They are not the same.");
        }
    }
}

fn prompt(question: &str) -> Result<String> {
    if !is_somebody_there() {
        let why = "nobody is here to type the password; give it with --password-stdin";
        return Err(Failure::new(why));
    }
    Ok(rpassword::prompt_password(format!("{question}: "))?)
}
