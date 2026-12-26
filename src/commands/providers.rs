//! `providers`: those with whose accounts people can log in, such as Google.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    CreateProviderRequest, DeleteProviderRequest, ListProvidersRequest, ListProvidersResponse,
    Provider, UpdateProviderRequest,
};

use crate::ask::{self, Passwords};
use crate::commands::accounts::state;
use crate::error::{Failure, Result};
use crate::output::{Output, plain, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the providers, and the address that each of them needs to send people back to.
    List,
    /// Add a provider. Register this server there first, as a web application, with the
    /// address that `providers list` shows.
    Add {
        /// Its name, which people see on its button, such as Google.
        name: String,
        /// Its address (the issuer of OpenID Connect), such as https://accounts.google.com.
        #[arg(long)]
        issuer: String,
        /// The id that it gave to this server.
        #[arg(long, value_name = "ID")]
        client_id: String,
        /// Read the secret that it gave to this server from the standard input.
        #[arg(long)]
        secret_stdin: bool,
    },
    /// Change a provider. What is not given stays.
    Update {
        /// Its name or its id.
        provider: String,
        /// Its new name.
        #[arg(long)]
        name: Option<String>,
        /// The other id that it gave to this server. The linked accounts stay, but with
        /// Microsoft each person must link theirs again.
        #[arg(long, value_name = "ID")]
        client_id: Option<String>,
        /// Give it another secret, which is asked.
        #[arg(long)]
        secret: bool,
        /// Read the other secret from the standard input.
        #[arg(long)]
        secret_stdin: bool,
        /// Whether people can log in with it.
        #[arg(long, value_name = "true|false")]
        active: Option<bool>,
    },
    /// Remove a provider. Whoever only logs in with it needs another invitation.
    Remove {
        /// Its name or its id.
        provider: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

const SECRET: &str = "The secret that it gave to this server";

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => {
            let answer = all(client).await?;
            output.show(&answer, || list(&answer))
        }
        Command::Add {
            name,
            issuer,
            client_id,
            secret_stdin,
        } => {
            let request = CreateProviderRequest {
                name: name.clone(),
                issuer,
                client_id,
                client_secret: Passwords::new(secret_stdin)?.current(SECRET)?,
            };
            let answer = client.api().create_provider(request).await?;
            output.show(&answer, || {
                format!(
                    "People can log in with {name} once they link their account of it, from \
                     their invitation or from their profile."
                )
            })
        }
        Command::Update {
            provider,
            name,
            client_id,
            secret,
            secret_stdin,
            active,
        } => {
            let found = find(client, &provider).await?;
            let is_same = name.is_none() && client_id.is_none() && active.is_none();
            if is_same && !secret && !secret_stdin {
                return Err(Failure::new("say what to change"));
            }
            let secret = (secret || secret_stdin)
                .then(|| Passwords::new(secret_stdin)?.current(SECRET))
                .transpose()?;
            let request = UpdateProviderRequest {
                id: found.id,
                revision: Some(found.revision),
                name,
                client_id,
                client_secret: secret,
                active,
            };
            let answer = client.api().update_provider(request).await?;
            output.show(&answer, || "Changed.".to_owned())
        }
        Command::Remove { provider, yes } => {
            let found = find(client, &provider).await?;
            ask::before_removing(&format!("Remove the provider {}?", found.name), yes)?;
            let request = DeleteProviderRequest { id: found.id };
            let answer = client.api().delete_provider(request).await?;
            output.show(&answer, || {
                format!("The provider {} is removed.", found.name)
            })
        }
    }
}

async fn all(client: &Client) -> Result<ListProvidersResponse> {
    let request = ListProvidersRequest::default();
    Ok(client.api().list_providers(request).await?)
}

async fn find(client: &Client, name: &str) -> Result<Provider> {
    let providers = all(client).await?.providers;
    let named = providers.iter().find(|one| one.name == name);
    let found = named.or_else(|| providers.iter().find(|one| name.parse() == Ok(one.id)));
    let found = found.cloned();
    found.ok_or_else(|| Failure::new(format_args!("there is no provider {name}")))
}

fn list(answer: &ListProvidersResponse) -> String {
    let rows = answer.providers.iter().map(|one| {
        let (name, issuer) = (one.name.clone(), one.issuer.clone());
        let client = one.client_id.clone();
        [one.id.to_string(), name, issuer, client, state(one.active)]
    });
    let header = ["ID", "NAME", "ADDRESS", "CLIENT ID", "STATE"];
    let table = table(header, rows, "There are no providers.");
    let address = plain(&answer.return_address);
    format!("{table}\n\nThe address to register at each provider: {address}")
}
