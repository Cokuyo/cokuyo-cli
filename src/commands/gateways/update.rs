//! `gateways update`: taking a gateway to the version of its server.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use cokuyo::Client;
use cokuyo::api::{
    AddReleasePartRequest, CreateReleaseRequest, Gateway, GatewayUpdate, GatewayUpdateState,
    GetGatewayRequest, StartGatewayUpdateRequest,
};
use tokio::time::{Instant, sleep};

use super::bytes;
use crate::error::{Failure, Result};
use crate::output::{Output, note};

/// How much of the end of a file says what it is, in bytes.
const END: u64 = 4096;

/// The size of each part of a file, in bytes.
const PART: usize = 1_000_000;

/// How often to look at how the update goes.
const PAUSE: Duration = Duration::from_secs(1);

/// How long the new version may take to work or be left: the 5 minutes that it has, and
/// some more to go back.
const TRIAL: Duration = Duration::from_secs(420);

pub(super) async fn run(
    client: &Client,
    output: &Output,
    gateway: Gateway,
    file: Option<&Path>,
    waits: bool,
) -> Result<()> {
    if !gateway.remote_updates {
        return Err(Failure::new(format_args!(
            "{0} does not allow updates from the server: turn them on with `cokuyo gateways edit \
             {0} --remote-updates on`",
            gateway.name
        )));
    }
    if let Some(file) = file {
        give(client, file).await?;
    }
    let request = StartGatewayUpdateRequest { id: gateway.id };
    let answer = client.api().start_gateway_update(request).await?;
    let name = &gateway.name;
    if !waits {
        return output.show(&answer, || {
            format!("{name} is being updated. See how it goes with `cokuyo gateways show {name}`.")
        });
    }
    let done = wait(client, answer.gateway.unwrap_or_default()).await?;
    let version = update_of(&done).version;
    output.show(&done, || {
        format!("{name} works with the version {version}.")
    })
}

/// Gives the file of a release to the server.
async fn give(client: &Client, path: &Path) -> Result<()> {
    let wrong = |error| Failure::new(format_args!("{}: {error}", path.display()));
    let mut file = File::open(path).map_err(wrong)?;
    let size = file.metadata().map_err(wrong)?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(END)))
        .map_err(wrong)?;
    let mut end = Vec::new();
    file.read_to_end(&mut end).map_err(wrong)?;
    let begun = client
        .api()
        .create_release(CreateReleaseRequest { size, end });
    let release = begun.await?.release.unwrap_or_default();
    if release.received == size {
        return Ok(());
    }
    note(format_args!(
        "The server takes the file of the version {} for {}, {}.",
        release.version,
        release.computer,
        bytes(size)
    ));
    file.seek(SeekFrom::Start(0)).map_err(wrong)?;
    let mut offset = 0;
    while offset < size {
        let mut data = Vec::with_capacity(PART);
        let part = (&mut file).take(PART as u64);
        { part }.read_to_end(&mut data).map_err(wrong)?;
        if data.is_empty() {
            let why = format_args!("{}: it changed while it was read", path.display());
            return Err(Failure::new(why));
        }
        let taken = data.len() as u64;
        let part = AddReleasePartRequest {
            computer: release.computer.clone(),
            offset,
            data,
        };
        client.api().add_release_part(part).await?;
        offset += taken;
    }
    Ok(())
}

/// Waits until the new version works, and says how it goes.
async fn wait(client: &Client, mut gateway: Gateway) -> Result<Gateway> {
    let id = gateway.id;
    let mut before = GatewayUpdateState::Unspecified;
    let mut tenths = 0;
    let mut since = Instant::now();
    loop {
        let update = update_of(&gateway);
        let state = update.state();
        if state != before {
            since = Instant::now();
        }
        match state {
            GatewayUpdateState::Done => return Ok(gateway),
            GatewayUpdateState::Failed => {
                return Err(Failure::new(format_args!(
                    "{} goes on with the version that it had: {}",
                    gateway.name, update.error
                )));
            }
            GatewayUpdateState::Receiving => {
                let now = update.received.saturating_mul(10) / update.size.max(1);
                if state != before || now > tenths {
                    tenths = now;
                    note(format_args!("{} has {} % of it.", gateway.name, now * 10));
                }
            }
            GatewayUpdateState::Starting if state != before => {
                note(
                    "It starts the new version, which has 5 minutes to stay connected. Otherwise \
                     it goes back by itself.",
                );
            }
            GatewayUpdateState::Unspecified if before != state => {
                return Err(Failure::new("the server stopped the update"));
            }
            _ => {}
        }
        if state == GatewayUpdateState::Starting && since.elapsed() > TRIAL {
            let why =
                "it is not known yet whether the new version works: see `cokuyo gateways show`";
            return Err(Failure::new(why));
        }
        before = state;
        sleep(PAUSE).await;
        let answer = client.api().get_gateway(GetGatewayRequest { id }).await?;
        gateway = answer.gateway.unwrap_or_default();
    }
}

fn update_of(gateway: &Gateway) -> GatewayUpdate {
    let status = gateway.status.as_ref();
    let update = status.and_then(|status| status.update.clone());
    update.unwrap_or_default()
}

/// How the last update went, for people.
pub(super) fn last(gateway: &Gateway) -> String {
    let update = update_of(gateway);
    let how = match update.state() {
        GatewayUpdateState::Receiving => {
            let (received, size) = (bytes(update.received), bytes(update.size));
            format!("it has {received} of {size}")
        }
        GatewayUpdateState::Starting => "it is starting it".to_owned(),
        GatewayUpdateState::Done => "it works".to_owned(),
        GatewayUpdateState::Failed => format!("it did not work: {}", update.error),
        _ => return String::new(),
    };
    format!("to {}: {how}", update.version)
}

/// Who may update it, for people.
pub(super) fn allowed(gateway: &Gateway) -> String {
    let how = if gateway.remote_updates {
        "from the server"
    } else {
        "only at its computer"
    };
    how.to_owned()
}
