//! `integrations`: what connects variables to devices, or computes them.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use clap::Subcommand;
use cokuyo::api::form_field::Kind;
use cokuyo::api::{
    self, ConversionProfile, FieldValues, FormField, Integration, IntegrationPoint,
    IntegrationState, IntegrationStatus, ListIntegrationsRequest, ListIntegrationsResponse,
    ListPluginsRequest, MessageLevel, NewPoints, Plugin, PointAccess, PointDirection, SecretValue,
    WriteMode,
};
use cokuyo::{Client, Error, Target};
use serde::de::DeserializeOwned;

use crate::ask;
use crate::commands::definitions::{
    Definition, Definitions, Gateways, SERVER, Scalar, is_external, steps_of, to_fields,
};
use crate::commands::profiles;
use crate::error::{Failure, Result};
use crate::output::{Output, name_of, note, properties, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the integrations and how each one is.
    List,
    /// Show an integration, with its points, what fails and what happened to it.
    Show {
        /// Its name or its id.
        integration: String,
    },
    /// Show the plugins that integrations, profiles and notifiers can use, or the
    /// settings of one.
    Plugins {
        /// Its id, such as raspberry-pi-pins.
        plugin: Option<String>,
    },
    /// Create what a YAML file has and the tenant does not, and change the rest to
    /// be as it says. It removes nothing.
    ///
    /// They are done one by one, the profiles first, until one cannot be. One that is
    /// already so is not touched. A new External driver gets its token, which is shown
    /// once.
    Apply {
        /// The file, or - for the standard input.
        file: PathBuf,
    },
    /// Write integrations as YAML, with the profiles they use, as `apply` takes them.
    /// Their secrets are left out.
    Export {
        /// Their names or their ids. Without any, all the integrations and profiles.
        integrations: Vec<String>,
        /// The file to write, instead of showing it.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Give an integration another name.
    Rename {
        /// Its name or its id.
        integration: String,
        /// Its new name.
        name: String,
    },
    /// Start an integration.
    Enable {
        /// Its name or its id.
        integration: String,
    },
    /// Stop an integration. The variables it gives become bad.
    Disable {
        /// Its name or its id.
        integration: String,
    },
    /// Remove an integration. Its variables stay, with their history.
    Remove {
        /// Its name or its id.
        integration: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
    /// Make a transform forget what it remembers, such as the total of a totalizer.
    ResetMemory {
        /// Its name or its id.
        integration: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
    /// Give an External driver a new token, and show it once. The one it had stops
    /// working at once.
    CreateToken {
        /// Its name or its id.
        integration: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
    /// Revoke the token of an External driver: its program is disconnected at once.
    RevokeToken {
        /// Its name or its id.
        integration: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Show { integration } => show(&integration, client, output).await,
        Command::Plugins { plugin } => plugins(plugin, client, output).await,
        Command::Apply { file } => apply(&file, client, output).await,
        Command::Export { integrations, file } => {
            export(&integrations, file.as_deref(), client, output).await
        }
        Command::Rename { integration, name } => {
            let change = api::UpdateIntegrationRequest {
                name: Some(name),
                ..Default::default()
            };
            update(&integration, change, "Renamed.", client, output).await
        }
        Command::Enable { integration } => {
            let change = api::UpdateIntegrationRequest {
                enabled: Some(true),
                ..Default::default()
            };
            update(&integration, change, "It is enabled.", client, output).await
        }
        Command::Disable { integration } => {
            let change = api::UpdateIntegrationRequest {
                enabled: Some(false),
                ..Default::default()
            };
            update(&integration, change, "It is disabled.", client, output).await
        }
        Command::Remove { integration, yes } => {
            let found = find(client, &integration).await?;
            let name = found.name;
            ask::before_removing(&format!("Remove the integration {name}?"), yes)?;
            let request = api::DeleteIntegrationRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_integration(request).await?;
            output.show(&answer, || format!("The integration {name} is removed."))
        }
        Command::ResetMemory { integration, yes } => {
            let Integration { id, name, .. } = find(client, &integration).await?;
            let question = format!("Make {name} forget all that it remembers?");
            ask::before_removing(&question, yes)?;
            let request = api::ResetIntegrationMemoryRequest { id };
            let answer = client.api().reset_integration_memory(request).await?;
            output.show(&answer, || format!("{name} starts again."))
        }
        Command::CreateToken { integration, yes } => {
            let found = find(client, &integration).await?;
            let name = found.name;
            if found.token_created_us.is_some() {
                let question = format!("The token that {name} has stops working. Go on?");
                ask::before_removing(&question, yes)?;
            }
            let request = api::CreateIntegrationTokenRequest { id: found.id };
            let answer = client.api().create_integration_token(request).await?;
            if !output.is_json() {
                note(format_args!(
                    "This token of {name} is not shown again. Its program logs in with it."
                ));
            }
            output.show(&answer, || answer.token.clone())
        }
        Command::RevokeToken { integration, yes } => {
            let Integration { id, name, .. } = find(client, &integration).await?;
            let question = format!("Revoke the token of {name}? Its program is disconnected.");
            ask::before_removing(&question, yes)?;
            let request = api::DeleteIntegrationTokenRequest { id };
            let answer = client.api().delete_integration_token(request).await?;
            output.show(&answer, || format!("The token of {name} is revoked."))
        }
    }
}

async fn all(client: &Client) -> Result<ListIntegrationsResponse> {
    let mut pages = client.api().pages(ListIntegrationsRequest::default());
    let mut all = ListIntegrationsResponse::default();
    while let Some(page) = pages.next().await? {
        all.integrations.extend(page.integrations);
    }
    Ok(all)
}

/// An integration, by its name or its id, without its points.
pub(crate) async fn find(client: &Client, name: &str) -> Result<Integration> {
    find_in(&all(client).await?.integrations, name).cloned()
}

fn find_in<'a>(all: &'a [Integration], name: &str) -> Result<&'a Integration> {
    let has_id = |one: &&Integration| name.parse() == Ok(one.id);
    let named = all.iter().find(|one| one.name == name);
    let found = named.or_else(|| all.iter().find(has_id));
    found.ok_or_else(|| Failure::new(format_args!("there is no integration {name}")))
}

/// An integration with everything.
async fn whole(client: &Client, id: u64) -> Result<Integration> {
    let request = api::GetIntegrationRequest { id };
    let answer = client.api().get_integration(request).await?;
    Ok(answer.integration.unwrap_or_default())
}

async fn update(
    name: &str,
    change: api::UpdateIntegrationRequest,
    done: &str,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let id = find(client, name).await?.id;
    let request = api::UpdateIntegrationRequest { id, ..change };
    let answer = client.api().update_integration(request).await?;
    output.show(&answer, || done.to_owned())
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    let gateways = gateways_of(&answer.integrations, client, output).await?;
    output.show(&answer, || {
        let rows = answer.integrations.iter().map(|one| {
            let status = one.status.clone().unwrap_or_default();
            [
                one.id.to_string(),
                one.name.clone(),
                one.plugin.clone(),
                runs_on(one, &gateways),
                one.point_count.to_string(),
                state(&status),
                status.error.unwrap_or_default(),
            ]
        });
        let header = [
            "ID", "NAME", "PLUGIN", "RUNS ON", "POINTS", "STATE", "ERROR",
        ];
        table(header, rows, "There are no integrations.")
    })
}

/// The gateways of these integrations, if there is any and somebody reads their names.
async fn gateways_of(some: &[Integration], client: &Client, output: &Output) -> Result<Gateways> {
    let are_needed = !output.is_json() && some.iter().any(|one| one.gateway.is_some());
    Gateways::for_these(client, are_needed).await
}

fn runs_on(integration: &Integration, gateways: &Gateways) -> String {
    match integration.gateway {
        Some(id) => gateways.name(id),
        None if is_external(integration) => String::new(),
        None => SERVER.to_owned(),
    }
}

fn state(status: &IntegrationStatus) -> String {
    let state = IntegrationState::try_from(status.state).unwrap_or_default();
    match state {
        IntegrationState::Unspecified => "?".to_owned(),
        state => name_of(state.as_str_name(), "INTEGRATION_STATE_"),
    }
}

async fn show(name: &str, client: &Client, output: &Output) -> Result<()> {
    let id = find(client, name).await?.id;
    let answer = api::GetIntegrationResponse {
        integration: Some(whole(client, id).await?),
    };
    let gateways = gateways_of(answer.integration.as_slice(), client, output).await?;
    let profiles = if output.is_json() {
        Vec::new()
    } else {
        profiles::all(client).await?.profiles
    };
    output.show(&answer, || {
        let integration = answer.integration.clone().unwrap_or_default();
        described(&integration, &profiles, &gateways)
    })
}

fn described(
    integration: &Integration,
    profiles: &[ConversionProfile],
    gateways: &Gateways,
) -> String {
    let status = integration.status.clone().unwrap_or_default();
    let pace = integration.pace.and_then(|pace| pace.max_per_second);
    let token = match integration.token_created_us {
        Some(created) => format!("created on {}", time(created)),
        None if is_external(integration) => "none".to_owned(),
        None => String::new(),
    };
    let about = properties([
        ("Name", integration.name.clone()),
        ("Id", integration.id.to_string()),
        ("Plugin", integration.plugin.clone()),
        ("Runs on", runs_on(integration, gateways)),
        ("Settings", Scalar::all_text(&integration.settings)),
        ("Secrets", integration.secrets.join(", ")),
        ("Token", token),
        (
            "Writes",
            pace.map_or_else(String::new, |most| format!("{most} per second at most")),
        ),
        (
            "State",
            format!("{} since {}", state(&status), time(status.since_us)),
        ),
        ("Error", status.error.clone().unwrap_or_default()),
    ]);
    let rows = integration
        .points
        .iter()
        .enumerate()
        .map(|(position, point)| {
            let mut failing = status.failing.iter();
            let failing = failing.find(|one| usize::try_from(one.position) == Ok(position));
            [
                if point.path.is_empty() {
                    "(its folder was removed)".to_owned()
                } else {
                    point.path.clone()
                },
                way(point),
                details(point, profiles),
                failing.map_or_else(String::new, |one| one.error.clone()),
            ]
        });
    let header = ["VARIABLE", "USE", "DETAILS", "ERROR"];
    let mut parts = vec![about, table(header, rows, "It has no points.")];
    if !status.messages.is_empty() {
        let rows = status.messages.iter().map(|message| {
            let level = MessageLevel::try_from(message.level).unwrap_or_default();
            [
                time(message.time_us),
                name_of(level.as_str_name(), "MESSAGE_LEVEL_"),
                message.text.clone(),
                message.times.to_string(),
            ]
        });
        parts.push(table(["LAST TIME", "LEVEL", "MESSAGE", "TIMES"], rows, ""));
    }
    parts.join("\n\n")
}

/// What an integration does with a variable.
fn way(point: &IntegrationPoint) -> String {
    let way = match (point.direction(), point.access()) {
        (PointDirection::FromDevice, _) => "from the device",
        (PointDirection::ToDevice, _) => "to the device",
        (PointDirection::Both, _) => "to the device and back",
        (PointDirection::Input, _) => "input",
        (PointDirection::Output, _) => "output",
        (_, PointAccess::Read) => "read",
        (_, PointAccess::ReadWrite) => "read and write",
        _ => "?",
    };
    way.to_owned()
}

fn details(point: &IntegrationPoint, profiles: &[ConversionProfile]) -> String {
    let columns = Scalar::all_text(&point.columns);
    let profile = point.conversion_profile.map(|id| {
        let profile = profiles.iter().find(|profile| profile.id == id);
        let name = profile.map_or_else(|| id.to_string(), |profile| profile.name.clone());
        format!("profile {name}")
    });
    let writes = match point.write_mode() {
        WriteMode::Latest => Some("only the latest write"),
        WriteMode::All => Some("every write"),
        _ => None,
    };
    let parts = [Some(columns), profile, writes.map(str::to_owned)];
    let parts = parts.into_iter().flatten().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

async fn plugins(id: Option<String>, client: &Client, output: &Output) -> Result<()> {
    let answer = client
        .api()
        .list_plugins(ListPluginsRequest::default())
        .await?;
    let kinds = [
        ("driver", &answer.drivers),
        ("transform", &answer.transforms),
        ("conversion", &answer.conversions),
        ("notifier", &answer.notifiers),
    ];
    let all = kinds
        .iter()
        .flat_map(|(kind, plugins)| plugins.iter().map(move |one| (*kind, one)));
    let Some(id) = id else {
        return output.show(&answer, || {
            let rows = all.map(|(kind, plugin)| {
                let why_not = plugin.unavailable.as_ref();
                let why_not = why_not.map(|why| format!(" (not here: {why})"));
                [
                    plugin.id.clone(),
                    kind.to_owned(),
                    format!("{}{}", plugin.description, why_not.unwrap_or_default()),
                ]
            });
            table(
                ["ID", "KIND", "WHAT IT DOES"],
                rows,
                "There are no plugins.",
            )
        });
    };
    let found = all.map(|(_, plugin)| plugin).find(|plugin| plugin.id == id);
    let plugin = found.ok_or_else(|| Failure::new(format_args!("there is no plugin {id}")))?;
    output.show(plugin, || form(plugin))
}

/// Everything that can be given to a plugin.
fn form(plugin: &Plugin) -> String {
    let settings = plugin.settings.iter().map(|field| ("setting", field));
    let columns = plugin.columns.iter().map(|field| ("column", field));
    let rows = settings.chain(columns).map(|(of, field)| {
        let default = field.default_value.as_ref().and_then(Scalar::of);
        let default = match default {
            Some(value) => value.to_string(),
            None if field.required => "(needed)".to_owned(),
            None => String::new(),
        };
        let help = if field.help.is_empty() {
            &field.label
        } else {
            &field.help
        };
        [
            of.to_owned(),
            field.key.clone(),
            values_of(field),
            default,
            help.clone(),
        ]
    });
    let header = ["", "KEY", "VALUES", "DEFAULT", "WHAT IT DOES"];
    let form = table(header, rows, "It has no settings.");
    format!("{}: {}\n\n{form}", plugin.name, plugin.description)
}

fn values_of(field: &FormField) -> String {
    match &field.kind {
        Some(Kind::Text(_)) => "text".to_owned(),
        Some(Kind::Number(number)) => {
            let kind = if number.whole {
                "whole number"
            } else {
                "number"
            };
            match (number.min, number.max) {
                (None, None) => kind.to_owned(),
                (Some(min), None) => format!("{kind} from {min}"),
                (None, Some(max)) => format!("{kind} up to {max}"),
                (Some(min), Some(max)) => format!("{kind} {min} to {max}"),
            }
        }
        Some(Kind::Toggle(_)) => "true, false".to_owned(),
        Some(Kind::Select(select)) => {
            let choices = select.choices.iter().map(|choice| choice.value.as_str());
            choices.collect::<Vec<_>>().join(", ")
        }
        Some(Kind::Secret(_)) => "secret".to_owned(),
        _ => "?".to_owned(),
    }
}

/// What a YAML file has, or the standard input when it is `-`.
pub(crate) fn read_yaml<T: DeserializeOwned>(file: &Path) -> Result<T> {
    let wrong = |error: String| Failure::new(format_args!("{}: {error}", file.display()));
    let yaml = if file == Path::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map(|_| text)
    } else {
        fs::read_to_string(file)
    };
    let yaml = yaml.map_err(|error| wrong(error.to_string()))?;
    serde_saphyr::from_str(&yaml).map_err(|error| wrong(error.to_string()))
}

async fn apply(file: &Path, client: &Client, output: &Output) -> Result<()> {
    let wanted: Definitions = read_yaml(file)?;

    let profiles = profiles::all(client).await?.profiles;
    let known = all(client).await?.integrations;
    let names_one = |one: &Definition| one.runs_on.as_ref().is_some_and(|name| name != SERVER);
    let are_needed = wanted.integrations.values().any(names_one);
    let gateways = Gateways::for_these(client, are_needed).await?;
    check(&wanted, &profiles, &known, &gateways)?;
    let profiles = apply_profiles(&wanted, profiles, client, output).await?;
    for (name, definition) in &wanted.integrations {
        let current = known.iter().find(|one| one.name == *name);
        let done = apply_one(name, definition, current, &profiles, &gateways, client).await;
        let (answer, what) = done.map_err(|failure| of(name, definition, failure))?;
        output.line(&answer, || match answer.token.as_str() {
            "" => format!("{name} {what}."),
            token => format!("{name} {what}. Its token, which is not shown again: {token}"),
        })?;
    }
    if wanted == Definitions::default() {
        note("The file has no integrations and no profiles.");
    }
    Ok(())
}

/// What can be known to be wrong before anything changes.
fn check(
    wanted: &Definitions,
    profiles: &[ConversionProfile],
    known: &[Integration],
    gateways: &Gateways,
) -> Result<()> {
    let is_there = |name: &str| {
        wanted.profiles.contains_key(name) || profiles.iter().any(|profile| profile.name == name)
    };
    for (name, definition) in &wanted.integrations {
        if let Some(profile) = definition.profiles().find(|profile| !is_there(profile)) {
            let why = format_args!("{name}: there is no profile {profile}");
            return Err(Failure::new(why));
        }
        if let Some(place) = &definition.runs_on {
            let found = gateways.id(place);
            found.map_err(|failure| Failure::new(format_args!("{name}: {failure}")))?;
        }
        let current = known.iter().find(|one| one.name == *name);
        if let Some(current) = current
            && current.plugin != definition.plugin
        {
            let why = "an integration never changes its plugin; remove it first";
            return Err(Failure::new(format_args!("{name}: {why}")));
        }
    }
    Ok(())
}

/// Gives the id of every profile, by its name.
async fn apply_profiles(
    wanted: &Definitions,
    known: Vec<ConversionProfile>,
    client: &Client,
    output: &Output,
) -> Result<HashMap<String, u64>> {
    let wrong = |name: &str, error: Error| named(&format!("profile {name}"), error, |_| None);
    let mut ids: HashMap<_, _> = known
        .iter()
        .map(|profile| (profile.name.clone(), profile.id))
        .collect();
    for (name, steps) in &wanted.profiles {
        let new = steps.iter().map(|step| step.to_api()).collect();
        let current = known.iter().find(|profile| profile.name == *name);
        let (profile, what) = match current {
            Some(current) if current.error.is_none() && steps_of(current)? == *steps => {
                (Some(current.clone()), "is already so")
            }
            Some(current) => {
                let request = api::UpdateProfileRequest {
                    id: current.id,
                    revision: Some(current.revision),
                    steps: Some(api::ConversionSteps { steps: new }),
                    ..Default::default()
                };
                let answer = client.api().update_profile(request).await;
                let answer = answer.map_err(|error| wrong(name, error))?;
                (answer.profile, "is changed")
            }
            None => {
                let request = api::CreateProfileRequest {
                    name: name.clone(),
                    steps: new,
                };
                let answer = client.api().create_profile(request).await;
                let answer = answer.map_err(|error| wrong(name, error))?;
                (answer.profile, "is created")
            }
        };
        let answer = api::CreateProfileResponse { profile };
        if let Some(profile) = &answer.profile {
            ids.insert(name.clone(), profile.id);
        }
        output.line(&answer, || format!("The profile {name} {what}."))?;
    }
    Ok(ids)
}

async fn apply_one(
    name: &str,
    wanted: &Definition,
    current: Option<&Integration>,
    profiles: &HashMap<String, u64>,
    gateways: &Gateways,
    client: &Client,
) -> Result<(api::CreateIntegrationResponse, &'static str)> {
    let points = wanted.to_points(profiles)?;
    let secrets = wanted.secrets.iter().map(|(key, value)| SecretValue {
        key: key.clone(),
        value: Some(value.clone()),
    });
    let secrets: Vec<_> = secrets.collect();
    let settings = to_fields(&wanted.settings);
    let place = wanted.runs_on.as_deref().map(|name| gateways.id(name));
    let place = place.transpose()?;
    let Some(current) = current else {
        let request = api::CreateIntegrationRequest {
            name: name.to_owned(),
            plugin: wanted.plugin.clone(),
            enabled: wanted.enabled,
            settings,
            secrets,
            pace: Some(wanted.pace.to_api()),
            points,
            gateway: place,
        };
        let answer = client.api().create_integration(request).await?;
        return Ok((answer, "is created"));
    };
    let current = whole(client, current.id).await?;
    let now = Definition::of(&current, &profiles_by_id(profiles), gateways)?;
    let place = place.filter(|place| *place != current.gateway.unwrap_or_default());
    let same = Definition {
        enabled: wanted.enabled.or(now.enabled),
        // `place` says it.
        runs_on: now.runs_on.clone(),
        ..wanted.clone()
    };
    let (integration, what) = if now == same && place.is_none() {
        (Some(current), "is already so")
    } else {
        let request = api::UpdateIntegrationRequest {
            id: current.id,
            revision: Some(current.revision),
            enabled: wanted.enabled,
            settings: Some(FieldValues { values: settings }),
            secrets,
            pace: (now.pace != wanted.pace).then(|| wanted.pace.to_api()),
            points: Some(NewPoints { points }),
            gateway: place,
            ..Default::default()
        };
        let answer = client.api().update_integration(request).await?;
        (answer.integration, "is changed")
    };
    let answer = api::CreateIntegrationResponse {
        integration,
        ..Default::default()
    };
    Ok((answer, what))
}

fn profiles_by_id(ids: &HashMap<String, u64>) -> Vec<ConversionProfile> {
    let profiles = ids.iter().map(|(name, id)| ConversionProfile {
        id: *id,
        name: name.clone(),
        ..Default::default()
    });
    profiles.collect()
}

/// Says which integration it is about, and which points are wrong.
fn of(name: &str, definition: &Definition, failure: Failure) -> Failure {
    match failure {
        Failure::Sdk(error) => named(name, error, |position| {
            let point = definition.points.get(position);
            point.map(|point| point.variable.clone())
        }),
        failure => Failure::new(format_args!("{name}: {failure}")),
    }
}

/// `item` names what is at a position, and otherwise it is said by its number.
pub(crate) fn named(what: &str, error: Error, item: impl Fn(usize) -> Option<String>) -> Failure {
    let error = match error {
        Error::Server(mut error) => {
            for (position, wrong) in &mut error.items {
                let at = usize::try_from(*position).unwrap_or(usize::MAX);
                let name = item(at).unwrap_or_else(|| format!("step {}", at.saturating_add(1)));
                if let Some(Target::Field(field)) = &wrong.target {
                    wrong.message = format!("{field}: {}", wrong.message);
                }
                wrong.target = Some(Target::Path(name));
            }
            Error::Server(error)
        }
        error => error,
    };
    Failure::new(format_args!("{what}: {}", Failure::from(error)))
}

async fn export(
    names: &[String],
    file: Option<&Path>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let known = all(client).await?.integrations;
    let found = if names.is_empty() {
        known.iter().collect()
    } else {
        let found = names.iter().map(|name| find_in(&known, name));
        found.collect::<Result<Vec<_>>>()?
    };
    let mut integrations = Vec::with_capacity(found.len());
    for one in found {
        integrations.push(whole(client, one.id).await?);
    }
    let profiles = profiles::all(client).await?.profiles;
    let are_needed = integrations.iter().any(|one| one.gateway.is_some());
    let gateways = Gateways::for_these(client, are_needed).await?;
    let mut all = Definitions::default();
    for integration in &integrations {
        let definition = Definition::of(integration, &profiles, &gateways)?;
        if !integration.secrets.is_empty() {
            note(format_args!(
                "The secrets of {} are not in it: {}.",
                integration.name,
                integration.secrets.join(", ")
            ));
        }
        all.integrations
            .insert(integration.name.clone(), definition);
    }
    let used: HashSet<_> = all
        .integrations
        .values()
        .flat_map(Definition::profiles)
        .collect();
    let mut wanted = Vec::new();
    for profile in &profiles {
        if !names.is_empty() && !used.contains(profile.name.as_str()) {
            continue;
        }
        if let Some(error) = &profile.error {
            let why = format_args!("the profile {} cannot be read: {error}", profile.name);
            return Err(Failure::new(why));
        }
        wanted.push((profile.name.clone(), steps_of(profile)?));
    }
    all.profiles = wanted.into_iter().collect();
    if let Some(file) = file {
        fs::write(file, serde_saphyr::to_string(&all)?)
            .map_err(|error| Failure::new(format_args!("{}: {error}", file.display())))?;
        note(format_args!("Written to {}.", file.display()));
        return Ok(());
    }
    if output.is_json() {
        return output.show(&all, String::new);
    }
    Output::raw(&serde_saphyr::to_string(&all)?)
}
