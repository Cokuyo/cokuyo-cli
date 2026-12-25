//! The YAML file that defines who is told of the alarms.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use cokuyo::api::{
    AlarmPriority, AlarmSelection, FolderRef, NotificationRule, NotificationStep, SelectedAlarms,
    SelectedItem, VariableRef, folder_ref, variable_ref,
};
use jiff::SignedDuration;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::commands::definitions::Fields;
use crate::commands::values::read_duration;
use crate::error::Result;

/// Everything that a file has, each thing by its name.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Told {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) notifiers: BTreeMap<String, Channel>,
    /// The emails of the users of each group.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) groups: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) rules: BTreeMap<String, Rule>,
}

/// A notifier.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Channel {
    pub(crate) plugin: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) settings: Fields,
    /// Those to store. The server never gives them back.
    #[serde(default, skip_serializing)]
    pub(crate) secrets: BTreeMap<String, String>,
}

/// A rule.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    /// Left out, it stays as it is, and a new one is in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enabled: Option<bool>,
    pub(crate) alarms: Alarms,
    /// Left out, all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_priority: Option<Priority>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) tells_return: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) tells_acknowledgement: bool,
    pub(crate) steps: Vec<Step>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives it so")]
fn is_false(toggle: &bool) -> bool {
    !toggle
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Priority {
    Low,
    Medium,
    High,
    Critical,
}

/// The alarms of a rule: `all`, or those of some folders and variables.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Alarms {
    All(All),
    Of(Places),
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum All {
    All,
}

/// Their paths.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Places {
    /// With everything inside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folders: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    variables: Vec<String>,
}

/// A step of a rule.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Step {
    /// How long after the alarm became active. Left out, at once.
    #[serde(default, skip_serializing_if = "Delay::is_none")]
    after: Delay,
    /// The name of the notifier.
    pub(crate) through: String,
    /// Their emails.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) users: Vec<String>,
    /// Their names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    addresses: Vec<String>,
}

/// In milliseconds, and in the file as `1h 30m`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Delay(u64);

impl Delay {
    fn is_none(&self) -> bool {
        self.0 == 0
    }
}

impl Serialize for Delay {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        to.serialize_str(&duration_text(self.0))
    }
}

impl<'de> Deserialize<'de> for Delay {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        let delay: Duration = read_duration(&text).map_err(de::Error::custom)?;
        let millis = u64::try_from(delay.as_millis()).map_err(de::Error::custom)?;
        Ok(Self(millis))
    }
}

pub(crate) fn duration_text(millis: u64) -> String {
    let millis = i64::try_from(millis).unwrap_or(i64::MAX);
    format!("{:#}", SignedDuration::from_millis(millis))
}

/// The names of what a rule has by its id.
pub(crate) trait Names {
    fn notifier(&self, id: u64) -> String;
    fn group(&self, id: u64) -> String;
    fn user(&self, id: u64) -> String;
    fn notifier_id(&self, name: &str) -> Result<u64>;
    fn group_ids(&self, names: &[String]) -> Result<Vec<u64>>;
    fn user_ids(&self, names: &[String]) -> Result<Vec<u64>>;
}

impl Rule {
    /// What a rule has now.
    pub(crate) fn of(rule: &NotificationRule, names: &impl Names) -> Self {
        let steps = rule.steps.iter().map(|step| Step {
            after: Delay(step.delay_ms),
            through: names.notifier(step.notifier),
            users: step.accounts.iter().map(|id| names.user(*id)).collect(),
            groups: step.groups.iter().map(|id| names.group(*id)).collect(),
            addresses: step.addresses.clone(),
        });
        Self {
            enabled: Some(rule.enabled),
            alarms: Alarms::of(&rule.alarms.clone().unwrap_or_default()),
            min_priority: match rule.min_priority() {
                AlarmPriority::Medium => Some(Priority::Medium),
                AlarmPriority::High => Some(Priority::High),
                AlarmPriority::Critical => Some(Priority::Critical),
                _ => None,
            },
            tells_return: rule.tells_return,
            tells_acknowledgement: rule.tells_acknowledgement,
            steps: steps.collect(),
        }
    }

