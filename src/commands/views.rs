//! `views`: what the operators see of the plant.

mod entry;
mod file;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use cokuyo::api::{
    self, ListViewsRequest, ListViewsResponse, VariableRef, View, ViewElements, ViewSummary,
    variable_ref,
};
use cokuyo::{Client, Error};
use file::{Drawing, Drawn, Known, variables_of};

use crate::ask;
use crate::commands::graphics;
use crate::commands::integrations::{named, read_yaml};
use crate::commands::namespace::{folder_at, located, variables_at};
use crate::error::{Failure, Result};
use crate::output::{Output, note, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the views.
    List {
        /// Only those that use this variable, or something of this folder.
        #[arg(long, value_name = "PATH")]
        using: Option<String>,
        /// Only those that lead to this view, by its name or its id.
        #[arg(long, value_name = "VIEW", conflicts_with = "using")]
        leading_to: Option<String>,
        /// Only those that show this image or symbol, by its name or its id.
        #[arg(long, value_name = "GRAPHIC", conflicts_with_all = ["using", "leading_to"])]
        showing: Option<String>,
    },
    /// Create the views that a YAML file has and the tenant does not, and change the rest
    /// to be as it says. It removes nothing.
    ///
    /// They are done one by one until one cannot be. One that is already so is not
    /// touched. The operators see each one at once.
    Apply {
        /// The file, or - for the standard input.
        file: PathBuf,
    },
    /// Write views as YAML, as `apply` takes them, with the paths of their variables.
    Export {
        /// Their names or their ids. All of them if none is given.
        #[arg(value_name = "VIEW")]
        views: Vec<String>,
        /// The file to write, instead of showing it.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Give a view another name.
    Rename {
        /// Its name or its id.
        view: String,
        /// Its new name.
        name: String,
    },
    /// Remove a view. What leads to it then leads nowhere.
    Remove {
        /// Its name or its id.
        view: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
    /// The view that each role sees first.
    Entry {
        #[command(subcommand)]
        command: Option<entry::Entry>,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List {
            using,
            leading_to,
            showing,
        } => {
            let mut request = asked(using.as_deref(), leading_to.as_deref(), client).await?;
            if let Some(graphic) = showing {
                request.graphic = Some(graphics::one(client, &graphic).await?.id);
            }
            list(request, client, output).await
        }
        Command::Apply { file } => apply(&file, client, output).await,
        Command::Export { views, file } => export(&views, file.as_deref(), client, output).await,
        Command::Rename { view, name } => {
            let request = api::UpdateViewRequest {
                id: find_in(&all(client).await?.views, &view)?.id,
                name: Some(name),
                ..Default::default()
            };
            let answer = client.api().update_view(request).await?;
            output.show(&answer, || "Renamed.".to_owned())
        }
        Command::Remove { view, yes } => {
            let views = all(client).await?.views;
            let found = find_in(&views, &view)?;
            let name = &found.name;
            ask::before_removing(&format!("Remove the view {name}?"), yes)?;
            let request = api::DeleteViewRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_view(request).await?;
            output.show(&answer, || format!("The view {name} is removed."))
        }
        Command::Entry { command } => {
            entry::run(command.unwrap_or(entry::Entry::List), client, output).await
        }
    }
}

async fn all(client: &Client) -> Result<ListViewsResponse> {
    those(client, ListViewsRequest::default()).await
}

async fn those(client: &Client, request: ListViewsRequest) -> Result<ListViewsResponse> {
    let mut pages = client.api().pages(request);
    let mut all = ListViewsResponse::default();
    while let Some(page) = pages.next().await? {
        all.views.extend(page.views);
    }
    Ok(all)
}

/// A view, by its name or its id.
fn find_in<'a>(views: &'a [ViewSummary], name: &str) -> Result<&'a ViewSummary> {
    let has_id = |one: &&ViewSummary| name.parse() == Ok(one.id);
    let named = views.iter().find(|one| one.name == name);
    let found = named.or_else(|| views.iter().find(has_id));
    found.ok_or_else(|| Failure::new(format_args!("there is no view {name}")))
}

