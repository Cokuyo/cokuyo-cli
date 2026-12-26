//! `events`: what happened in the plant.

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use cokuyo::Client;
use cokuyo::api::{self, AlarmPriority, ErrorCode, EventAuthorKind, EventCategory, EventOrder};
use jiff::tz::TimeZone;
use serde_json::{Map, Value};

use super::download::{self, Format};
use super::{accounts, integrations, service_accounts};
use crate::error::Result;
use crate::output::{Output, name_of, note, plain, table, time_in};

/// How many events a page has at most.
const PAGE: usize = 1000;

#[derive(Debug, Args)]
pub(crate) struct Events {
    /// Only of this category. It may be given several times.
    #[arg(long = "category", value_enum, value_name = "CATEGORY")]
    categories: Vec<Category>,
    /// Only alarms with this priority or a higher one.
    #[arg(long, value_enum)]
    priority: Option<Priority>,
    #[command(flatten)]
    search: Search,
}

/// What `events` and `audit` share.
#[derive(Debug, Args)]
pub(crate) struct Search {
    /// Only about this variable, or about this folder and everything in it.
    path: Option<String>,
    /// Only since this moment, such as 2026-12-01 or 2026-12-01T14:30, in the time zone
    /// of the plant, or 2026-12-01T19:30:00Z.
    #[arg(long, value_name = "TIME")]
    from: Option<String>,
    /// Only before this moment.
    #[arg(long, value_name = "TIME")]
    to: Option<String>,
    /// The time zone of the times, such as America/Bogota. It is that of the plant if it
    /// is not given.
    #[arg(long, value_name = "NAME")]
    time_zone: Option<String>,
    /// Only of this kind, such as write, login or variable_changed. It may be given
    /// several times.
    #[arg(long = "kind", value_name = "KIND")]
    kinds: Vec<String>,
    /// Only what this person did, by their email or their id.
    #[arg(long, group = "who")]
    user: Option<String>,
    /// Only what this service account did, by its name or its id.
    #[arg(long, group = "who", value_name = "NAME")]
    service_account: Option<String>,
    /// Only what this integration did, by its name or its id.
    #[arg(long, group = "who", value_name = "NAME")]
    integration: Option<String>,
    /// How many events to show.
    #[arg(long, default_value_t = 100, value_name = "EVENTS")]
    #[arg(value_parser = clap::value_parser!(u32).range(1..))]
    limit: u32,
    /// Show the oldest first.
    #[arg(long)]
    oldest_first: bool,
    /// Download all of them as a file of this kind, the oldest first. It leaves an entry
    /// in the audit trail.
    #[arg(long, value_enum, conflicts_with_all = ["limit", "oldest_first"])]
    format: Option<Format>,
    /// Where to write the download, instead of the standard output. The ending .parquet
    /// says its kind.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["limit", "oldest_first"])]
    file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Category {
    /// The alarms, and what people did with them.
    Alarm,
    /// The server itself and its integrations.
    System,
    /// The writes.
    Action,
    /// The changes of the tree, the settings, the integrations, the users and the roles.
    Configuration,
    /// The logins, and what was refused.
    Access,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(super) enum Priority {
    Low,
    Medium,
    High,
    Critical,
}

impl From<Priority> for AlarmPriority {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::Low => Self::Low,
            Priority::Medium => Self::Medium,
            Priority::High => Self::High,
            Priority::Critical => Self::Critical,
        }
    }
}

pub(crate) async fn run(events: Events, client: &Client, output: &Output) -> Result<()> {
    let categories = events.categories.iter().map(|category| match category {
        Category::Alarm => EventCategory::Alarm,
        Category::System => EventCategory::System,
        Category::Action => EventCategory::Action,
        Category::Configuration => EventCategory::Configuration,
        Category::Access => EventCategory::Access,
    });
    let categories: Vec<_> = categories.collect();
    let priority = events.priority.map(AlarmPriority::from);
    find(events.search, &categories, priority, client, output).await
}

/// Shows or downloads the events of some categories.
pub(crate) async fn search(
    search: Search,
    categories: &[EventCategory],
    client: &Client,
    output: &Output,
) -> Result<()> {
    find(search, categories, None, client, output).await
}

/// The ids of the account and of the integration that were named. An id needs no
/// permission to see the others.
async fn who(search: &Search, client: &Client) -> Result<(Option<u64>, Option<u64>)> {
    let id = |name: &str| name.parse::<u64>().ok();
    if let Some(name) = &search.integration {
        let id = match id(name) {
            Some(id) => id,
            None => integrations::find(client, name).await?.id,
        };
        return Ok((None, Some(id)));
    }
    let account = match (&search.user, &search.service_account) {
        (Some(name), _) | (_, Some(name)) if id(name).is_some() => id(name),
        (Some(name), _) => Some(accounts::user(client, name).await?.id),
        (_, Some(name)) => Some(service_accounts::find(client, name).await?.id),
        _ => None,
    };
    Ok((account, None))
}

