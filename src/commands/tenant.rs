//! `tenant`: the settings of the whole tenant, and taking it from one server to another.

mod moving;

use std::path::PathBuf;

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    GetTenantSettingsRequest, TenantSettingChange, TenantSettingsGroup, UpdateTenantSettingsRequest,
};

use crate::error::{Failure, Result};
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the settings and change them.
    Settings {
        #[command(subcommand)]
        command: Option<Settings>,
    },
    /// Take everything that the server has away in one file: variables, history, views,
    /// integrations, users and gateways.
    Export {
        /// The file to write, such as plant.cokuyo.
        file: PathBuf,
        /// Read the password for the file from the standard input.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Put a file that was exported in the place of everything that the server has.
    ///
    /// The server makes a backup first, and starts again at the end.
    Import {
        /// The file to read.
        file: PathBuf,
        /// Read the password of the file from the standard input.
        #[arg(long)]
        password_stdin: bool,
        /// Do not ask for confirmation.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum Settings {
    /// Show every setting, with its value and what it does.
    List,
    /// Change settings of one group: all of them, or none.
    Set {
        /// A setting and its value, such as writes.per_second 20, and others after
        /// them.
        #[arg(required = true, num_args = 2.., value_names = ["SETTING", "VALUE"], allow_negative_numbers = true)]
        values: Vec<String>,
    },
    /// Give settings of one group their default again.
    Reset {
        /// The settings, such as writes.per_second.
        #[arg(required = true, value_name = "SETTING")]
        settings: Vec<String>,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    let command = match command {
        Command::Settings { command } => command,
        Command::Export {
            file,
            password_stdin,
        } => return moving::export(client, &file, password_stdin).await,
        Command::Import {
            file,
            password_stdin,
            yes,
        } => return moving::import(client, output, &file, password_stdin, yes).await,
    };
    match command.unwrap_or(Settings::List) {
        Settings::List => {
            let request = GetTenantSettingsRequest {};
            let answer = client.api().get_tenant_settings(request).await?;
            output.show(&answer, || show(&answer.groups))
        }
        Settings::Set { values } => {
            let (pairs, alone) = values.as_chunks::<2>();
            if let [alone] = alone {
                return Err(Failure::new(format_args!("{alone} has no value")));
            }
            let changes = pairs
                .iter()
                .map(|[setting, value]| (setting.as_str(), Some(value.clone())));
            change(changes, client, output).await
        }
        Settings::Reset { settings } => {
            let changes = settings.iter().map(|setting| (setting.as_str(), None));
            change(changes, client, output).await
        }
    }
}

async fn change(
    changes: impl Iterator<Item = (&str, Option<String>)>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let request = request(changes)?;
    let answer = client.api().update_tenant_settings(request).await?;
    output.show(&answer, || show(answer.group.as_slice()))
}

fn request<'a>(
    changes: impl Iterator<Item = (&'a str, Option<String>)>,
) -> Result<UpdateTenantSettingsRequest> {
    let mut request = UpdateTenantSettingsRequest::default();
    for (setting, value) in changes {
        let (group, key) = setting.split_once('.').ok_or_else(|| {
            Failure::new(format_args!(
                "{setting} is not a setting: they have a group, such as writes.per_second"
            ))
        })?;
        if request.changes.is_empty() {
            group.clone_into(&mut request.group);
        } else if request.group != group {
            return Err(Failure::new(format_args!(
                "{setting} is not of the group {}, and only one group is changed at a time",
                request.group
            )));
        }
        request.changes.push(TenantSettingChange {
            key: key.to_owned(),
            value,
        });
    }
    Ok(request)
}

fn show(groups: &[TenantSettingsGroup]) -> String {
    let settings = groups.iter().flat_map(|group| {
        let settings = group.settings.iter();
        settings.map(move |setting| (&group.name, setting))
    });
    let rows = settings.map(|(group, setting)| {
        let value = setting.value.clone().unwrap_or_default();
        let default = match &setting.default_value {
            Some(_) if !setting.changed => "(default)".to_owned(),
            Some(default) => default.clone(),
            None => String::new(),
        };
        let name = format!("{group}.{}", setting.key);
        [name, value, default, setting.description.clone()]
    });
    table(
        ["SETTING", "VALUE", "DEFAULT", "WHAT IT DOES"],
        rows,
        "There are no settings.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_of_one_group() {
        let one = ("writes.per_second", Some("20".to_owned()));
        let request_of = |changes: Vec<_>| request(changes.into_iter());
        let good = request_of(vec![one.clone(), ("writes.burst", None)]).expect("one group");
        assert_eq!((good.group.as_str(), good.changes.len()), ("writes", 2));
        assert!(request_of(vec![one, ("access.session_idle", None)]).is_err());
        assert!(request_of(vec![("writes", None)]).is_err());
    }
}
