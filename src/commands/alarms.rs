//! `alarms`: those that need attention, and what is done with them.

use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use clap::{Args, Subcommand};
use cokuyo::{
    ActOnAlarms, Acted, ActiveAlarm, Client, EventAuthor, FolderRef, FollowAlarms, FollowingAlarms,
    SeenAlarm, ServerError, api,
};
use serde_json::{Value as Json, json};

use super::events::{Priority, author};
use super::values::{read_duration, value_json};
use crate::error::{Failure, Result};
use crate::output::{Output, micros, name_of, note, plain, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the alarms that need attention, the most urgent first.
    List(Which),
    /// Show them, and then each change, until Ctrl+C.
    Watch(Which),
    /// Say that you have seen some alarms and take care of them.
    #[command(visible_alias = "ack")]
    Acknowledge {
        #[command(flatten)]
        alarms: Named,
        /// What to add, for the others to read.
        #[arg(long)]
        comment: Option<String>,
    },
    /// Hide some alarms for a while. They are still watched, but notify nobody.
    Shelve {
        #[command(flatten)]
        alarms: Named,
        /// For how long, such as 30m or 8h.
        #[arg(long = "for", value_name = "DURATION", value_parser = read_duration)]
        lasts: Duration,
        /// Why.
        #[arg(long)]
        reason: String,
    },
    /// Show some alarms that were shelved before their time.
    Unshelve {
        #[command(flatten)]
        alarms: Named,
    },
    /// Turn some alarms off until somebody puts them back in service, such as while a
    /// machine is repaired.
    OutOfService {
        #[command(flatten)]
        alarms: Named,
        /// Why.
        #[arg(long)]
        reason: String,
    },
    /// Turn some alarms on again.
    BackInService {
        #[command(flatten)]
        alarms: Named,
    },
}

#[derive(Debug, Args)]
pub(crate) struct Which {
    /// Only those of this folder and of everything in it.
    #[arg(default_value = "/", value_parser = read_folder)]
    folder: FolderRef,
    /// Only alarms with this priority or a higher one.
    #[arg(long, value_enum)]
    priority: Option<Priority>,
    /// Also those that are shelved or out of service.
    #[arg(long)]
    hidden: bool,
}

#[derive(Debug, Args)]
pub(crate) struct Named {
    /// The alarms, as `list` shows them: 12@480 is the alarm 12, as it was when it became
    /// active in the batch 480. Without the @ and what follows, it is as it is now.
    #[arg(required = true, value_name = "ALARM")]
    alarms: Vec<Seen>,
}

impl Named {
    fn ids(&self) -> Vec<u64> {
        self.alarms.iter().map(|seen| seen.alarm).collect()
    }
}

/// An alarm, and the activation that the person saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    alarm: u64,
    seq: Option<u64>,
}

impl FromStr for Seen {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, String> {
        let number = |text: &str| {
            text.parse()
                .map_err(|_| "an alarm is named as in 12 or 12@480".to_owned())
        };
        Ok(match text.split_once('@') {
            Some((alarm, seq)) => Self {
                alarm: number(alarm)?,
                seq: Some(number(seq)?),
            },
            None => Self {
                alarm: number(text)?,
                seq: None,
            },
        })
    }
}

/// A path, or an id when it is only digits.
#[expect(
    clippy::unnecessary_wraps,
    reason = "clap takes a function that may fail"
)]
fn read_folder(text: &str) -> std::result::Result<FolderRef, String> {
    Ok(match text.parse::<u64>() {
        Ok(id) => FolderRef::Id(id),
        Err(_) => FolderRef::from(text),
    })
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List(which) => list(which, client, output).await,
        Command::Watch(which) => watch(which, client, output).await,
        Command::Acknowledge { alarms, comment } => {
            let seen = as_seen(&alarms.alarms, client).await?;
            let mut acknowledge = client.acknowledge(seen);
            if let Some(comment) = comment {
                acknowledge = acknowledge.comment(comment);
            }
            show(&alarms.ids(), acknowledge.await?, "acknowledged", output)
        }
        Command::Shelve {
            alarms,
            lasts,
            reason,
        } => {
            let ids = alarms.ids();
            let action = client.shelve(ids.iter().copied(), lasts, reason);
            act(&ids, action, "shelved", output).await
        }
        Command::Unshelve { alarms } => {
            let ids = alarms.ids();
            let action = client.unshelve(ids.iter().copied());
            act(&ids, action, "no longer shelved", output).await
        }
        Command::OutOfService { alarms, reason } => {
            let ids = alarms.ids();
            let action = client.take_out_of_service(ids.iter().copied(), reason);
            act(&ids, action, "out of service", output).await
        }
        Command::BackInService { alarms } => {
            let ids = alarms.ids();
            let action = client.put_back_in_service(ids.iter().copied());
            act(&ids, action, "back in service", output).await
        }
    }
}