async fn find(
    search: Search,
    categories: &[EventCategory],
    priority: Option<AlarmPriority>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let (account, integration) = who(&search, client).await?;
    let categories = categories.iter().map(|category| i32::from(*category));
    let request = api::ReadEventsRequest {
        from: search.from.unwrap_or_default(),
        to: search.to.unwrap_or_default(),
        time_zone: search.time_zone.unwrap_or_default(),
        categories: categories.collect(),
        kinds: search.kinds,
        path: search.path.unwrap_or_default(),
        min_priority: priority.unwrap_or_default().into(),
        account,
        integration,
        ..Default::default()
    };
    if search.format.is_some() || search.file.is_some() {
        return save(request, search.format, search.file, client).await;
    }
    let limit = usize::try_from(search.limit).unwrap_or(usize::MAX);
    let order = if search.oldest_first {
        EventOrder::OldestFirst
    } else {
        EventOrder::NewestFirst
    };
    let answer = up_to(limit, order, request, client).await?;
    output.show(&answer, || {
        let zone = TimeZone::get(&answer.time_zone).unwrap_or_else(|_| TimeZone::system());
        let rows = answer.events.iter().map(|event| row(event, &zone));
        table(
            ["TIME", "WHO", "WHAT", "ABOUT", "DETAILS"],
            rows,
            "There are none.",
        )
    })?;
    if !output.is_json() && !answer.events.is_empty() {
        if !answer.time_zone.is_empty() {
            let zone = plain(&answer.time_zone);
            note(format_args!("The times are of {zone}."));
        }
        if !answer.next_cursor.is_empty() {
            note(format_args!("There may be more: --limit is {limit}."));
        }
    }
    Ok(())
}

/// The events of as many pages as it takes, in one answer.
async fn up_to(
    limit: usize,
    order: EventOrder,
    mut request: api::ReadEventsRequest,
    client: &Client,
) -> Result<api::ReadEventsResponse> {
    request.order = order.into();
    let mut all = api::ReadEventsResponse::default();
    loop {
        let left = limit - all.events.len();
        request.page_size = u32::try_from(left.min(PAGE)).unwrap_or(0);
        let mut page = client.api().read_events(request.clone()).await?;
        page.events.truncate(left);
        all.events.append(&mut page.events);
        all.time_zone = page.time_zone;
        all.next_cursor.clone_from(&page.next_cursor);
        if page.next_cursor.is_empty() || all.events.len() >= limit {
            return Ok(all);
        }
        request.cursor = page.next_cursor;
    }
}

async fn save(
    request: api::ReadEventsRequest,
    format: Option<Format>,
    file: Option<PathBuf>,
    client: &Client,
) -> Result<()> {
    let format = download::format(format, file.as_deref())?;
    let categories: Vec<_> = request.categories().collect();
    let mut events = client.events().categories(categories);
    if request.min_priority != 0 {
        events = events.at_least(request.min_priority());
    }
    if let Some(account) = request.account {
        events = events.by_account(account);
    }
    if let Some(integration) = request.integration {
        events = events.by_integration(integration);
    }
    let events = events
        .since(request.from)
        .until(request.to)
        .time_zone(request.time_zone)
        .kinds(request.kinds)
        .about(request.path);
    let from = events.download(format).await?;
    download::deliver(from, file.as_deref()).await
}

fn row(event: &api::Event, zone: &TimeZone) -> [String; 5] {
    [
        time_in(event.time_us, zone),
        author(&event.author.clone().unwrap_or_default()),
        event.kind.clone(),
        about(event),
        details(event, zone),
    ]
}

pub(super) fn author(author: &api::EventAuthor) -> String {
    let kind = name_of(author.kind().as_str_name(), "EVENT_AUTHOR_KIND_");
    match (author.name.as_str(), author.id) {
        ("", Some(id)) => format!("{kind} {id}"),
        ("", None) => kind,
        (name, _) if author.kind() == EventAuthorKind::User => name.to_owned(),
        (name, _) => format!("{name} ({kind})"),
    }
}

fn about(event: &api::Event) -> String {
    match &event.object {
        _ if !event.path.is_empty() => event.path.clone(),
        Some(object) => format!("{} {}", name_of(&object.kind, ""), object.name),
        None => String::new(),
    }
}

/// The kinds that are about telling somebody of an alarm.
const TELL: [&str; 3] = [
    "alarm_escalated",
    "notification_sent",
    "notification_failed",
];

