//! `namespace find`: the variables with some words, or in some state.

use clap::{Args, ValueEnum};
use cokuyo::api::{self, LocatedVariable, VariableOrder, VariableState, variable_description};
use cokuyo::{Client, VariableRef};
use serde_json::json;

use super::{ROOT, folder_at};
use crate::commands::values::{columns, reading_json};
use crate::error::Result;
use crate::output::{Output, note, table};

#[derive(Debug, Args)]
pub(crate) struct Find {
    /// Words of the path, such as pump3 temperature, in capitals or not. One of them at
    /// least must be in the name of the variable. All the variables if none is given.
    words: Vec<String>,
    /// Look only in this folder and those inside it.
    #[arg(long, value_name = "PATH", default_value = ROOT)]
    folder: String,
    /// Only those whose value is so. Several go with commas.
    #[arg(long, value_enum, value_delimiter = ',')]
    state: Vec<State>,
    /// What to order them by.
    #[arg(long, value_enum, default_value_t)]
    order: Order,
    /// From the last one to the first.
    #[arg(long)]
    descending: bool,
    /// The most variables to show.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=10_000))]
    limit: u32,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum State {
    Good,
    Uncertain,
    Bad,
    /// Without any value yet.
    Empty,
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
enum Order {
    /// By folder, as in the tree.
    #[default]
    Place,
    Name,
    /// The good ones first, and those without a value at the end.
    State,
    /// By the time of their value, the oldest first.
    Time,
}

pub(super) async fn find(find: Find, client: &Client, output: &Output) -> Result<()> {
    let states = find.state.iter().map(|state| match state {
        State::Good => VariableState::Good,
        State::Uncertain => VariableState::Uncertain,
        State::Bad => VariableState::Bad,
        State::Empty => VariableState::Empty,
    });
    let order = match find.order {
        Order::Place => VariableOrder::Place,
        Order::Name => VariableOrder::Name,
        Order::State => VariableOrder::State,
        Order::Time => VariableOrder::Time,
    };
    let request = api::FindVariablesRequest {
        folder: Some(folder_at(&find.folder)),
        recursive: true,
        text: find.words.join(" "),
        states: states.map(Into::into).collect(),
        order: order.into(),
        descending: find.descending,
        limit: find.limit,
        ..Default::default()
    };
    let found = client.api().find_variables(request).await?;
    let variables = located(client, &found.ids).await?;
    let names: Vec<_> = found.ids.iter().copied().map(VariableRef::Id).collect();
    let read = if names.is_empty() {
        Vec::new()
    } else {
        client.read(&names).await?
    };
    // One that was removed in the meantime is nowhere any more.
    let shown = variables.into_iter().zip(read);
    let shown = shown.filter_map(|(variable, read)| Some((variable?, read.ok()?)));
    let shown: Vec<_> = shown.collect();

    let json = shown.iter().map(|(located, reading)| {
        json!({
            "path": located.path,
            "variable": located.variable,
            "current": reading_json(reading),
        })
    });
    let json = json!({ "variables": json.collect::<Vec<_>>(), "total": found.total });
    output.show(&json, || {
        let rows = shown.iter().map(|(located, reading)| {
            let unit = located.variable.as_ref().and_then(|of| of.unit.clone());
            let [value, quality, time] = columns(reading.value.as_ref());
            let unit = unit.unwrap_or_default();
            [located.path.clone(), value, unit, quality, time]
        });
        let header = ["VARIABLE", "VALUE", "UNIT", "QUALITY", "TIME"];
        table(header, rows, "There is no such variable.")
    })?;
    let count = u32::try_from(found.ids.len()).unwrap_or(u32::MAX);
    if count < found.total && !output.is_json() {
        note(format_args!(
            "These are {count} of {}. See more of them with --limit.",
            found.total
        ));
    }
    Ok(())
}

/// What some variables are, in their order: `None` for those that are not there.
async fn located(client: &Client, ids: &[u64]) -> Result<Vec<Option<LocatedVariable>>> {
    let mut all = Vec::with_capacity(ids.len());
    // The ids go in the address of the request, which has a limit.
    for some in ids.chunks(200) {
        let request = api::DescribeVariablesRequest {
            ids: some.to_vec(),
            ..Default::default()
        };
        let answer = client.api().describe_variables(request).await?;
        let found = answer.variables.into_iter().map(|found| found.result);
        all.extend(found.map(|result| match result {
            Some(variable_description::Result::Variable(found)) => Some(found),
            _ => None,
        }));
    }
    Ok(all)
}
