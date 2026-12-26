//! `login`, `logout`, `whoami` and `password`.

use clap::Args;

use cokuyo::{Client, Error, ErrorReason, Fingerprint, Login as SdkLogin};

use crate::ask::{self, Passwords};
use crate::commands::roles::{FolderPaths, describe, folder_paths};
use crate::connect::{Who, key_changed, read_key};
use crate::contexts::{Context, Contexts, Home, Place, normal_address, read_name};
use crate::error::{Failure, Result};
use crate::output::{Output, note, plain, properties};
use crate::sessions::Kept;

#[derive(Debug, Args)]
pub(crate) struct Login {
    /// The server, such as https://planta-norte.
    address: String,
    /// Your email. It is asked if it is not given.
    #[arg(long)]
    email: Option<String>,
    /// The name of the context. It is that of the server if it is not given.
    #[arg(long, value_parser = read_name)]
    name: Option<String>,
    /// Trust the server that has the key with this fingerprint, which
    /// `cokuyo-server init` shows.
    #[arg(long, value_name = "FINGERPRINT", value_parser = read_key)]
    key: Option<Fingerprint>,
    /// Read the password from the standard input. A second line is the new
    /// password, for when it must be changed.
    #[arg(long)]
    password_stdin: bool,
    /// The code that your authenticator app shows now, or one of your recovery codes. It is
    /// asked if it is needed and not given.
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

pub(crate) async fn login(login: Login, context: Option<&str>, output: &Output) -> Result<()> {
    if context.is_some() {
        return Err(Failure::new(
            "--context is of the other commands; here it is --name",
        ));
    }
    let address = normal_address(&login.address);
    let home = Home::find()?;
    let contexts = Contexts::load(&home)?;
    let email = match login.email {
        Some(email) => email,
        None => ask::line("Email", "--email")?,
    };
    // The server does not tell capital letters apart either.
    let email = email.trim().to_lowercase();
    let name = login.name;
    let name = name.unwrap_or_else(|| contexts.name_for(&address, &email));
    if let Some(context) = contexts.contexts.get(&name)
        && (context.address != address || context.email != email)
    {
        return Err(Failure::new(format_args!(
            "the context {name} is of {} at {}; give another --name, or remove it with `cokuyo \
             context remove {name}`",
            context.email, context.address
        )));
    }

    let place = if login.no_keychain {
        Place::File
    } else {
        Place::Keychain
    };
    let kept = Kept::of_login(&home, &name, &address, place);
    let mut passwords = Passwords::new(login.password_stdin)?;
    let password = passwords.current("Password")?;
    let mut how = SdkLogin::password(&email, &password).keep_in(kept.clone());
    if let Some(code) = &login.code {
        how = how.code(code);
    }
    // Another user of the same server has already trusted its key.
    let known = contexts.contexts.iter().find_map(|(name, context)| {
        let key = context.key.as_deref();
        key.filter(|_| context.address == address)
            .map(|key| (name, key))
    });
    let mut key = login.key;
    if key.is_none()
        && let Some((_, known)) = known
    {
        key = Some(read_key(known)?);
    }
    let client = match connect(&address, key, how.clone()).await {
        Err(Error::Untrusted(now)) => {
            if let Some((name, before)) = known
                && login.key.is_none()
            {
                return Err(key_changed(&address, name, before, now));
            }
            trust(&address, login.key, now)?;
            key = Some(now);
            connect(&address, key, how.clone()).await
        }
        connected => connected,
    };
    let client = match client {
        Err(Error::Server(error)) if error.reason == Some(ErrorReason::SecondFactorNeeded) => {
            let question = "The code of your authenticator app, or a recovery code";
            let code = ask::line(question, "--code")?;
            connect(&address, key, how.code(code)).await?
        }
        connected => connected?,
    };

    let account = client.account().await?;
    let context = Context {
        address: address.clone(),
        email,
        key: key.map(|key| key.to_string()),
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
    if account.must_change_password {
        note("An administrator chose your password, so you have to choose another.");
        let new = passwords.new_one("New password")?;
        client.change_password(&password, &new).await?;
    }
    let account = client.account().await?;
    if account.must_add_second_factor {
        note(format_args!(
            "This server asks everybody for a second factor. Add yours in {address}, and then \
             you can go on here."
        ));
    }
    output.show(&account, || {
        let (who, tenant) = (plain(&account.name), plain(&account.tenant_name));
        format!("Logged in to {tenant} as {who}. The context in use is {name}.")
    })
}

async fn connect(
    address: &str,
    key: Option<Fingerprint>,
    how: SdkLogin,
) -> std::result::Result<Client, Error> {
    let mut builder = Client::builder(address).is_cli();
    if let Some(key) = key {
        builder = builder.trust_key(key);
    }
    builder.connect(how).await
}

/// Asks whether to trust a server that is seen for the first time.
fn trust(address: &str, given: Option<Fingerprint>, now: Fingerprint) -> Result<()> {
    if let Some(given) = given {
        return Err(Failure::new(format_args!(
            "{address} has another key\n  given: {given}\n  now:   {now}"
        )));
    }
    let what = format!(
        "This computer does not trust the certificate of {address}. The fingerprint of its key \
         is\n  {now}"
    );
    if !ask::is_somebody_there() {
        return Err(Failure::new(format_args!(
            "{what}\nIf it is the one that `cokuyo-server init` showed, give it with --key"
        )));
    }
    note(what);
    note(
        "It should be the one that `cokuyo-server init` showed, and the process log of the server.",
    );
    if ask::is_sure("Do you trust it?")? {
        return Ok(());
    }
    Err(Failure::new(
        "the server is not trusted, and your password was not sent",
    ))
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
