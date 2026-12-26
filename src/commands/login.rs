//! `login`, `logout`, `whoami` and `password`.

mod trust;
mod way_back;
mod web;

use clap::Args;

use cokuyo::{Client, Error, ErrorReason, Fingerprint, Login as SdkLogin};

use crate::ask::{self, Passwords};
use crate::commands::roles::{FolderPaths, describe, folder_paths};
use crate::connect::{Who, read_key};
use crate::contexts::{Context, Contexts, Home, Place, normal_address, read_name};
use crate::error::{Failure, Result};
use crate::output::{Output, note, plain, properties};
use crate::sessions::Kept;

use trust::Server;
use web::Answer;

/// Without any option, it opens your browser, where you let this command in.
#[derive(Debug, Args)]
pub(crate) struct Login {
    /// The server, such as https://planta-norte.
    address: String,
    /// Log in here with this email and its password, and not with a browser.
    #[arg(long)]
    email: Option<String>,
    /// The name of the context. It is that of the server if it is not given.
    #[arg(long, value_parser = read_name)]
    name: Option<String>,
    /// Trust the server that has the key with this fingerprint, which
    /// `cokuyo-server init` shows.
    #[arg(long, value_name = "FINGERPRINT", value_parser = read_key)]
    key: Option<Fingerprint>,
    /// Do not open a browser: show the address of the page, to open it on another computer or
    /// phone, and ask for the code that it gives.
    #[arg(long, conflicts_with_all = ["email", "password_stdin", "code"])]
    no_browser: bool,
    /// Read the password from the standard input. A second line is the new
    /// password, for when it must be changed.
    #[arg(long)]
    password_stdin: bool,
    /// The code that your authenticator app shows now, or one of your recovery codes, for
    /// when you log in with a password. It is asked if it is needed and not given.
    #[arg(long)]
    code: Option<String>,
    /// Keep the session in a file that only you can read, and not in the keychain.
    #[arg(long)]
    no_keychain: bool,
}

#[derive(Debug, Args)]
pub(crate) struct Password {
    /// Read the old password and the new one from the standard input, each on a
    /// line.
    #[arg(long)]
    password_stdin: bool,
}

/// Who logs in, and how.
struct Somebody {
    email: String,
    how: SdkLogin,
    /// What they log in with here, when it is not in a browser.
    password: Option<(Passwords, String)>,
}

pub(crate) async fn login(login: Login, context: Option<&str>, output: &Output) -> Result<()> {
    if context.is_some() {
        return Err(Failure::new(
            "--context is of the other commands; here it is --name",
        ));
    }
    let home = Home::find()?;
    let contexts = Contexts::load(&home)?;
    let mut server = Server::new(normal_address(&login.address), login.key, &contexts)?;
    let is_here = login.email.is_some() || login.password_stdin || login.code.is_some();
    let answer = if !is_here && ask::is_somebody_there() {
        web::ask(&mut server, login.no_browser).await?
    } else {
        Answer::Password(login.email.clone())
    };
    let (email, given) = match answer {
        Answer::Allowed(email, how) => (email, Some(how)),
        Answer::Password(Some(email)) => (email, None),
        Answer::Password(None) => (ask::line("Email", "--email")?, None),
    };
    // The server does not tell capital letters apart either.
    let email = email.trim().to_lowercase();
    let name = login.name.clone();
    let name = name.unwrap_or_else(|| contexts.name_for(&server.address, &email));
    if let Some(context) = contexts.contexts.get(&name)
        && (context.address != server.address || context.email != email)
    {
        if let Some(how) = given {
            // Nobody would use the session that it has just been given.
            server.builder().connect(how).await?.log_out().await?;
        }
        return Err(Failure::new(format_args!(
            "the context {name} is of {} at {}; give another --name, or remove it with `cokuyo \
             context remove {name}`",
            context.email, context.address
        )));
    }
    let somebody = match given {
        Some(how) => Somebody {
            email,
            how,
            password: None,
        },
        None => with_password(email, &login)?,
    };

    let place = if login.no_keychain {
        Place::File
    } else {
        Place::Keychain
    };
    let kept = Kept::of_login(&home, &name, &server.address, place);
    let how = somebody.how.keep_in(kept.clone());
    let connected = server
        .first(async |builder| builder.connect(how.clone()).await)
        .await?;
    let client = match connected {
        Err(Error::Server(error)) if error.reason == Some(ErrorReason::SecondFactorNeeded) => {
            let question = "The code of your authenticator app, or a recovery code";
            let code = ask::line(question, "--code")?;
            server.builder().connect(how.code(code)).await?
        }
        connected => connected?,
    };

    let account = client.account().await?;
    let context = Context {
        address: server.address.clone(),
        email: somebody.email,
        key: server.key.map(|key| key.to_string()),
        session: kept.place(),
    };
    Contexts::change(&home, |contexts| {
        contexts.contexts.insert(name.clone(), context);
        contexts.current = Some(name.clone());
        Ok(())
    })?;
    if kept.place() == Place::File {
        let file = home.path(&kept.file_name());
        note(format_args!(
            "The session is kept in {}, which only you can read.",
            file.display()
        ));
    }
    if account.must_change_password
        && let Some((mut passwords, password)) = somebody.password
    {
        note("An administrator chose your password, so you have to choose another.");
        let new = passwords.new_one("New password")?;
        client.change_password(&password, &new).await?;
    }
    let account = client.account().await?;
    if account.must_add_second_factor {
        note(format_args!(
            "This server asks everybody for a second factor. Add yours in {}, and then you can \
             go on here.",
            server.address
        ));
    }
    output.show(&account, || {
        let (who, tenant) = (plain(&account.name), plain(&account.tenant_name));
        format!("Logged in to {tenant} as {who}. The context in use is {name}.")
    })
}

fn with_password(email: String, login: &Login) -> Result<Somebody> {
    let mut passwords = Passwords::new(login.password_stdin)?;
    let password = passwords.current("Password")?;
    let mut how = SdkLogin::password(&email, &password);
    if let Some(code) = &login.code {
        how = how.code(code);
    }
    Ok(Somebody {
        email,
        how,
        password: Some((passwords, password)),
    })
}

pub(crate) async fn logout(client: &Client) -> Result<()> {
    client.log_out().await?;
    note("Logged out.");
    Ok(())
}

pub(crate) async fn password(client: &Client, password: Password) -> Result<()> {
    let mut passwords = Passwords::new(password.password_stdin)?;
    let old = passwords.current("Old password")?;
    let new = passwords.new_one("New password")?;
    client.change_password(&old, &new).await?;
    note("The password is changed. Your other sessions ended.");
    Ok(())
}

pub(crate) async fn whoami(who: &Who, client: &Client, output: &Output) -> Result<()> {
    let account = client.account().await?;
    let permissions = account.permissions.clone().unwrap_or_default();
    let paths = if output.is_json() {
        FolderPaths::new()
    } else {
        folder_paths(client, [&permissions]).await?
    };
    output.show(&account, || {
        let (context, email) = match who {
            Who::Person { name, context } => (name.clone(), context.email.clone()),
            Who::Program { .. } => Default::default(),
        };
        properties([
            ("Name", account.name.clone()),
            ("Email", email),
            ("Tenant", account.tenant_name.clone()),
            ("Server", who.address().to_owned()),
            ("Context", context),
            ("May", describe(&permissions, &paths)),
        ])
    })
}
