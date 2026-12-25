//! The YAML file that defines integrations and conversion profiles.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use cokuyo::Client;
use cokuyo::api::field_value::Value;
use cokuyo::api::{
    ConversionProfile, ConversionStep, FieldValue, Gateway, Integration, IntegrationPoint,
    NewPoint, PointAccess, VariableRef, WriteMode, WritePace, variable_ref,
};
use serde::{Deserialize, Serialize, Serializer};

use crate::commands::gateways;
use crate::error::{Failure, Result};

/// Where an integration runs when it is not in a gateway.
pub(crate) const SERVER: &str = "server";

/// How long a write waits for its turn when nobody says it, as the server has it.
const USUAL_EXPIRY_MS: u32 = 5_000;

/// Everything that a file has.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definitions {
    /// The steps of each profile, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) profiles: BTreeMap<String, Vec<Step>>,
    /// Each integration, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) integrations: BTreeMap<String, Definition>,
}

/// A step of a conversion profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Step {
    plugin: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settings: Fields,
}

/// An integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    pub(crate) plugin: String,
    /// Left out, it stays as it is, and a new one runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enabled: Option<bool>,
    /// The name of a plant gateway, or [`SERVER`]. Left out, it stays where it is, and a
    /// new one runs in the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) runs_on: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) settings: Fields,
    /// Those to store. The server never gives them back.
    #[serde(default, skip_serializing)]
    pub(crate) secrets: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Pace::is_usual")]
    pub(crate) pace: Pace,
    #[serde(default)]
    pub(crate) points: Vec<Point>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Pace {
    #[serde(skip_serializing_if = "Option::is_none")]
    max_per_second: Option<f64>,
    expiry_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Point {
    /// Its path or, in an External driver, also a pattern.
    pub(crate) variable: String,
    /// Only of an External driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access: Option<Access>,
    /// The name of its conversion profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writes: Option<Writes>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    columns: Fields,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Access {
    Read,
    ReadWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Writes {
    Latest,
    All,
}

pub(crate) type Fields = BTreeMap<String, Scalar>;

/// The value of a setting or a column.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub(crate) enum Scalar {
    Toggle(bool),
    Number(f64),
    Text(String),
}

impl Serialize for Scalar {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Toggle(toggle) => to.serialize_bool(*toggle),
            #[expect(clippy::cast_possible_truncation, reason = "it is whole and fits")]
            Self::Number(number) if number.fract() == 0.0 && number.abs() < 1e15 => {
                to.serialize_i64(*number as i64)
            }
            Self::Number(number) => to.serialize_f64(*number),
            Self::Text(text) => to.serialize_str(text),
        }
    }
}

impl fmt::Display for Scalar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toggle(toggle) => toggle.fmt(formatter),
            Self::Number(number) => number.fmt(formatter),
            Self::Text(text) => text.fmt(formatter),
        }
    }
}

impl Scalar {
    /// `None` for a kind that this command does not know.
    pub(crate) fn of(field: &FieldValue) -> Option<Self> {
        match field.value.clone()? {
            Value::Toggle(toggle) => Some(Self::Toggle(toggle)),
            Value::Number(number) => Some(Self::Number(number)),
            Value::Text(text) => Some(Self::Text(text)),
            _ => None,
        }
    }

    /// Some fields in one line, as `pin 17, pull up`.
    pub(crate) fn all_text(given: &[FieldValue]) -> String {
        let all = given.iter().map(|field| {
            let value = Self::of(field).map_or_else(|| "?".to_owned(), |value| value.to_string());
            format!("{} {value}", field.key)
        });
        all.collect::<Vec<_>>().join(", ")
    }
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            max_per_second: None,
            expiry_ms: USUAL_EXPIRY_MS,
        }
    }
}

impl Pace {
    fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn to_api(self) -> WritePace {
        WritePace {
            max_per_second: self.max_per_second,
            expiry_ms: self.expiry_ms,
        }
    }
}