async fn asked(
    using: Option<&str>,
    leading_to: Option<&str>,
    client: &Client,
) -> Result<ListViewsRequest> {
    let mut request = ListViewsRequest::default();
    if let Some(path) = using {
        let found = variables_at(client, &[path.to_owned()]).await?;
        if found.iter().any(Option::is_some) {
            request.variable = Some(VariableRef {
                variable: Some(variable_ref::Variable::Path(path.to_owned())),
            });
        } else {
            request.folder = Some(folder_at(path));
        }
    }
    if let Some(view) = leading_to {
        request.view = Some(find_in(&all(client).await?.views, view)?.id);
    }
    Ok(request)
}

async fn list(request: ListViewsRequest, client: &Client, output: &Output) -> Result<()> {
    let is_all = request == ListViewsRequest::default();
    let answer = those(client, request).await?;
    output.show(&answer, || {
        let rows = answer.views.iter().map(|view| {
            let change = view.last_change.clone().unwrap_or_default();
            let (size, at) = match &view.error {
                Some(error) => (error.clone(), String::new()),
                None => (
                    format!("{} x {}", view.width, view.height),
                    time(change.at_us),
                ),
            };
            [view.id.to_string(), view.name.clone(), size, at, change.by]
        });
        let nothing = if is_all {
            "There are no views."
        } else {
            "No view uses it."
        };
        table(["ID", "NAME", "SIZE", "LAST CHANGE", "BY"], rows, nothing)
    })
}

/// A view with its elements, which must be readable.
async fn whole(client: &Client, id: u64) -> Result<View> {
    let request = api::GetViewRequest {
        id,
        ..Default::default()
    };
    let view = client.api().get_view(request).await?.view;
    let view = view.unwrap_or_default();
    match &view.error {
        Some(error) => Err(Failure::new(format_args!(
            "the view {} cannot be read: {error}",
            view.name
        ))),
        None => Ok(view),
    }
}

/// The paths of the variables of some views, without those that cannot be seen.
async fn paths_of(client: &Client, views: &[View]) -> Result<HashMap<u64, String>> {
    let ids: BTreeSet<_> = views.iter().flat_map(variables_of).collect();
    let ids: Vec<_> = ids.into_iter().collect();
    let found = located(client, &ids).await?;
    let found = ids.into_iter().zip(found);
    let paths = found.filter_map(|(id, found)| Some((id, found?.path)));
    Ok(paths.collect())
}

fn names_of(views: &[ViewSummary]) -> HashMap<u64, String> {
    let names = views.iter().map(|view| (view.id, view.name.clone()));
    names.collect()
}

