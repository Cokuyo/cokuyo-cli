//! `notification-groups`: users who are told of the alarms together.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    DeleteNotificationGroupRequest, ListNotificationGroupsRequest, ListNotificationGroupsResponse,
    NotificationGroup, UpdateNotificationGroupRequest,
};

use crate::ask;
use crate::commands::notifications::People;
use crate::error::{Failure, Result};
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the groups, with their users.
    List,
    /// Give a group another name.
    Rename {
        /// Its name or its id.
        group: String,
        /// Its new name.
        name: String,
    },
    /// Remove a group that no rule uses.
    Remove {
        /// Its name or its id.
        group: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => {
            let answer = all(client).await?;
            let people = if output.is_json() {
                People::default()
            } else {
                People::read(client).await?
            };
            output.show(&answer, || {
                let rows = answer.groups.iter().map(|group| {
                    let users = group.accounts.iter().map(|id| people.name(*id));
                    let users = users.collect::<Vec<_>>().join("\n");
                    [
                        group.id.to_string(),
                        group.name.clone(),
                        group.error.clone().unwrap_or(users),
                        group.used_by.to_string(),
                    ]
                });
                let header = ["ID", "NAME", "USERS", "USED BY"];
                table(header, rows, "There are no notification groups.")
            })
        }
        Command::Rename { group, name } => {
            let request = UpdateNotificationGroupRequest {
                id: find(client, &group).await?.id,
                name: Some(name),
                ..Default::default()
            };
            let answer = client.api().update_notification_group(request).await?;
            output.show(&answer, || "Renamed.".to_owned())
        }
        Command::Remove { group, yes } => {
            let found = find(client, &group).await?;
            let name = found.name;
            ask::before_removing(&format!("Remove the group {name}?"), yes)?;
            let request = DeleteNotificationGroupRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_notification_group(request).await?;
            output.show(&answer, || format!("The group {name} is removed."))
        }
    }
}

pub(crate) async fn all(client: &Client) -> Result<ListNotificationGroupsResponse> {
    let mut pages = client.api().pages(ListNotificationGroupsRequest::default());
    let mut all = ListNotificationGroupsResponse::default();
    while let Some(page) = pages.next().await? {
        all.groups.extend(page.groups);
    }
    Ok(all)
}

/// A group, by its name or its id.
async fn find(client: &Client, name: &str) -> Result<NotificationGroup> {
    let all = all(client).await?.groups;
    let has_id = |one: &&NotificationGroup| name.parse() == Ok(one.id);
    let named = all.iter().find(|one| one.name == name);
    let found = named.or_else(|| all.iter().find(has_id));
    let found = found.ok_or_else(|| Failure::new(format_args!("there is no group {name}")));
    found.cloned()
}
