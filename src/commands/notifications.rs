//! `notifications`: the rules that say which alarms are told, to whom and when.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use cokuyo::api::{
    self, FieldValues, ListNotificationRulesRequest, ListNotificationRulesResponse,
    NotificationGroup, NotificationGroupAccounts, NotificationRule, NotificationStep,
    NotificationSteps, Notifier, SecretValue, User,
};
use cokuyo::{Client, Error, ErrorCode};

use crate::ask;
use crate::commands::accounts::all_users;
use crate::commands::definitions::{fields, to_fields};
use crate::commands::integrations::{named, read_yaml};
use crate::commands::told::{Alarms, Channel, Names, Rule, Told, duration_text, same_steps};
use crate::commands::{notification_groups, notifiers};
use crate::error::{Failure, Result};
use crate::output::{Output, name_of, note, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the rules. Without any, nobody is told of the alarms.
    List,
    /// Create the notifiers, the groups and the rules that a YAML file has and the
    /// tenant does not, and change the rest to be as it says. It removes nothing.
    ///
    /// They are done one by one, in that order, until one cannot be. One that is
    /// already so is not touched.
    Apply {
        /// The file, or - for the standard input.
        file: PathBuf,
    },
    /// Write all the notifiers, groups and rules as YAML, as `apply` takes them. The
    /// secrets are left out.
    Export {
        /// The file to write, instead of showing it.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Give a rule another name.
    Rename {
        /// Its name or its id.
        rule: String,
        /// Its new name.
        name: String,
    },
    /// Put a rule in use again.
    Enable {
        /// Its name or its id.
        rule: String,
    },
    /// Keep a rule from telling anybody, without removing it.
    Disable {
        /// Its name or its id.
        rule: String,
    },
    /// Remove a rule.
    Remove {
        /// Its name or its id.
        rule: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Apply { file } => apply(&file, client, output).await,
        Command::Export { file } => export(file.as_deref(), client, output).await,
        Command::Rename { rule, name } => {
            let change = api::UpdateNotificationRuleRequest {
                name: Some(name),
                ..Default::default()
            };
            update(&rule, change, "Renamed.", client, output).await
        }
        Command::Enable { rule } => {
            let change = api::UpdateNotificationRuleRequest {
                enabled: Some(true),
                ..Default::default()
            };
            update(&rule, change, "It is enabled.", client, output).await
        }
        Command::Disable { rule } => {
            let change = api::UpdateNotificationRuleRequest {
                enabled: Some(false),
                ..Default::default()
            };
            update(&rule, change, "It is disabled.", client, output).await
        }
        Command::Remove { rule, yes } => {
            let found = find(client, &rule).await?;
            let name = found.name;
            ask::before_removing(&format!("Remove the rule {name}?"), yes)?;
            let request = api::DeleteNotificationRuleRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_notification_rule(request).await?;
            output.show(&answer, || format!("The rule {name} is removed."))
        }
    }
}

/// The emails of the users, by their ids.
#[derive(Debug, Default)]
pub(crate) struct People(HashMap<u64, String>);

impl People {
    /// Nobody, for one who may not see the users: they are then told by their ids.
    pub(crate) async fn read(client: &Client) -> Result<Self> {
        match all_users(client).await {
            Ok(all) => {
                let names = all.users.into_iter();
                Ok(Self(
                    names.map(|User { id, email, .. }| (id, email)).collect(),
                ))
            }
            Err(Failure::Sdk(Error::Server(error)))
                if error.code == ErrorCode::PermissionDenied =>
            {
                Ok(Self::default())
            }
            Err(failure) => Err(failure),
        }
    }

    pub(crate) fn name(&self, id: u64) -> String {
        let name = self.0.get(&id).cloned();
        name.unwrap_or_else(|| id.to_string())
    }

    /// The ids of some users, by their emails or their ids.
    fn ids(&self, names: &[String]) -> Result<Vec<u64>> {
        let ids = names.iter().map(|name| {
            let email = name.to_lowercase();
            let found = self.0.iter().find(|(_, known)| **known == email);
            let id = found.map(|(id, _)| *id).or_else(|| name.parse().ok());
            id.ok_or_else(|| Failure::new(format_args!("there is no user {name}")))
        });
        ids.collect()
    }
}

async fn all(client: &Client) -> Result<ListNotificationRulesResponse> {
    let mut pages = client.api().pages(ListNotificationRulesRequest::default());
    let mut all = ListNotificationRulesResponse::default();
    while let Some(page) = pages.next().await? {
        all.rules.extend(page.rules);
    }
    Ok(all)
}

/// A rule, by its name or its id.
async fn find(client: &Client, name: &str) -> Result<NotificationRule> {
    let all = all(client).await?.rules;
    let has_id = |one: &&NotificationRule| name.parse() == Ok(one.id);
    let named = all.iter().find(|one| one.name == name);
    let found = named.or_else(|| all.iter().find(has_id));
    let found = found.ok_or_else(|| Failure::new(format_args!("there is no rule {name}")));
    found.cloned()
}

async fn update(
    name: &str,
    change: api::UpdateNotificationRuleRequest,
    done: &str,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let id = find(client, name).await?.id;
    let request = api::UpdateNotificationRuleRequest { id, ..change };
    let answer = client.api().update_notification_rule(request).await?;
    output.show(&answer, || done.to_owned())
}

/// Everything that a rule names.
struct Known {
    notifiers: Vec<Notifier>,
    groups: Vec<NotificationGroup>,
    people: People,
}

impl Known {
    async fn read(client: &Client) -> Result<Self> {
        Ok(Self {
            notifiers: notifiers::all(client).await?.notifiers,
            groups: notification_groups::all(client).await?.groups,
            people: People::read(client).await?,
        })
    }
}

impl Names for Known {
    fn notifier(&self, id: u64) -> String {
        let found = self.notifiers.iter().find(|one| one.id == id);
        found.map_or_else(|| id.to_string(), |one| one.name.clone())
    }

    fn group(&self, id: u64) -> String {
        let found = self.groups.iter().find(|one| one.id == id);
        found.map_or_else(|| id.to_string(), |one| one.name.clone())
    }

    fn user(&self, id: u64) -> String {
        self.people.name(id)
    }

    fn notifier_id(&self, name: &str) -> Result<u64> {
        let found = self.notifiers.iter().find(|one| one.name == name);
        let found = found.map(|one| one.id);
        found.ok_or_else(|| Failure::new(format_args!("there is no notifier {name}")))
    }

    fn group_ids(&self, names: &[String]) -> Result<Vec<u64>> {
        let ids = names.iter().map(|name| {
            let found = self.groups.iter().find(|one| one.name == *name);
            let found = found.map(|one| one.id);
            found.ok_or_else(|| Failure::new(format_args!("there is no group {name}")))
        });
        ids.collect()
    }

    fn user_ids(&self, names: &[String]) -> Result<Vec<u64>> {
        self.people.ids(names)
    }
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    if output.is_json() {
        return output.show(&answer, String::new);
    }
    let known = Known::read(client).await?;
    output.show(&answer, || {
        let rows = answer.rules.iter().map(|rule| {
            let state = if rule.enabled { "enabled" } else { "disabled" };
            let priority = name_of(rule.min_priority().as_str_name(), "ALARM_PRIORITY_");
            let steps = rule.steps.iter().map(|step| step_text(step, &known));
            [
                rule.id.to_string(),
                rule.name.clone(),
                state.to_owned(),
                alarms_text(rule),
                priority,
                match &rule.error {
                    Some(error) => error.clone(),
                    None => steps.collect::<Vec<_>>().join("\n"),
                },
            ]
        });
        let header = ["ID", "NAME", "STATE", "ALARMS", "PRIORITY FROM", "TELLS"];
        table(
            header,
            rows,
            "There are no rules, so nobody is told of the alarms.",
        )
    })
}

fn alarms_text(rule: &NotificationRule) -> String {
    let alarms = rule.alarms.clone().unwrap_or_default();
    if alarms.everything {
        return "all".to_owned();
    }
    let folders = alarms.folders.iter().map(|folder| {
        let path = folder.path.trim_end_matches('/');
        format!("{path}/**")
    });
    let variables = alarms
        .variables
        .iter()
        .map(|variable| variable.path.clone());
    folders.chain(variables).collect::<Vec<_>>().join("\n")
}

/// A step, as `after 10m, Plant mail: ana@example.com, Night shift`.
fn step_text(step: &NotificationStep, known: &Known) -> String {
    let users = step.accounts.iter().map(|id| known.user(*id));
    let groups = step.groups.iter().map(|id| known.group(*id));
    let everybody = users.chain(groups).chain(step.addresses.iter().cloned());
    let everybody = everybody.collect::<Vec<_>>().join(", ");
    let notifier = known.notifier(step.notifier);
    let when = match step.delay_ms {
        0 => "at once".to_owned(),
        delay => format!("after {}", duration_text(delay)),
    };
    format!("{when}, {notifier}: {everybody}")
}

async fn apply(file: &Path, client: &Client, output: &Output) -> Result<()> {
    let wanted: Told = read_yaml(file)?;
    let mut known = Known::read(client).await?;
    let rules = all(client).await?.rules;
    check(&wanted, &known)?;
    for (name, channel) in &wanted.notifiers {
        let (notifier, what) = apply_notifier(name, channel, &known, client).await?;
        let answer = api::CreateNotifierResponse {
            notifier: Some(notifier.clone()),
        };
        output.line(&answer, || format!("The notifier {name} {what}."))?;
        known.notifiers.retain(|one| one.id != notifier.id);
        known.notifiers.push(notifier);
    }
    for (name, users) in &wanted.groups {
        let (group, what) = apply_group(name, users, &known, client).await?;
        let answer = api::CreateNotificationGroupResponse {
            group: Some(group.clone()),
        };
        output.line(&answer, || format!("The group {name} {what}."))?;
        known.groups.retain(|one| one.id != group.id);
        known.groups.push(group);
    }
    for (name, rule) in &wanted.rules {
        let current = rules.iter().find(|one| one.name == *name);
        let (rule, what) = apply_rule(name, rule, current, &known, client).await?;
        let answer = api::CreateNotificationRuleResponse { rule: Some(rule) };
        output.line(&answer, || format!("The rule {name} {what}."))?;
    }
    if wanted == Told::default() {
        note("The file has no notifiers, no groups and no rules.");
    }
    Ok(())
}

/// What can be known to be wrong before anything changes.
fn check(wanted: &Told, known: &Known) -> Result<()> {
    for (name, channel) in &wanted.notifiers {
        let current = known.notifiers.iter().find(|one| one.name == *name);
        if current.is_some_and(|current| current.plugin != channel.plugin) {
            let why = "a notifier never changes its plugin; remove it first";
            return Err(Failure::new(format_args!("{name}: {why}")));
        }
    }
    let of = |name: &str, failure: Failure| Failure::new(format_args!("{name}: {failure}"));
    for (name, users) in &wanted.groups {
        known.user_ids(users).map_err(|failure| of(name, failure))?;
    }
    for (name, rule) in &wanted.rules {
        let steps = rule.steps.iter();
        let checked = steps.map(|step| {
            if !wanted.notifiers.contains_key(&step.through) {
                known.notifier_id(&step.through)?;
            }
            let groups = step.groups.iter();
            let old = groups.filter(|group| !wanted.groups.contains_key(*group));
            known.group_ids(&old.cloned().collect::<Vec<_>>())?;
            known.user_ids(&step.users).map(|_| ())
        });
        let checked: Result<()> = checked.collect();
        checked.map_err(|failure| of(name, failure))?;
    }
    Ok(())
}

async fn apply_notifier(
    name: &str,
    wanted: &Channel,
    known: &Known,
    client: &Client,
) -> Result<(Notifier, &'static str)> {
    let wrong = |error: Error| named(&format!("notifier {name}"), error, |_| None);
    let settings = to_fields(&wanted.settings);
    let secrets = wanted.secrets.iter().map(|(key, value)| SecretValue {
        key: key.clone(),
        value: Some(value.clone()),
    });
    let secrets: Vec<_> = secrets.collect();
    let current = known.notifiers.iter().find(|one| one.name == name);
    let Some(current) = current else {
        let request = api::CreateNotifierRequest {
            name: name.to_owned(),
            plugin: wanted.plugin.clone(),
            settings,
            secrets,
        };
        let answer = client.api().create_notifier(request).await;
        let answer = answer.map_err(wrong)?;
        return Ok((answer.notifier.unwrap_or_default(), "is created"));
    };
    if secrets.is_empty() && fields(&current.settings)? == wanted.settings {
        return Ok((current.clone(), "is already so"));
    }
    let request = api::UpdateNotifierRequest {
        id: current.id,
        revision: Some(current.revision),
        settings: Some(FieldValues { values: settings }),
        secrets,
        ..Default::default()
    };
    let answer = client.api().update_notifier(request).await;
    let answer = answer.map_err(wrong)?;
    Ok((answer.notifier.unwrap_or_default(), "is changed"))
}

async fn apply_group(
    name: &str,
    users: &[String],
    known: &Known,
    client: &Client,
) -> Result<(NotificationGroup, &'static str)> {
    let wrong = |error: Error| named(&format!("group {name}"), error, |_| None);
    let sorted = |ids: &[u64]| {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let accounts = known.user_ids(users)?;
    let Some(current) = known.groups.iter().find(|one| one.name == name) else {
        let name = name.to_owned();
        let request = api::CreateNotificationGroupRequest { name, accounts };
        let answer = client.api().create_notification_group(request).await;
        let answer = answer.map_err(wrong)?;
        return Ok((answer.group.unwrap_or_default(), "is created"));
    };
    if current.error.is_none() && sorted(&current.accounts) == sorted(&accounts) {
        return Ok((current.clone(), "is already so"));
    }
    let request = api::UpdateNotificationGroupRequest {
        id: current.id,
        revision: Some(current.revision),
        accounts: Some(NotificationGroupAccounts { ids: accounts }),
        ..Default::default()
    };
    let answer = client.api().update_notification_group(request).await;
    let answer = answer.map_err(wrong)?;
    Ok((answer.group.unwrap_or_default(), "is changed"))
}

async fn apply_rule(
    name: &str,
    wanted: &Rule,
    current: Option<&NotificationRule>,
    known: &Known,
    client: &Client,
) -> Result<(NotificationRule, &'static str)> {
    let wrong = |error: Error| named(&format!("rule {name}"), error, |_| None);
    let steps = wanted.steps.iter().map(|step| step.to_api(known));
    let steps = steps.collect::<Result<Vec<_>>>()?;
    let alarms = Some(wanted.alarms.to_api());
    let min_priority = wanted.min_priority().into();
    let Some(current) = current else {
        let request = api::CreateNotificationRuleRequest {
            name: name.to_owned(),
            enabled: wanted.enabled,
            alarms,
            min_priority,
            tells_return: wanted.tells_return,
            tells_acknowledgement: wanted.tells_acknowledgement,
            steps,
        };
        let answer = client.api().create_notification_rule(request).await;
        let answer = answer.map_err(wrong)?;
        return Ok((answer.rule.unwrap_or_default(), "is created"));
    };
    let is_same = current.error.is_none()
        && wanted
            .enabled
            .is_none_or(|enabled| enabled == current.enabled)
        && Alarms::of(&current.alarms.clone().unwrap_or_default()).same_as(&wanted.alarms)
        && current.min_priority == min_priority
        && current.tells_return == wanted.tells_return
        && current.tells_acknowledgement == wanted.tells_acknowledgement
        && same_steps(&current.steps, &steps);
    if is_same {
        return Ok((current.clone(), "is already so"));
    }
    let request = api::UpdateNotificationRuleRequest {
        id: current.id,
        revision: Some(current.revision),
        enabled: wanted.enabled,
        alarms,
        min_priority,
        tells_return: Some(wanted.tells_return),
        tells_acknowledgement: Some(wanted.tells_acknowledgement),
        steps: Some(NotificationSteps { steps }),
        ..Default::default()
    };
    let answer = client.api().update_notification_rule(request).await;
    let answer = answer.map_err(wrong)?;
    Ok((answer.rule.unwrap_or_default(), "is changed"))
}

async fn export(file: Option<&Path>, client: &Client, output: &Output) -> Result<()> {
    let known = Known::read(client).await?;
    let unreadable = |what: &str, name: &str, error: &str| {
        Failure::new(format_args!("the {what} {name} cannot be read: {error}"))
    };
    let mut told = Told::default();
    for notifier in &known.notifiers {
        let name = &notifier.name;
        if notifier.plugin.is_empty() {
            let why = "a later release stored it";
            return Err(unreadable("notifier", name, why));
        }
        if !notifier.secrets.is_empty() {
            let secrets = notifier.secrets.join(", ");
            note(format_args!(
                "The secrets of {name} are not in it: {secrets}."
            ));
        }
        let channel = Channel {
            plugin: notifier.plugin.clone(),
            settings: fields(&notifier.settings)?,
            secrets: BTreeMap::new(),
        };
        told.notifiers.insert(name.clone(), channel);
    }
    for group in &known.groups {
        if let Some(error) = &group.error {
            return Err(unreadable("group", &group.name, error));
        }
        let users = group.accounts.iter().map(|id| known.user(*id)).collect();
        told.groups.insert(group.name.clone(), users);
    }
    for rule in all(client).await?.rules {
        if let Some(error) = &rule.error {
            return Err(unreadable("rule", &rule.name, error));
        }
        told.rules
            .insert(rule.name.clone(), Rule::of(&rule, &known));
    }
    if let Some(file) = file {
        fs::write(file, serde_saphyr::to_string(&told)?)
            .map_err(|error| Failure::new(format_args!("{}: {error}", file.display())))?;
        note(format_args!("Written to {}.", file.display()));
        return Ok(());
    }
    if output.is_json() {
        return output.show(&told, String::new);
    }
    Output::raw(&serde_saphyr::to_string(&told)?)
}