/// What a person wants to know of it at once. The JSON has everything.
fn details(event: &api::Event, zone: &TimeZone) -> String {
    let mut details = Vec::new();
    let tells = TELL.contains(&event.kind.as_str());
    if event.refused.is_some() {
        let mut why = match event.refused() {
            ErrorCode::Unspecified => "refused".to_owned(),
            code => format!("refused: {}", name_of(code.as_str_name(), "")),
        };
        if event.times > 1 {
            why = format!("{why}, {} times", event.times);
        }
        details.push(why);
        details.extend(fields(&read(&event.after), zone));
        details.extend(sign_on(&read(&event.details)));
    } else {
        details.extend(change(&event.before, &event.after));
    }
    if !event.failure.is_empty() {
        let what = if tells { "not sent" } else { "not taken" };
        details.push(format!("{what}: {}", event.failure));
    }
    if !event.message.is_empty() {
        details.push(event.message.clone());
    }
    if let Some(rule) = event.object.as_ref().filter(|_| tells) {
        details.push(format!("rule: {}", rule.name));
    }
    if details.is_empty() || tells {
        let mut rest = read(&event.details);
        // A person knows it by its name.
        if let Some(rest) = rest.as_object_mut()
            && let Some(name) = rest.remove("notifier_name")
        {
            rest.insert("notifier".to_owned(), name);
        }
        details.extend(fields(&rest, zone));
    }
    details.join("; ")
}

/// The provider with whose account somebody tried to log in, and why they could not.
fn sign_on(details: &Value) -> Vec<String> {
    let Some(provider) = details["provider"]["name"].as_str() else {
        return Vec::new();
    };
    let reason = details["reason"].as_str().map(|name| name_of(name, ""));
    let message = details["message"].as_str().map(str::to_owned);
    [Some(format!("provider: {provider}")), reason, message]
        .into_iter()
        .flatten()
        .collect()
}

fn read(json: &str) -> Value {
    match json {
        "" => Value::Null,
        json => serde_json::from_str(json).unwrap_or_else(|_| Value::from(json)),
    }
}

/// What is not the same before and after.
fn change(before: &str, after: &str) -> Vec<String> {
    match (read(before), read(after)) {
        (Value::Null, Value::Null) => Vec::new(),
        (Value::Object(before), Value::Object(after)) => {
            let none = Value::Null;
            let mut names: Vec<_> = before.keys().chain(after.keys()).collect();
            names.sort_unstable();
            names.dedup();
            let pairs = names.into_iter().map(|name| {
                let of = |fields: &Map<String, Value>| fields.get(name).unwrap_or(&none).clone();
                (name, of(&before), of(&after))
            });
            pairs
                .filter(|(_, before, after)| before != after)
                .map(|(name, before, after)| {
                    format!("{name}: {} -> {}", short(&before), short(&after))
                })
                .collect()
        }
        // What is created or removed has its name already.
        (Value::Object(_), Value::Null) | (Value::Null, Value::Object(_)) => Vec::new(),
        (before, after) => vec![format!("{} -> {}", short(&before), short(&after))],
    }
}

fn fields(details: &Value, zone: &TimeZone) -> Vec<String> {
    match details {
        Value::Null => Vec::new(),
        Value::Object(fields) => {
            let known = fields.iter().filter(|(_, value)| !value.is_null());
            known
                .map(
                    |(name, value)| match (name.strip_suffix("_us"), value.as_i64()) {
                        (Some(name), Some(micros)) => {
                            format!("{}: {}", name_of(name, ""), time_in(micros, zone))
                        }
                        _ => format!("{}: {}", name_of(name, ""), short(value)),
                    },
                )
                .collect()
        }
        other => vec![short(other)],
    }
}

fn short(value: &Value) -> String {
    match value {
        Value::Null => "nothing".to_owned(),
        Value::String(text) => text.clone(),
        Value::Array(all) => all.iter().map(short).collect::<Vec<_>>().join(", "),
        Value::Object(fields) if fields.contains_key("path") => short(&fields["path"]),
        Value::Object(fields) if fields.contains_key("before") && fields.contains_key("after") => {
            format!(
                "{} -> {}",
                short(&fields["before"]),
                short(&fields["after"])
            )
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_shows_only_what_changed() {
        let of = |before, after| change(before, after).join("; ");
        assert_eq!(of("20.5", "21"), "20.5 -> 21");
        assert_eq!(of("", "\"on\""), "nothing -> on");
        assert_eq!(
            of(
                r#"{"name":"a","unit":"bar"}"#,
                r#"{"name":"a","unit":"psi","min":1}"#
            ),
            "min: nothing -> 1; unit: bar -> psi"
        );
        assert_eq!(of("", r#"{"name":"a"}"#), "");
        assert_eq!(of("", ""), "");
    }

    #[test]
    fn a_detail_is_read_by_people() {
        let details = read(
            r#"{"to_us":1000000,"interval":null,"variables":[{"id":1,"path":"/a"},{"id":2,"path":"/b"}]}"#,
        );
        let setting = read(r#"{"access.min":{"before":null,"after":"12"}}"#);
        let setting = fields(&setting, &TimeZone::UTC);
        assert_eq!(setting, ["access.min: nothing -> 12"]);
        assert_eq!(
            fields(&details, &TimeZone::UTC),
            ["to: 1970-01-01 00:00:01.000", "variables: /a, /b"]
        );
    }
}