fn follow(which: Which, client: &Client) -> FollowAlarms<'_> {
    let mut follow = client.follow_alarms(which.folder);
    if let Some(priority) = which.priority {
        follow = follow.at_least(priority.into());
    }
    if which.hidden {
        follow = follow.with_hidden();
    }
    follow
}

/// Waits for the whole list, also if the connection is lost before it arrives.
async fn whole(follow: FollowAlarms<'_>) -> Result<FollowingAlarms> {
    let mut following = follow.await?;
    while !following.is_current() {
        following.next().await?;
    }
    Ok(following)
}

async fn list(which: Which, client: &Client, output: &Output) -> Result<()> {
    let following = whole(follow(which, client)).await?;
    let alarms = following.list();
    let json: Vec<_> = alarms.iter().map(|alarm| alarm_json(alarm)).collect();
    output.show(&json!({ "alarms": json }), || {
        table(
            ["ALARM", "PRIORITY", "STATE", "SINCE", "VARIABLE", "MESSAGE"],
            alarms.iter().map(|alarm| row(alarm)),
            "No alarm needs attention.",
        )
    })
}

async fn watch(which: Which, client: &Client, output: &Output) -> Result<()> {
    let mut following = follow(which, client).await?;
    loop {
        let news = following.next().await?;
        if output.is_json() {
            let changed: Vec<_> = news.changed.iter().map(alarm_json).collect();
            let removed: Vec<_> = news.gone.iter().map(|alarm| alarm.id.to_string()).collect();
            let json = json!({
                "changed": changed,
                "removed": removed,
                "isCurrent": news.is_current,
            });
            output.line(&json, String::new)?;
            continue;
        }
        if !news.is_current {
            note("There is no connection. What is shown may have changed.");
        }
        for alarm in &news.changed {
            output.line(&Json::Null, || line(alarm, &state(alarm)))?;
        }
        for alarm in &news.gone {
            output.line(&Json::Null, || line(alarm, "off the list"))?;
        }
    }
}

/// The activation of each alarm that the person saw, or the one that it has now.
async fn as_seen(named: &[Seen], client: &Client) -> Result<Vec<SeenAlarm>> {
    let mut now = HashMap::new();
    if named.iter().any(|seen| seen.seq.is_none()) {
        let following = whole(client.follow_alarms("/").with_hidden()).await?;
        for alarm in following.list() {
            now.insert(alarm.id, SeenAlarm::from(alarm).seq);
        }
    }
    let seen = named.iter().map(|&Seen { alarm, seq }| {
        let seq = seq.or_else(|| now.get(&alarm).copied());
        let seq = seq.ok_or_else(|| {
            Failure::new(format_args!(
                "the alarm {alarm} is not among those that need attention"
            ))
        })?;
        Ok(SeenAlarm { alarm, seq })
    });
    seen.collect()
}

async fn act(ids: &[u64], action: ActOnAlarms<'_>, what: &str, output: &Output) -> Result<()> {
    show(ids, action.await?, what, output)
}

/// What came of each alarm. The command fails when one was refused.
fn show(
    ids: &[u64],
    results: Vec<std::result::Result<Acted, ServerError>>,
    what: &str,
    output: &Output,
) -> Result<()> {
    let json: Vec<_> = results
        .iter()
        .map(|result| match result {
            Ok(acted) => json!({ "alreadyDone": *acted == Acted::Before }),
            Err(error) => {
                json!({ "error": { "code": error.code.as_str_name(), "message": error.message } })
            }
        })
        .collect();
    let mut refused = Vec::new();
    let mut lines = Vec::new();
    for (id, result) in ids.iter().zip(&results) {
        match result {
            Ok(Acted::Now) => lines.push(format!("The alarm {id} is {what}.")),
            Ok(Acted::Before) => lines.push(format!("The alarm {id} was {what} already.")),
            Err(error) => refused.push(format!("the alarm {id}: {}", plain(&error.message))),
        }
    }
    if output.is_json() || !lines.is_empty() {
        output.show(&json!({ "results": json }), || lines.join("\n"))?;
    }
    if refused.is_empty() {
        return Ok(());
    }
    Err(Failure::new(refused.join("\n  ")))
}

