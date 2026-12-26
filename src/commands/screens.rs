//! `screens`: the browsers of a control room, which stay on without a person logged in.

use std::time::Duration;

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    ListScreensRequest, ListScreensResponse, RegisterScreenRequest, RevokeScreenRequest, Screen,
    UpdateScreenRequest,
};

use crate::ask;
use crate::commands::accounts::new_roles;
use crate::commands::roles;
use crate::commands::told::duration_text;
use crate::commands::values::read_duration;
use crate::error::{Failure, Result};
use crate::output::{Output, table};

/// What says that the time of a screen is the one of the settings.
const SETTINGS: &str = "settings";

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the control room screens.
    List,
    /// Register the browser that shows a code. It opens it at /screen, or from the page to
    /// log in.
    Register {
        /// The code that it shows.
        code: String,
        /// Its name, such as "Control room 1".
        #[arg(long)]
        name: String,
        /// A role, which says what it shows to anyone. It only views. It may be given many
        /// times.
        #[arg(long = "role", required = true, value_name = "ROLE")]
        roles: Vec<String>,
        /// How long it goes on with its operator while nobody touches it, such as 10m. It is
        /// `access.screen_idle` of the settings if it is not given.
        #[arg(long, value_name = "TIME", value_parser = read_duration)]
        idle: Option<Duration>,
    },
    /// Change a screen. What is not given stays.
    Update {
        /// Its name or its id.
        screen: String,
        /// Its new name.
        #[arg(long)]
        name: Option<String>,
        /// All the roles from now on. It may be given many times.
        #[arg(long = "role", value_name = "ROLE")]
        roles: Vec<String>,
        /// How long it goes on with its operator while nobody touches it, such as 10m, or
        /// `settings` for what the settings say.
        #[arg(long, value_name = "TIME", value_parser = time_or_settings)]
        idle: Option<Duration>,
    },
    /// Revoke a screen, which closes it and ends the turn of its operator.
    Revoke {
        /// Its name or its id.
        screen: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

/// The server takes nothing as what the settings say.
fn time_or_settings(text: &str) -> std::result::Result<Duration, String> {
    if text == SETTINGS {
        return Ok(Duration::ZERO);
    }
    read_duration(text)
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Register {
            code,
            name,
            roles,
            idle,
        } => {
            let request = RegisterScreenRequest {
                code,
                name: name.clone(),
                roles: roles::read(client, &roles).await?,
                idle_ms: idle.map(millis),
            };
            let answer = client.api().register_screen(request).await?;
            output.show(&answer, || {
                format!("{name} is registered. Whoever has a PIN can take it.")
            })
        }
        Command::Update {
            screen,
            name,
            roles,
            idle,
        } => {
            if name.is_none() && roles.is_empty() && idle.is_none() {
                return Err(Failure::new("say what to change"));
            }
            let found = find(client, &screen).await?;
            let request = UpdateScreenRequest {
                id: found.id,
                revision: Some(found.revision),
                name,
                roles: new_roles(client, &roles).await?,
                idle_ms: idle.map(millis),
            };
            let answer = client.api().update_screen(request).await?;
            output.show(&answer, || "Changed.".to_owned())
        }
        Command::Revoke { screen, yes } => {
            let found = find(client, &screen).await?;
            ask::before_removing(&format!("Revoke the screen {}?", found.name), yes)?;
            let request = RevokeScreenRequest { id: found.id };
            let answer = client.api().revoke_screen(request).await?;
            output.show(&answer, || format!("{} is revoked.", found.name))
        }
    }
}

async fn all(client: &Client) -> Result<ListScreensResponse> {
    let mut pages = client.api().pages(ListScreensRequest::default());
    let mut all = ListScreensResponse::default();
    while let Some(page) = pages.next().await? {
        all.screens.extend(page.screens);
    }
    Ok(all)
}

async fn find(client: &Client, name: &str) -> Result<Screen> {
    let screens = all(client).await?.screens;
    let named = screens.iter().find(|one| one.name == name);
    let found = named.or_else(|| screens.iter().find(|one| name.parse() == Ok(one.id)));
    let found = found.cloned();
    found.ok_or_else(|| Failure::new(format_args!("there is no screen {name}")))
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    let roles = if output.is_json() {
        Vec::new()
    } else {
        roles::all(client).await?.roles
    };
    output.show(&answer, || {
        let rows = answer.screens.iter().map(|screen| {
            [
                screen.id.to_string(),
                screen.name.clone(),
                roles::names(&screen.roles, &roles),
                screen
                    .idle_ms
                    .map_or_else(|| SETTINGS.to_owned(), duration_text),
            ]
        });
        let header = ["ID", "NAME", "ROLES", "WITHOUT USE"];
        table(header, rows, "There are no control room screens.")
    })
}
