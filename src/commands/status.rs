//! `status`: how the server and its parts are, as its own variables tell.

use cokuyo::{Client, api};
use serde_json::json;

use super::namespace::look;
use super::values::{columns, reading_json};
use crate::error::{Failure, Result};
use crate::output::{Output, table};

/// The folder of what the server says of itself.
const SYSTEM: &str = "/$system";

/// The variable that sums the others up.
const HEALTH: &str = "health";

pub(crate) async fn run(client: &Client, output: &Output) -> Result<()> {
    let request = api::FindVariablesRequest {
        folder: Some(super::namespace::folder_at(SYSTEM)),
        recursive: true,
        limit: 10_000,
        ..Default::default()
    };
    let (found, _) = look(request, client).await?;
    let short = |path: &str| path.trim_start_matches(SYSTEM)[1..].to_owned();
    let of = |name: &str| {
        found
            .iter()
            .find(|(variable, _)| short(&variable.path) == name)
    };
    let health = of(HEALTH).ok_or_else(|| {
        Failure::new("only whoever sees all the variables of the plant sees how its server is")
    })?;
    let [health, ..] = columns(health.1.value.as_ref());

    let variables = found.iter().map(
        |(located, reading)| json!({ "path": located.path, "current": reading_json(reading) }),
    );
    let json = json!({ "health": health, "variables": variables.collect::<Vec<_>>() });
    output.show(&json, || {
        let rows = found.iter().filter_map(|(located, reading)| {
            let name = short(&located.path);
            let [value, ..] = columns(reading.value.as_ref());
            let unit = located.variable.as_ref().and_then(|of| of.unit.clone());
            let is_told = name != HEALTH && !value.is_empty();
            let value = [value, unit.unwrap_or_default()].join(" ");
            is_told.then(|| [name, value.trim_end().to_owned()])
        });
        format!(
            "The server is {health}.\n\n{}",
            table(["WHAT", "VALUE"], rows, "")
        )
    })
}
