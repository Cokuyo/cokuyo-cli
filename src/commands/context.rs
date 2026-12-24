//! `context`: the servers where the person logged in.

use clap::Subcommand;
use cokuyo::{Client, Error, Login, SessionStore};
use serde_json::json;

use crate::connect;
use crate::contexts::{Contexts, Home};
use crate::error::{Failure, Result};
use crate::output::{Output, note, table};
use crate::sessions::Kept;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show them all. The one in use has a `*`.
    List,
    /// Use another from now on.
    Use {
        /// The name of the context.
        name: String,
    },
    /// Log out of one and forget it, with the key that was trusted.
    Remove {
        /// The name of the context.
        name: String,
    },
}

pub(crate) async fn run(command: Option<Command>, output: &Output) -> Result<()> {
    let home = Home::find()?;
    match command.unwrap_or(Command::List) {
        Command::List => list(&Contexts::load(&home)?, output),
        Command::Use { name } => {
            let address = Contexts::change(&home, |contexts| {
                let (_, context) = contexts.choose(Some(&name))?;
                let address = context.address.clone();
                contexts.current = Some(name.clone());
                Ok(address)
            })?;
            note(format_args!("Using {name}, at {address}."));
            Ok(())
        }
        Command::Remove { name } => remove(&home, &name).await,
    }
}

fn list(contexts: &Contexts, output: &Output) -> Result<()> {
    let is_current = |name: &str| contexts.current.as_deref() == Some(name);
    let all = &contexts.contexts;
    let json: Vec<_> = all
        .iter()
        .map(|(name, context)| {
            json!({
                "name": name,
                "address": context.address,
                "email": context.email,
                "key": context.key,
                "current": is_current(name),
            })
        })
        .collect();
    output.show(&json!({ "contexts": json }), || {
        let rows = all.iter().map(|(name, context)| {
            let mark = if is_current(name) { "*" } else { "" };
            [mark, name, &context.address, &context.email].map(str::to_owned)
        });
        let nothing = "There are no contexts. Create one with `cokuyo login <address>`.";
        table(["", "NAME", "ADDRESS", "EMAIL"], rows, nothing)
    })
}

async fn remove(home: &Home, name: &str) -> Result<()> {
    let contexts = Contexts::load(home)?;
    let (_, context) = contexts.choose(Some(name))?;
    let kept = Kept::new(home, name, &context.address, context.session);
    let login = Login::kept_in(kept.clone());
    let ended = match connect::builder(context)?.connect(login).await {
        Ok(client) => Client::log_out(&client).await,
        Err(error) => Err(error),
    };
    match ended {
        Ok(()) | Err(Error::SessionEnded(_)) => {}
        Err(error) => note(format_args!(
            "The server could not be told, so the session there goes on until it expires: {error}"
        )),
    }
    let forgotten = kept.lock().and_then(|_lock| kept.save(None));
    forgotten.map_err(|error| Failure::new(format_args!("the session is still kept: {error}")))?;
    Contexts::change(home, |contexts| {
        contexts.contexts.remove(name);
        if contexts.current.as_deref() == Some(name) {
            contexts.current = None;
        }
        Ok(())
    })?;
    note(format_args!("The context {name} is removed."));
    Ok(())
}
