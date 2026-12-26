//! `views entry`: the first view that each role sees.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{EntryViewChange, ListEntryViewsRequest, RoleRef, UpdateEntryViewsRequest};

use super::{all, find_in};
use crate::commands::roles;
use crate::error::Result;
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Entry {
    /// Show the first view of each role.
    List,
    /// Choose the first view of a role, or that of everybody whose roles have none.
    Set {
        /// Its name or its id.
        view: String,
        /// The role. It may be given many times.
        #[arg(long, value_name = "ROLE")]
        role: Vec<String>,
    },
    /// Leave a role, or everybody, without a first view of its own.
    Clear {
        /// The role. It may be given many times.
        #[arg(long, value_name = "ROLE")]
        role: Vec<String>,
    },
}

pub(crate) async fn run(command: Entry, client: &Client, output: &Output) -> Result<()> {
    match command {
        Entry::List => list(client, output).await,
        Entry::Set { view, role } => {
            let views = all(client).await?.views;
            let found = find_in(&views, &view)?;
            let done = format!("The first view is now {}.", found.name);
            change(&role, Some(found.id), &done, client, output).await
        }
        Entry::Clear { role } => {
            let done = "There is no first view of its own any more.";
            change(&role, None, done, client, output).await
        }
    }
}

async fn change(
    names: &[String],
    view: Option<u64>,
    done: &str,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let change = |role: Option<RoleRef>| EntryViewChange { role, view };
    let changes = if names.is_empty() {
        vec![change(None)]
    } else {
        let roles = roles::read(client, names).await?.into_iter();
        roles.map(|role| change(Some(role))).collect()
    };
    let request = UpdateEntryViewsRequest { changes };
    let answer = client.api().update_entry_views(request).await?;
    output.show(&answer, || done.to_owned())
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = client.api().list_entry_views(ListEntryViewsRequest {});
    let answer = answer.await?;
    if output.is_json() {
        return output.show(&answer, String::new);
    }
    let views = all(client).await?.views;
    let name = |id: u64| {
        let found = views.iter().find(|view| view.id == id);
        found.map_or_else(|| id.to_string(), |view| view.name.clone())
    };
    output.show(&answer, || {
        let everybody = answer.tenant_view.map(name).unwrap_or_default();
        let roles = answer.roles.iter().map(|one| {
            let role = match one.name.as_str() {
                "" => roles::names(one.role.as_slice(), &[]),
                name => name.to_owned(),
            };
            [role, one.view.map(name).unwrap_or_default()]
        });
        let everybody = ["(everybody else)".to_owned(), everybody];
        table(["ROLE", "FIRST VIEW"], roles.chain([everybody]), "")
    })
}
