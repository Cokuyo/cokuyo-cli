//! `backups`: the copies that the server keeps of everything it has.

use std::time::Duration;

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{BackupKind, CreateBackupRequest, ListBackupsRequest, ListBackupsResponse};
use tokio::time::sleep;

use super::gateways::bytes;
use crate::error::{Failure, Result};
use crate::output::{Output, name_of, note, table, time};

/// How often to look at how a backup goes.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the backups that the server keeps, and whether they go well.
    List,
    /// Make one now, and wait until it is there.
    Create,
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    if matches!(command, Command::Create) {
        client.api().create_backup(CreateBackupRequest {}).await?;
        note("The server makes a backup.");
        // It may not have begun yet.
        sleep(PAUSE).await;
        while client
            .api()
            .list_backups(ListBackupsRequest {})
            .await?
            .making
        {
            sleep(PAUSE).await;
        }
    }
    let answer = client.api().list_backups(ListBackupsRequest {}).await?;
    output.show(&answer, || show(&answer))?;
    if !answer.enabled {
        note("The server makes no backup by itself: its settings say so.");
    }
    if !answer.key_saved {
        note(
            "Nobody said that the key of the backups is kept away from the machine. Without it \
             they cannot be read: see `cokuyo-server backup key` there.",
        );
    }
    match answer.problem {
        Some(problem) => Err(Failure::new(format_args!("the last one failed: {problem}"))),
        None => Ok(()),
    }
}

fn show(answer: &ListBackupsResponse) -> String {
    let rows = answer.backups.iter().map(|backup| {
        let kind = match backup.kind() {
            BackupKind::Daily => "of the day".to_owned(),
            BackupKind::Manual => "asked for".to_owned(),
            BackupKind::Upgrade => "before an upgrade".to_owned(),
            BackupKind::Import => "before an import".to_owned(),
            other => name_of(other.as_str_name(), "BACKUP_KIND_"),
        };
        [
            backup.name.clone(),
            time(backup.made_us),
            kind,
            bytes(backup.size),
        ]
    });
    table(
        ["NAME", "MADE", "WHY", "SIZE"],
        rows,
        "There are no backups yet.",
    )
}