/// How the other commands name it.
fn name(alarm: &ActiveAlarm) -> String {
    match &alarm.activation {
        Some(activation) => format!("{}@{}", alarm.id, activation.seq),
        None => alarm.id.to_string(),
    }
}

fn priority(alarm: &ActiveAlarm) -> String {
    name_of(alarm.priority.as_str_name(), "ALARM_PRIORITY_")
}

fn since(alarm: &ActiveAlarm) -> String {
    let value = alarm.activation.as_ref().and_then(|one| one.value.as_ref());
    value.map_or_else(String::new, |value| time(micros(value.time)))
}

fn state(alarm: &ActiveAlarm) -> String {
    let mut states = Vec::new();
    if let Some(activation) = &alarm.activation {
        states.push(if activation.is_over { "over" } else { "active" }.to_owned());
        if let Some(acknowledged) = &activation.acknowledged {
            let mut text = format!("acknowledged by {}", author(&wire(&acknowledged.by)));
            if let Some(comment) = &acknowledged.comment {
                text = format!("{text}: {comment}");
            }
            states.push(text);
        }
    }
    if let Some(shelved) = &alarm.shelved {
        let (by, until) = (author(&wire(&shelved.by)), time(micros(shelved.until)));
        states.push(format!("shelved by {by} until {until}: {}", shelved.reason));
    }
    if let Some(out) = &alarm.out_of_service {
        let by = author(&wire(&out.by));
        states.push(format!("out of service by {by}: {}", out.reason));
    }
    states.join(", ")
}

fn row(alarm: &ActiveAlarm) -> [String; 6] {
    [
        name(alarm),
        priority(alarm),
        state(alarm),
        since(alarm),
        alarm.path.clone(),
        alarm.message.clone(),
    ]
}

fn line(alarm: &ActiveAlarm, state: &str) -> String {
    let (since, name, priority) = (since(alarm), name(alarm), priority(alarm));
    let line = format!(
        "{since:23}  {name}  {priority}  {state}  {}  {}",
        alarm.path, alarm.message
    );
    plain(&line).replace('\n', " ")
}

fn wire(author: &EventAuthor) -> api::EventAuthor {
    api::EventAuthor {
        kind: author.kind.into(),
        id: author.id,
        name: author.name.clone().unwrap_or_default(),
        place: author.place.into(),
        address: author.address.clone().unwrap_or_default(),
        place_id: author.place_id,
        place_name: author.place_name.clone().unwrap_or_default(),
    }
}

/// An `ActiveAlarm` of the protocol, in its JSON.
fn alarm_json(alarm: &ActiveAlarm) -> Json {
    let mut json = json!({
        "alarm": alarm.id.to_string(),
        "variable": alarm.variable.to_string(),
        "path": alarm.path,
        "priority": alarm.priority.as_str_name(),
        "message": alarm.message,
    });
    if let Some(response) = &alarm.response {
        json["response"] = response.as_str().into();
    }
    if let Some(activation) = &alarm.activation {
        let mut one = json!({ "seq": activation.seq.to_string() });
        if let Some(value) = &activation.value {
            one["value"] = value_json(value);
        }
        if activation.is_over {
            one["returned"] = activation
                .returned
                .as_ref()
                .map_or_else(|| json!({}), value_json);
        }
        if let Some(acknowledged) = &activation.acknowledged {
            one["acknowledged"] = json!({ "by": wire(&acknowledged.by) });
            if let Some(comment) = &acknowledged.comment {
                one["acknowledged"]["comment"] = comment.as_str().into();
            }
        }
        json["activation"] = one;
    }
    if let Some(shelved) = &alarm.shelved {
        json["shelved"] = json!({
            "by": wire(&shelved.by),
            "untilUs": micros(shelved.until).to_string(),
            "reason": shelved.reason,
        });
    }
    if let Some(out) = &alarm.out_of_service {
        json["outOfService"] = json!({ "by": wire(&out.by), "reason": out.reason });
    }
    json
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alarm_is_named_with_what_was_seen_of_it() {
        let seen = |text: &str| text.parse::<Seen>();
        let (alarm, seq) = (12, Some(480));
        assert_eq!(seen("12@480"), Ok(Seen { alarm, seq }));
        assert_eq!(seen("12"), Ok(Seen { alarm, seq: None }));
        for wrong in ["", "@", "12@", "@480", "/north", "-1"] {
            assert!(seen(wrong).is_err(), "{wrong}");
        }
    }
}