    pub(crate) fn min_priority(&self) -> AlarmPriority {
        match self.min_priority {
            None | Some(Priority::Low) => AlarmPriority::Low,
            Some(Priority::Medium) => AlarmPriority::Medium,
            Some(Priority::High) => AlarmPriority::High,
            Some(Priority::Critical) => AlarmPriority::Critical,
        }
    }
}

impl Alarms {
    pub(crate) fn of(alarms: &SelectedAlarms) -> Self {
        if alarms.everything {
            return Self::All(All::All);
        }
        let paths = |items: &[SelectedItem]| items.iter().map(|item| item.path.clone()).collect();
        Self::Of(Places {
            folders: paths(&alarms.folders),
            variables: paths(&alarms.variables),
        })
    }

    pub(crate) fn to_api(&self) -> AlarmSelection {
        let Self::Of(places) = self else {
            return AlarmSelection {
                everything: true,
                ..Default::default()
            };
        };
        let folders = places.folders.iter().map(|path| FolderRef {
            folder: Some(folder_ref::Folder::Path(path.clone())),
        });
        let variables = places.variables.iter().map(|path| VariableRef {
            variable: Some(variable_ref::Variable::Path(path.clone())),
        });
        AlarmSelection {
            everything: false,
            folders: folders.collect(),
            variables: variables.collect(),
        }
    }

    /// Whether they are the same, in any order.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::All(_), Self::All(_)) => true,
            (Self::Of(one), Self::Of(other)) => {
                same(&one.folders, &other.folders) && same(&one.variables, &other.variables)
            }
            _ => false,
        }
    }
}

fn same<T: Ord>(one: &[T], other: &[T]) -> bool {
    one.iter().collect::<BTreeSet<_>>() == other.iter().collect()
}

impl Step {
    pub(crate) fn to_api(&self, names: &impl Names) -> Result<NotificationStep> {
        Ok(NotificationStep {
            delay_ms: self.after.0,
            notifier: names.notifier_id(&self.through)?,
            accounts: names.user_ids(&self.users)?,
            groups: names.group_ids(&self.groups)?,
            addresses: self.addresses.clone(),
        })
    }
}

/// Whether they tell the same, whatever the order inside each one is.
pub(crate) fn same_steps(some: &[NotificationStep], others: &[NotificationStep]) -> bool {
    some.len() == others.len()
        && some.iter().zip(others).all(|(one, other)| {
            one.delay_ms == other.delay_ms
                && one.notifier == other.notifier
                && same(&one.accounts, &other.accounts)
                && same(&one.groups, &other.groups)
                && same(&one.addresses, &other.addresses)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(yaml: &str) -> std::result::Result<Told, String> {
        serde_saphyr::from_str(yaml).map_err(|error| error.to_string())
    }

    #[test]
    fn a_file_is_written_as_it_is_read() {
        let yaml = "\
notifiers:
  Plant mail:
    plugin: email
    settings: {server: mail.example.com, port: 587}
    secrets: {password: 1234}
groups:
  Night: [ana@example.com]
rules:
  Everything:
    alarms: all
    steps: [{through: Plant mail, addresses: [boss@example.com]}]
  Ovens:
    enabled: false
    alarms: {folders: [/north], variables: [/hall/door]}
    min_priority: high
    tells_return: true
    steps:
      - {through: Plant mail, groups: [Night]}
      - {after: 1h 30m, through: Plant mail, users: [luis@example.com]}
";
        let mut told = read(yaml).expect("read");
        assert_eq!(told.rules["Ovens"].steps[1].after, Delay(5_400_000));
        assert_eq!(told.rules["Everything"].alarms, Alarms::All(All::All));
        let written = serde_saphyr::to_string(&told).expect("written");
        assert!(!written.contains("1234"), "{written}");
        let mail = told.notifiers.get_mut("Plant mail").expect("it is there");
        mail.secrets.clear();
        assert_eq!(read(&written).expect("read"), told, "{written}");
    }

    #[test]
    fn what_is_not_understood_is_said() {
        for wrong in [
            "rule: {}",
            "rules: {A: {steps: []}}",
            "rules: {A: {alarms: some, steps: []}}",
            "rules: {A: {alarms: {folder: [/a]}, steps: []}}",
            "rules: {A: {alarms: all, min_priority: urgent, steps: []}}",
            "rules: {A: {alarms: all, steps: [{after: 5, through: x}]}}",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }
}