pub(crate) fn fields(given: &[FieldValue]) -> Result<Fields> {
    let given = given.iter().map(|field| {
        let value = Scalar::of(field).ok_or_else(|| {
            let why = "has a value of a later release; update this command";
            Failure::new(format_args!("{} {why}", field.key))
        });
        Ok((field.key.clone(), value?))
    });
    given.collect()
}

pub(crate) fn to_fields(fields: &Fields) -> Vec<FieldValue> {
    let fields = fields.iter().map(|(key, value)| FieldValue {
        key: key.clone(),
        value: Some(match value.clone() {
            Scalar::Toggle(toggle) => Value::Toggle(toggle),
            Scalar::Number(number) => Value::Number(number),
            Scalar::Text(text) => Value::Text(text),
        }),
    });
    fields.collect()
}

pub(crate) fn steps_of(profile: &ConversionProfile) -> Result<Vec<Step>> {
    let steps = profile.steps.iter().map(|step| {
        Ok(Step {
            plugin: step.plugin.clone(),
            settings: fields(&step.settings)?,
        })
    });
    steps.collect()
}

impl Step {
    pub(crate) fn to_api(&self) -> ConversionStep {
        ConversionStep {
            plugin: self.plugin.clone(),
            settings: to_fields(&self.settings),
        }
    }
}

/// The plant gateways, to put integrations in them.
pub(crate) struct Gateways(Vec<Gateway>);

impl Gateways {
    /// They are asked only if some integration needs them, since not everybody may see
    /// them.
    pub(crate) async fn for_these(client: &Client, are_needed: bool) -> Result<Self> {
        Ok(Self(if are_needed {
            gateways::all(client).await?.gateways
        } else {
            Vec::new()
        }))
    }

    /// The name of one or, when it cannot be seen or means the server, its id.
    pub(crate) fn name(&self, id: u64) -> String {
        let found = self.0.iter().find(|one| one.id == id);
        let name = found.map(|one| &one.name).filter(|name| *name != SERVER);
        name.map_or_else(|| id.to_string(), Clone::clone)
    }

    /// The id of what `runs_on` says, which is 0 for the server.
    pub(crate) fn id(&self, name: &str) -> Result<u64> {
        if name == SERVER {
            return Ok(0);
        }
        let found = self.0.iter().find(|one| one.name == name);
        let id = found.map(|one| one.id).or_else(|| name.parse().ok());
        id.ok_or_else(|| Failure::new(format_args!("there is no gateway {name}")))
    }
}

impl Definition {
    /// What an integration has now.
    pub(crate) fn of(
        integration: &Integration,
        profiles: &[ConversionProfile],
        gateways: &Gateways,
    ) -> Result<Self> {
        let name = &integration.name;
        if integration.plugin.is_empty() {
            let why = format_args!("{name} was stored by a later release and cannot be read");
            return Err(Failure::new(why));
        }
        let pace = integration.pace.unwrap_or_default();
        let is_external = is_external(integration);
        let points = integration.points.iter();
        let points = points.map(|point| Point::of(name, point, is_external, profiles));
        Ok(Self {
            plugin: integration.plugin.clone(),
            enabled: Some(integration.enabled),
            runs_on: integration.gateway.map(|id| gateways.name(id)),
            settings: fields(&integration.settings)?,
            secrets: BTreeMap::new(),
            pace: Pace {
                max_per_second: pace.max_per_second,
                expiry_ms: match pace.expiry_ms {
                    0 => USUAL_EXPIRY_MS,
                    expiry_ms => expiry_ms,
                },
            },
            points: points.collect::<Result<_>>()?,
        })
    }

    pub(crate) fn profiles(&self) -> impl Iterator<Item = &str> {
        self.points
            .iter()
            .filter_map(|point| point.profile.as_deref())
    }

