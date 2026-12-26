//! `gateways`: the small computers that run integrations at a plant.

mod update;

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};
use cokuyo::Client;
use cokuyo::api::{
    BufferDrop, BufferSettings, CreateGatewayCodeRequest, CreateGatewayRequest,
    DeleteGatewayRequest, Gateway, GatewayCode, ListGatewaysRequest, ListGatewaysResponse,
    UpdateGatewayRequest,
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
        #[command(flatten)]
        buffer: Buffer,
        /// Whether the server may give it another version of Cokuyo. It is off unless it is
        /// set.
        #[arg(long, value_name = "WHICH")]
        remote_updates: Option<Switch>,
    },
    /// Get another code, such as to replace a broken computer or when the one that `add`
    /// gave is no longer good. The computer that the gateway has now works until another
    /// one joins.
    NewCode {
        /// Its name or its id.
        gateway: String,
    },
    /// Change the name, the folder, the buffer or the updates of a gateway.
    Edit {
        /// Its name or its id.
        gateway: String,
        /// Its new name.
        #[arg(
            long,
            required_unless_present_any = ["folder", "buffer_size", "when_full", "remote_updates"]
        )]
        name: Option<String>,
        /// The folder where its integrations may write.
        #[arg(long, value_name = "PATH")]
        folder: Option<String>,
        #[command(flatten)]
        buffer: Buffer,
        /// Whether the server may give it another version of Cokuyo.
        #[arg(long, value_name = "WHICH")]
        remote_updates: Option<Switch>,
    },
    /// Take a gateway to the version of its server, without going to its computer.
    ///
    /// It has to allow it, with `gateways edit --remote-updates on`. If the new version does
    /// not start, or does not stay connected, the gateway goes back to the one that it had.
    ///
    /// Its integrations start again, so the outputs of its devices go to their safe value and
    /// wait there for the next write.
    Update {
        /// Its name or its id.
        gateway: String,
        /// The file of the release for the computer of the gateway. The server keeps it, so
        /// it is given once for all the gateways with the same kind of computer.
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
        /// Do not wait to see whether the new version works.
        #[arg(long)]
        no_wait: bool,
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

/// How a gateway keeps the values that it cannot send, while it has no connection.
#[derive(Debug, Args)]
pub(crate) struct Buffer {
    /// The most that the values which wait for the server take on its disk, such as 500MB
    /// or 2GB. It is 1GB unless it is set.
    #[arg(long, value_name = "SIZE", value_parser = size)]
    buffer_size: Option<u64>,
    /// What it throws away when that is full.
    #[arg(long, value_name = "WHAT")]
    when_full: Option<WhenFull>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum WhenFull {
    /// The oldest values, as many as it needs.
    DropOldest,
    /// All of them, except the last one of each variable.
    DropAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Switch {
    On,
    Off,
}

impl Buffer {
    fn settings(&self) -> Option<BufferSettings> {
        (self.buffer_size.is_some() || self.when_full.is_some()).then(|| {
            let drop = match self.when_full {
                None => BufferDrop::Unspecified,
                Some(WhenFull::DropOldest) => BufferDrop::Oldest,
                Some(WhenFull::DropAll) => BufferDrop::All,
            };
            BufferSettings {
                max_bytes: self.buffer_size.unwrap_or_default(),
                drop: drop.into(),
            }
        })
    }
}

/// The units of a size, from the largest.
const UNITS: [(&str, u64); 3] = [
    ("TB", 1_000_000_000_000),
    ("GB", 1_000_000_000),
    ("MB", 1_000_000),
];

fn size(text: &str) -> std::result::Result<u64, String> {
    let upper = text.to_ascii_uppercase();
    let sized = UNITS.iter().find_map(|(unit, bytes)| {
        let number: u64 = upper.strip_suffix(unit)?.trim_end().parse().ok()?;
        number.checked_mul(*bytes).filter(|bytes| *bytes > 0)
    });
    sized.ok_or_else(|| "write a whole number with its unit, such as 500MB or 2GB".to_owned())
}

/// A number of bytes, for people.
pub(super) fn bytes(bytes: u64) -> String {
    let fits = UNITS.iter().find(|(_, unit)| bytes >= *unit);
    let (name, unit) = fits.copied().unwrap_or(("MB", 1_000_000));
    let tenths = bytes / (unit / 10);
    match (tenths / 10, tenths % 10) {
        (whole, 0) => format!("{whole} {name}"),
        (whole, tenth) => format!("{whole}.{tenth} {name}"),
    }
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
        Command::Add {
            name,
            folder,
            buffer,
            remote_updates,
        } => {
            let request = CreateGatewayRequest {
                name: name.clone(),
                folder_path: folder,
                buffer: buffer.settings(),
                remote_updates: remote_updates.map(|given| given == Switch::On),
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
            buffer,
            remote_updates,
        } => {
            let found = find(client, &gateway).await?;
            let request = UpdateGatewayRequest {
                id: found.id,
                revision: Some(found.revision),
                name,
                folder_path: folder,
                buffer: buffer.settings(),
                remote_updates: remote_updates.map(|given| given == Switch::On),
            };
            let answer = client.api().update_gateway(request).await?;
            output.show(&answer, || "It is changed.".to_owned())
        }
        Command::Update {
            gateway,
            file,
            no_wait,
        } => {
            let gateway = find(client, &gateway).await?;
            update::run(client, output, gateway, file.as_deref(), !no_wait).await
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

/// How its buffer has to be, and what it has.
fn buffer(gateway: &Gateway) -> (String, String) {
    let settings = gateway.buffer.map(|settings| {
        let most = bytes(settings.max_bytes);
        let drops = match settings.drop() {
            BufferDrop::All => "it drops all but the last values",
            _ => "it drops the oldest values",
        };
        format!("up to {most}; when it is full, {drops}")
    });
    let status = gateway.status.as_ref().and_then(|status| status.buffer);
    let has = status.map(|status| match status.oldest_us {
        Some(oldest) if status.readings > 0 => format!(
            "{} values since {}, {}",
            status.readings,
            time(oldest),
            bytes(status.bytes)
        ),
        _ => "nothing".to_owned(),
    });
    (settings.unwrap_or_default(), has.unwrap_or_default())
}

fn described(gateway: &Gateway) -> String {
    let (buffer, waits) = buffer(gateway);
    let when = |time_us: Option<i64>| time_us.map(time).unwrap_or_default();
    let about = properties([
        ("Name", gateway.name.clone()),
        ("Id", gateway.id.to_string()),
        ("Folder", gateway.folder_path.clone()),
        ("Integrations", gateway.integration_count.to_string()),
        ("State", state(gateway)),
        ("Version", version(gateway)),
        ("Update", update::last(gateway)),
        ("Can be updated", update::allowed(gateway)),
        ("Buffer", buffer),
        ("Waits in it", waits),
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

#[cfg(test)]
mod tests {
    use super::{bytes, size};

    #[test]
    fn a_size_has_a_unit() {
        assert_eq!(size("500MB"), Ok(500_000_000));
        assert_eq!(size("2 gb"), Ok(2_000_000_000));
        for wrong in ["500", "0GB", "1.5GB", "GB", "-1MB", "99999999999TB"] {
            assert!(size(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_size_is_shown_short() {
        let shown = [0, 340_000, 1_000_000_000, 12_360_000].map(bytes);
        assert_eq!(shown, ["0 MB", "0.3 MB", "1 GB", "12.3 MB"]);
    }
}
