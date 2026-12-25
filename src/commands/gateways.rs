//! `gateways`: the small computers that run integrations at a plant.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    CreateGatewayCodeRequest, CreateGatewayRequest, DeleteGatewayRequest, Gateway, GatewayCode,
    ListGatewaysRequest, ListGatewaysResponse, UpdateGatewayRequest,
};

use crate::ask;
use crate::connect::Who;
use crate::error::{Failure, Result};
use crate::output::{Output, note, properties, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the gateways, and whether each one is connected.
    List,
    /// Show a gateway, with the plugins that it has.
    Show {
        /// Its name or its id.
        gateway: String,
    },
    /// Add a gateway, and get the command with which its computer joins.
    ///
    /// Its integrations are defined in the file of `integrations apply`, with its name in
    /// `runs_on`.
    Add {
        /// Its name.
        name: String,
        /// The folder where its integrations may write, such as /north. It must exist.
        #[arg(long, value_name = "PATH")]
        folder: String,
    },
    /// Get another code, such as to replace a broken computer or when the one that `add`
    /// gave is no longer good. The computer that the gateway has now works until another
    /// one joins.
    NewCode {
        /// Its name or its id.
        gateway: String,
    },
    /// Change the name or the folder of a gateway.
    Edit {
        /// Its name or its id.
        gateway: String,
        /// Its new name.
        #[arg(long, required_unless_present = "folder")]
        name: Option<String>,
        /// The folder where its integrations may write.
        #[arg(long, value_name = "PATH")]
        folder: Option<String>,
    },
    /// Remove a gateway that has no integrations. Its computer is disconnected at once.
    Remove {
        /// Its name or its id.
        gateway: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(
    command: Command,
    who: &Who,
    client: &Client,
    output: &Output,
) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Show { gateway } => {
            let gateway = find(client, &gateway).await?;
            output.show(&gateway, || described(&gateway))
        }
        Command::Add { name, folder } => {
            let request = CreateGatewayRequest {
                name: name.clone(),
                folder_path: folder,
            };
            let answer = client.api().create_gateway(request).await?;
            output.show(&answer, || match &answer.code {
                Some(code) => format!("The gateway {name} is added. {}", how_to_join(code, who)),
                None => format!(
                    "The gateway {name} is added, but without a code; use `cokuyo gateways \
                     new-code {name}`."
                ),
            })
        }
        Command::NewCode { gateway } => {
            let Gateway { id, name, .. } = find(client, &gateway).await?;
            let request = CreateGatewayCodeRequest { id };
            let answer = client.api().create_gateway_code(request).await?;
            let code = answer.code.clone().unwrap_or_default();
            output.show(&answer, || {
                format!("{name} has a new code. {}", how_to_join(&code, who))
            })
        }
        Command::Edit {
            gateway,
            name,
            folder,
        } => {
            let found = find(client, &gateway).await?;
            let request = UpdateGatewayRequest {
                id: found.id,
                revision: Some(found.revision),
                name,
                folder_path: folder,
            };
            let answer = client.api().update_gateway(request).await?;
            output.show(&answer, || "It is changed.".to_owned())
        }
        Command::Remove { gateway, yes } => {
            let found = find(client, &gateway).await?;
            let name = found.name;
            ask::before_removing(&format!("Remove the gateway {name}?"), yes)?;
            let request = DeleteGatewayRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_gateway(request).await?;
            output.show(&answer, || format!("The gateway {name} is removed."))
        }
    }
}

pub(crate) async fn all(client: &Client) -> Result<ListGatewaysResponse> {
    let mut pages = client.api().pages(ListGatewaysRequest::default());
    let mut all = ListGatewaysResponse::default();
    while let Some(page) = pages.next().await? {
        all.gateways.extend(page.gateways);
    }
    Ok(all)
}

/// A gateway, by its name or its id.
async fn find(client: &Client, name: &str) -> Result<Gateway> {
    let all = all(client).await?.gateways;
    let has_id = |one: &&Gateway| name.parse() == Ok(one.id);
    let named = all.iter().find(|one| one.name == name);
    let found = named.or_else(|| all.iter().find(has_id));
    let found = found.ok_or_else(|| Failure::new(format_args!("there is no gateway {name}")));
    found.cloned()
}

/// What to do at the computer of the gateway.
fn how_to_join(code: &GatewayCode, who: &Who) -> String {
    let address = who.address();
    if ["://localhost", "://127.", "://[::1]"]
        .iter()
        .any(|local| address.contains(local))
    {
        note(
            "The address in the command is only good on this machine: write the one with which \
             the computer of the gateway reaches the server.",
        );
    }
    format!(
        "Use this on its computer before {}, once:\n\n  cokuyo-server init gateway --url {address} \
         --fingerprint {} --code {}",
        time(code.expires_us),
        code.server_fingerprint,
        code.code
    )
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    output.show(&answer, || {
        let rows = answer.gateways.iter().map(|one| {
            [
                one.id.to_string(),
                one.name.clone(),
                one.folder_path.clone(),
                one.integration_count.to_string(),
                state(one),
                version(one),
            ]
        });
        let header = ["ID", "NAME", "FOLDER", "INTEGRATIONS", "STATE", "VERSION"];
        table(header, rows, "There are no gateways.")
    })
}

fn state(gateway: &Gateway) -> String {
    let status = gateway.status.clone().unwrap_or_default();
    let state = match (status.connected, gateway.joined_us) {
        (true, _) => "connected",
        (false, Some(_)) => "not connected",
        (false, None) => "no computer yet",
    };
    match status.since_us {
        Some(since) => format!("{state} since {}", time(since)),
        None => state.to_owned(),
    }
}

fn version(gateway: &Gateway) -> String {
    let status = gateway.status.clone().unwrap_or_default();
    if status.outdated {
        format!("{} (older than the server)", status.version)
    } else {
        status.version
    }
}

fn described(gateway: &Gateway) -> String {
    let when = |time_us: Option<i64>| time_us.map(time).unwrap_or_default();
    let about = properties([
        ("Name", gateway.name.clone()),
        ("Id", gateway.id.to_string()),
        ("Folder", gateway.folder_path.clone()),
        ("Integrations", gateway.integration_count.to_string()),
        ("State", state(gateway)),
        ("Version", version(gateway)),
        ("Joined", when(gateway.joined_us)),
        ("Code good until", when(gateway.code_expires_us)),
    ]);
    let status = gateway.status.clone().unwrap_or_default();
    if status.plugins.is_empty() {
        return about;
    }
    let rows = status.plugins.into_iter().map(|plugin| {
        let unavailable = plugin.unavailable.map(|why| format!("not there: {why}"));
        [plugin.id, unavailable.unwrap_or_default()]
    });
    format!("{about}\n\n{}", table(["PLUGIN", ""], rows, ""))
}
