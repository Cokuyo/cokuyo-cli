//! `service-accounts`: the accounts of programs.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    CreateServiceAccountRequest, ListServiceAccountsRequest, ListServiceAccountsResponse,
    ServiceAccount, UpdateServiceAccountRequest,
};

use crate::commands::accounts::{all_users, new_roles, state, user};
use crate::commands::roles;
use crate::error::{Failure, Result};
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the service accounts, also those that are not active.
    List,
    /// Create a service account. It logs in with a token, from `cokuyo tokens
    /// create`.
    Create {
        /// Its name, which no other service account has.
        name: String,
        /// A role, such as operator. It may be given many times.
        #[arg(long = "role", required = true, value_name = "ROLE")]
        roles: Vec<String>,
        /// The email or the id of the user who answers for it. It is you if it is
        /// not given.
        #[arg(long, value_name = "USER")]
        owner: Option<String>,
    },
    /// Change a service account. What is not given stays.
    Update {
        /// Its name or its id.
        account: String,
        /// Its new name.
        #[arg(long)]
        name: Option<String>,
        /// All the roles from now on. It may be given many times.
        #[arg(long = "role", value_name = "ROLE")]
        roles: Vec<String>,
        /// The email or the id of the user who answers for it.
        #[arg(long, value_name = "USER")]
        owner: Option<String>,
    },
    /// Let a service account log in again.
    Activate {
        /// Its name or its id.
        account: String,
    },
    /// Keep a service account from logging in, and close its connections.
    Deactivate {
        /// Its name or its id.
        account: String,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Create { name, roles, owner } => {
            let request = CreateServiceAccountRequest {
                name: name.clone(),
                owner: owner_id(client, owner).await?,
                roles: roles::read(client, &roles).await?,
            };
            let answer = client.api().create_service_account(request).await?;
            output.show(&answer, || {
                format!("{name} is created. Give it a token with `cokuyo tokens create`.")
            })
        }
        Command::Update {
            account,
            name,
            roles,
            owner,
        } => {
            if name.is_none() && owner.is_none() && roles.is_empty() {
                return Err(Failure::new("say what to change"));
            }
            let change = UpdateServiceAccountRequest {
                name,
                owner: owner_id(client, owner).await?,
                roles: new_roles(client, &roles).await?,
                ..Default::default()
            };
            update(&account, change, "Changed.", client, output).await
        }
        Command::Activate { account } => {
            let change = UpdateServiceAccountRequest {
                active: Some(true),
                ..Default::default()
            };
            update(&account, change, "It can log in.", client, output).await
        }
        Command::Deactivate { account } => {
            let change = UpdateServiceAccountRequest {
                active: Some(false),
                ..Default::default()
            };
            update(&account, change, "It can no longer log in.", client, output).await
        }
    }
}

async fn owner_id(client: &Client, owner: Option<String>) -> Result<Option<u64>> {
    match owner {
        Some(owner) => Ok(Some(user(client, &owner).await?.id)),
        None => Ok(None),
    }
}

async fn update(
    name: &str,
    change: UpdateServiceAccountRequest,
    done: &str,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let id = find(client, name).await?.id;
    let request = UpdateServiceAccountRequest { id, ..change };
    let answer = client.api().update_service_account(request).await?;
    output.show(&answer, || done.to_owned())
}

async fn all(client: &Client) -> Result<ListServiceAccountsResponse> {
    let mut pages = client.api().pages(ListServiceAccountsRequest::default());
    let mut all = ListServiceAccountsResponse::default();
    while let Some(page) = pages.next().await? {
        all.service_accounts.extend(page.service_accounts);
    }
    Ok(all)
}

/// A service account, by its name or its id.
pub(crate) async fn find(client: &Client, name: &str) -> Result<ServiceAccount> {
    let accounts = all(client).await?.service_accounts;
    let has_id = |account: &&ServiceAccount| name.parse() == Ok(account.id);
    let named = accounts.iter().find(|account| account.name == name);
    let found = named.or_else(|| accounts.iter().find(has_id)).cloned();
    found.ok_or_else(|| Failure::new(format_args!("there is no service account {name}")))
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    let (roles, users) = if output.is_json() {
        (Vec::new(), Vec::new())
    } else {
        (
            roles::all(client).await?.roles,
            all_users(client).await?.users,
        )
    };
    output.show(&answer, || {
        let rows = answer.service_accounts.iter().map(|account| {
            let owner = users.iter().find(|user| user.id == account.owner);
            [
                account.id.to_string(),
                account.name.clone(),
                owner.map_or_else(|| account.owner.to_string(), |owner| owner.email.clone()),
                roles::names(&account.roles, &roles),
                state(account.active),
            ]
        });
        let header = ["ID", "NAME", "OWNER", "ROLES", "STATE"];
        table(header, rows, "There are no service accounts.")
    })
}
