//! `audit`: who did what, and whether somebody changed what the server keeps of it.

use clap::{Args, Subcommand, ValueEnum};
use cokuyo::api::{self, EventCategory};
use cokuyo::{Client, EventJournal};

use super::events::{self, Search};
use crate::error::{Failure, Result};
use crate::output::{Output, micros, note, plain, properties, time};

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct Audit {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    search: Search,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check that nobody changed or took out an entry. It ends with the code 4 if
    /// somebody did.
    Verify {
        /// The last entry that another check gave, such as 1200_9f3c…, which was kept
        /// outside the server.
        #[arg(long, value_name = "ENTRY")]
        since: Option<String>,
        /// The journal to check: the audit trail, or the one of alarms and of the server.
        #[arg(long, value_enum, default_value_t)]
        journal: Journal,
    },
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
enum Journal {
    #[default]
    Audit,
    Operation,
}

pub(crate) async fn run(audit: Audit, client: &Client, output: &Output) -> Result<()> {
    match audit.command {
        Some(Command::Verify { since, journal }) => verify(journal, since, client, output).await,
        None => {
            let categories = [
                EventCategory::Action,
                EventCategory::Configuration,
                EventCategory::Access,
            ];
            events::search(audit.search, &categories, client, output).await
        }
    }
}

async fn verify(
    journal: Journal,
    since: Option<String>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let mut verify = client.verify_events(match journal {
        Journal::Audit => EventJournal::Audit,
        Journal::Operation => EventJournal::Operation,
    });
    if let Some(since) = &since {
        verify = verify.since(since);
    }
    let verified = verify.await?;
    let answer = api::VerifyEventsResponse {
        after: verified.since,
        entries: verified.entries,
        last: verified.last,
        last_us: verified.last_time.map(micros),
        complete: verified.problem.is_none(),
        problem: verified.problem.map(|problem| api::EventChainProblem {
            kind: problem.kind.into(),
            first: problem.first,
            last: problem.last,
            message: problem.message,
        }),
    };
    output.show(&answer, || {
        properties([
            ("Entries checked", answer.entries.to_string()),
            ("Last good entry", answer.last.clone()),
            ("Stored", answer.last_us.map(time).unwrap_or_default()),
        ])
    })?;
    if let Some(problem) = answer.problem {
        let which = if problem.first == problem.last {
            format!("entry {}", problem.first)
        } else {
            format!("entries {} to {}", problem.first, problem.last)
        };
        let why = plain(&problem.message);
        return Err(Failure::NotWhole(format!(
            "the journal is not whole, {which}: {why}"
        )));
    }
    if !output.is_json() {
        note("Nobody changed it.");
        if since.is_some_and(|since| since != answer.after) {
            note("The entry that you gave is no longer kept: it was checked from the oldest one.");
        }
    }
    Ok(())
}
