//! `notifiers`: what the alarms are told through.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    DeleteNotifierRequest, ListNotifiersRequest, ListNotifiersResponse, Notifier, NotifierState,
    TestNotifierRequest, UpdateNotifierRequest,
};

use crate::ask;
use crate::commands::definitions::Scalar;
use crate::error::{Failure, Result};
use crate::output::{Output, name_of, properties, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the notifiers and how each one is.
    List,
    /// Show a notifier, with its settings.
    Show {
        /// Its name or its id.
        notifier: String,
    },
    /// Send a test message, and say what came of it.
    Test {
        /// Its name or its id.
        notifier: String,
        /// Where to send it, such as an email.
        #[arg(long, value_name = "ADDRESS")]
        to: String,
    },
    /// Give a notifier another name.
    Rename {
        /// Its name or its id.
        notifier: String,
        /// Its new name.
        name: String,
    },
    /// Remove a notifier that no rule uses.
    Remove {
        /// Its name or its id.
        notifier: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Show { notifier } => {
            let notifier = find(client, &notifier).await?;
            output.show(&notifier, || described(&notifier))
        }
        Command::Test { notifier, to } => {
            let Notifier { id, name, .. } = find(client, &notifier).await?;
            let address = to.clone();
            let request = TestNotifierRequest { id, address };
            let answer = client.api().test_notifier(request).await?;
            if let Some(error) = &answer.error {
                let why = format_args!("{name} could not send it to {to}: {error}");
                return Err(Failure::new(why));
            }
            output.show(&answer, || {
                format!("{name} sent a test message to {to}. Check that it arrives.")
            })
        }
        Command::Rename { notifier, name } => {
            let request = UpdateNotifierRequest {
                id: find(client, &notifier).await?.id,
                name: Some(name),
                ..Default::default()
            };
            let answer = client.api().update_notifier(request).await?;
            output.show(&answer, || "Renamed.".to_owned())
        }
        Command::Remove { notifier, yes } => {
            let found = find(client, &notifier).await?;
            let name = found.name;
            ask::before_removing(&format!("Remove the notifier {name}?"), yes)?;
            let request = DeleteNotifierRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_notifier(request).await?;
            output.show(&answer, || format!("The notifier {name} is removed."))
        }
    }
}

pub(crate) async fn all(client: &Client) -> Result<ListNotifiersResponse> {
    let mut pages = client.api().pages(ListNotifiersRequest::default());
    let mut all = ListNotifiersResponse::default();
    while let Some(page) = pages.next().await? {
        all.notifiers.extend(page.notifiers);
    }
    Ok(all)
}

/// A notifier, by its name or its id.
async fn find(client: &Client, name: &str) -> Result<Notifier> {
    let all = all(client).await?.notifiers;
    let has_id = |one: &&Notifier| name.parse() == Ok(one.id);
    let named = all.iter().find(|one| one.name == name);
    let found = named.or_else(|| all.iter().find(has_id));
    let found = found.ok_or_else(|| Failure::new(format_args!("there is no notifier {name}")));
    found.cloned()
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    output.show(&answer, || {
        let rows = answer.notifiers.iter().map(|one| {
            let status = one.status.clone().unwrap_or_default();
            [
                one.id.to_string(),
                one.name.clone(),
                one.plugin.clone(),
                one.used_by.to_string(),
                state(one),
                status.error.unwrap_or_default(),
            ]
        });
        let header = ["ID", "NAME", "PLUGIN", "USED BY", "STATE", "ERROR"];
        table(header, rows, "There are no notifiers.")
    })
}

fn state(notifier: &Notifier) -> String {
    let status = notifier.status.clone().unwrap_or_default();
    match status.state() {
        NotifierState::Unspecified => "?".to_owned(),
        state => name_of(state.as_str_name(), "NOTIFIER_STATE_"),
    }
}

fn described(notifier: &Notifier) -> String {
    let status = notifier.status.clone().unwrap_or_default();
    properties([
        ("Name", notifier.name.clone()),
        ("Id", notifier.id.to_string()),
        ("Plugin", notifier.plugin.clone()),
        ("Settings", Scalar::all_text(&notifier.settings)),
        ("Secrets", notifier.secrets.join(", ")),
        ("Used by", format!("{} rules", notifier.used_by)),
        (
            "State",
            format!("{} since {}", state(notifier), time(status.since_us)),
        ),
        ("Error", status.error.unwrap_or_default()),
        ("Errors", status.error_count.to_string()),
    ])
}