    /// Its table, with the ids of the profiles.
    pub(crate) fn to_points(&self, profiles: &HashMap<String, u64>) -> Result<Vec<NewPoint>> {
        let points = self.points.iter().map(|point| {
            let profile = point.profile.as_ref().map(|name| {
                let id = profiles.get(name).copied();
                id.ok_or_else(|| Failure::new(format_args!("there is no profile {name}")))
            });
            Ok(NewPoint {
                variable: Some(VariableRef {
                    variable: Some(variable_ref::Variable::Path(point.variable.clone())),
                }),
                conversion_profile: profile.transpose()?,
                write_mode: match point.writes {
                    None => WriteMode::Unspecified,
                    Some(Writes::Latest) => WriteMode::Latest,
                    Some(Writes::All) => WriteMode::All,
                }
                .into(),
                columns: to_fields(&point.columns),
                access: match point.access {
                    None => PointAccess::Unspecified,
                    Some(Access::Read) => PointAccess::Read,
                    Some(Access::ReadWrite) => PointAccess::ReadWrite,
                }
                .into(),
            })
        });
        points.collect()
    }
}

/// Whether its code runs outside Cokuyo.
pub(crate) fn is_external(integration: &Integration) -> bool {
    integration.plugin == "external"
}

impl Point {
    fn of(
        integration: &str,
        point: &IntegrationPoint,
        is_external: bool,
        profiles: &[ConversionProfile],
    ) -> Result<Self> {
        let profile = point.conversion_profile.map(|id| {
            let found = profiles.iter().find(|profile| profile.id == id);
            let why = "changed at the same time; try again";
            found.ok_or_else(|| Failure::new(format_args!("{integration} {why}")))
        });
        let access = match point.access() {
            PointAccess::ReadWrite => Access::ReadWrite,
            _ => Access::Read,
        };
        Ok(Self {
            variable: point.path.clone(),
            // The plugin says that of the others.
            access: is_external.then_some(access),
            profile: profile.transpose()?.map(|profile| profile.name.clone()),
            writes: match point.write_mode() {
                WriteMode::Latest => Some(Writes::Latest),
                WriteMode::All => Some(Writes::All),
                _ => None,
            },
            columns: fields(&point.columns)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(yaml: &str) -> std::result::Result<Definitions, String> {
        serde_saphyr::from_str(yaml).map_err(|error| error.to_string())
    }

    #[test]
    fn a_file_is_written_as_it_is_read() {
        let yaml = "\
profiles:
  4-20 mA:
    - {plugin: linear-scale, settings: {raw_min: 4, raw_max: 20.5}}
integrations:
  'Pins: hall 2':
    plugin: raspberry-pi-pins
    enabled: false
    runs_on: north
    settings: {numbering: '17', invert: true}
    pace: {max_per_second: 5}
    points:
      - {variable: /hall/lamp, writes: latest, profile: 4-20 mA, columns: {pin: 17}}
  Oven:
    plugin: external
    points:
      - {variable: /oven/**, access: read-write}
      - {variable: /north/order, access: read}
";
        let definitions = read(yaml).expect("read");
        let pins = &definitions.integrations["Pins: hall 2"];
        assert_eq!(pins.pace.expiry_ms, USUAL_EXPIRY_MS);
        assert_eq!(pins.runs_on.as_deref(), Some("north"));
        assert_eq!(pins.settings["numbering"], Scalar::Text("17".to_owned()));
        assert_eq!(pins.points[0].columns["pin"], Scalar::Number(17.0));
        let written = serde_saphyr::to_string(&definitions).expect("written");
        assert_eq!(read(&written).expect("read"), definitions, "{written}");
        assert!(written.contains("pin: 17\n"), "{written}");
    }

    #[test]
    fn a_secret_is_read_and_never_written() {
        let yaml = "integrations: {Oven: {plugin: x, secrets: {password: 1234}}}";
        let definitions = read(yaml).expect("read");
        assert_eq!(definitions.integrations["Oven"].secrets["password"], "1234");
        let written = serde_saphyr::to_string(&definitions).expect("written");
        assert!(!written.contains("1234"), "{written}");
    }

    #[test]
    fn what_is_not_understood_is_said() {
        for wrong in [
            "integration: {}",
            "integrations: {Oven: {plugin: x, point: []}}",
            "integrations: {Oven: {plugin: x}, Oven: {plugin: y}}",
            "integrations: {Oven: {plugin: x, points: [{variable: /a, access: write}]}}",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }
}