async fn apply(file: &Path, client: &Client, output: &Output) -> Result<()> {
    let wanted: Drawn = read_yaml(file)?;
    let known = all(client).await?.views;
    let graphics = graphics::names(client).await?;
    let mut ids = Known {
        paths: ids_at(client, &wanted).await?,
        views: known.iter().map(|one| (one.name.clone(), one.id)).collect(),
        graphics: { graphics.iter() }
            .map(|(id, name)| (name.clone(), *id))
            .collect(),
    };
    for (name, drawing) in &wanted.views {
        let wrong = |failure| Failure::new(format_args!("view {name}: {failure}"));
        drawing.to_api(&ids).map_err(wrong)?;
        let mut leads = drawing.views();
        let is_there = |name: &str| ids.views.contains_key(name) || wanted.views.contains_key(name);
        if let Some(missing) = leads.find(|name| !is_there(name)) {
            return Err(wrong(Failure::new(format_args!(
                "there is no view {missing}"
            ))));
        }
    }

    let mut current = Vec::new();
    for one in known
        .iter()
        .filter(|one| wanted.views.contains_key(&one.name))
    {
        current.push(whole(client, one.id).await?);
    }
    let names = Known {
        paths: paths_of(client, &current).await?,
        views: names_of(&known),
        graphics,
    };

    // Two views may lead to each other, so the new ones are created before what leads to them.
    let mut created = HashMap::new();
    for (name, drawing) in &wanted.views {
        if ids.views.contains_key(name) {
            continue;
        }
        let request = api::CreateViewRequest {
            name: name.clone(),
            width: Some(drawing.size.0[0]),
            height: Some(drawing.size.0[1]),
            is_still: drawing.still,
            elements: drawing.to_api(&ids)?,
        };
        let is_whole = drawing.views().all(|name| ids.views.contains_key(name));
        let answer = client.api().create_view(request).await;
        let answer = answer.map_err(|error| wrong(name, drawing, error))?;
        let view = answer.view.clone().unwrap_or_default();
        ids.views.insert(name.clone(), view.id);
        created.insert(name, (view.revision, is_whole));
        output.line(&answer, || format!("The view {name} is created."))?;
    }
    for (name, drawing) in &wanted.views {
        let revision = if let Some((revision, is_whole)) = created.get(name) {
            if *is_whole {
                continue;
            }
            *revision
        } else {
            let Some(view) = current.iter().find(|one| one.name == *name) else {
                continue;
            };
            if Drawing::of(view, &names)? == drawing.clone().simplest() {
                let view = Some(view.clone());
                let answer = api::UpdateViewResponse { view };
                output.line(&answer, || format!("The view {name} is already so."))?;
                continue;
            }
            view.revision
        };
        let request = api::UpdateViewRequest {
            id: ids.views.get(name).copied().unwrap_or_default(),
            revision: Some(revision),
            name: None,
            width: Some(drawing.size.0[0]),
            height: Some(drawing.size.0[1]),
            is_still: Some(drawing.still),
            elements: Some(ViewElements {
                elements: drawing.to_api(&ids)?,
            }),
        };
        let answer = client.api().update_view(request).await;
        let answer = answer.map_err(|error| wrong(name, drawing, error))?;
        if !created.contains_key(name) {
            output.line(&answer, || format!("The view {name} is changed."))?;
        }
    }
    if wanted == Drawn::default() {
        note("The file has no views.");
    }
    Ok(())
}

/// The ids of the variables that a file names. All that are not there are said at once.
async fn ids_at(client: &Client, wanted: &Drawn) -> Result<HashMap<String, u64>> {
    let paths: BTreeSet<_> = wanted.views.values().flat_map(Drawing::paths).collect();
    let paths: Vec<_> = paths.into_iter().map(str::to_owned).collect();
    let found = variables_at(client, &paths).await?;
    let mut ids = HashMap::with_capacity(paths.len());
    let mut missing = Vec::new();
    for (path, found) in paths.into_iter().zip(found) {
        match found.and_then(|found| found.variable) {
            Some(variable) => {
                ids.insert(path, variable.id);
            }
            None => missing.push(path),
        }
    }
    if missing.is_empty() {
        return Ok(ids);
    }
    let missing = missing.join("\n  ");
    Err(Failure::new(format_args!(
        "these variables are not there, or you may not see them:\n  {missing}"
    )))
}

fn wrong(name: &str, drawing: &Drawing, error: Error) -> Failure {
    named(&format!("view {name}"), error, |at| drawing.element(at))
}

async fn export(
    names: &[String],
    file: Option<&Path>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let known = all(client).await?.views;
    let found = if names.is_empty() {
        known.iter().collect()
    } else {
        let found = names.iter().map(|name| find_in(&known, name));
        found.collect::<Result<Vec<_>>>()?
    };
    let mut views = Vec::with_capacity(found.len());
    for one in found {
        views.push(whole(client, one.id).await?);
    }
    let names = Known {
        paths: paths_of(client, &views).await?,
        views: names_of(&known),
        graphics: graphics::names(client).await?,
    };
    let mut drawn = Drawn::default();
    for view in &views {
        if variables_of(view).any(|id| !names.paths.contains_key(&id)) {
            note(format_args!(
                "{} has variables that were removed or that you may not see. They have their id.",
                view.name
            ));
        }
        let drawing = Drawing::of(view, &names)?;
        drawn.views.insert(view.name.clone(), drawing);
    }
    if let Some(file) = file {
        fs::write(file, serde_saphyr::to_string(&drawn)?)
            .map_err(|error| Failure::new(format_args!("{}: {error}", file.display())))?;
        note(format_args!("Written to {}.", file.display()));
        return Ok(());
    }
    if output.is_json() {
        return output.show(&drawn, String::new);
    }
    Output::raw(&serde_saphyr::to_string(&drawn)?)
}
