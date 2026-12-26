//! `namespace`: the tree of folders and variables.

mod find;

pub(super) use find::look;

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use clap::Subcommand;
use cokuyo::api::alarm_condition::Condition;
use cokuyo::api::namespace_edit::Edit;
use cokuyo::api::text_type::Limit;
use cokuyo::api::variable_type::Type;
use cokuyo::api::{
    self, Alarm, AlarmPriority, BrowseRequest, BrowseResponse, EditFolder, EditVariable,
    HistoryMode, HistoryRule, LimitLevel, LocatedVariable, VariableType, folder_ref,
    variable_description, variable_ref,
};
use cokuyo::{Client, Error, ErrorCode, Target};

use crate::ask;
use crate::error::{Failure, Result};
use crate::output::{Output, data_text, name_of, note, plain, properties, table};

const ROOT: &str = "/";

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show what is in a folder, or the definition of a variable.
    Show {
        /// The folder or the variable.
        #[arg(default_value = ROOT)]
        path: String,
        /// Show also what is inside its folders.
        #[arg(short, long)]
        recursive: bool,
    },
    /// Find variables by their words or by the state of their value, and show what they
    /// have.
    Find(find::Find),
    /// Give a folder or a variable another name.
    Rename {
        /// The folder or the variable.
        path: String,
        /// Its new name, without the folder it is in.
        name: String,
    },
    /// Move folders and variables, with everything inside them, to another folder.
    Move {
        /// The folders and variables to move.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<String>,
        /// The folder to move them to.
        folder: String,
    },
    /// Remove folders, with everything inside them, and variables. Their history
    /// stays.
    Remove {
        /// The folders and variables to remove.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<String>,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
    /// Create what a YAML file has and the tree does not, and change the rest to be
    /// as it says. It removes nothing, and is done whole or not at all.
    Apply {
        /// The file, or - for the standard input.
        file: PathBuf,
        /// The folder that the file is about, which must exist.
        #[arg(long, default_value = ROOT)]
        folder: String,
        /// Say what it would create and change, without doing it.
        #[arg(long)]
        check: bool,
    },
    /// Write part of the tree as YAML, as `apply` takes it.
    Export {
        /// The folder to write, with everything inside it.
        #[arg(default_value = ROOT)]
        folder: String,
        /// The file to write, instead of showing it.
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::Show { path, recursive } => show(&path, recursive, client, output).await,
        Command::Find(find) => find::find(find, client, output).await,
        Command::Rename { path, name } => {
            let paths = [path];
            let edits = edits(client, &paths, |thing| match thing {
                Thing::Folder(folder) => Edit::EditFolder(EditFolder {
                    folder: Some(folder),
                    name: Some(name.clone()),
                    ..Default::default()
                }),
                Thing::Variable(variable) => Edit::EditVariable(EditVariable {
                    variable: Some(variable),
                    name: Some(name.clone()),
                    ..Default::default()
                }),
            });
            edit(&paths, edits.await?, "Renamed.", client, output).await
        }
        Command::Move { paths, folder } => {
            let to = Some(folder_at(&folder));
            let edits = edits(client, &paths, |thing| match thing {
                Thing::Folder(folder) => Edit::EditFolder(EditFolder {
                    folder: Some(folder),
                    move_to: to.clone(),
                    ..Default::default()
                }),
                Thing::Variable(variable) => Edit::EditVariable(EditVariable {
                    variable: Some(variable),
                    move_to: to.clone(),
                    ..Default::default()
                }),
            });
            edit(&paths, edits.await?, "Moved.", client, output).await
        }
        Command::Remove { paths, yes } => {
            let edits = edits(client, &paths, |thing| match thing {
                Thing::Folder(folder) => Edit::RemoveFolder(folder),
                Thing::Variable(variable) => Edit::RemoveVariable(variable),
            });
            let edits = edits.await?;
            let what = edits.iter().zip(&paths).map(|(edit, path)| match edit {
                Edit::RemoveFolder(_) => format!("the folder {path} with everything inside it"),
                _ => format!("the variable {path}"),
            });
            let what = what.collect::<Vec<_>>().join(", ");
            ask::before_removing(&format!("Remove {what}?"), yes)?;
            edit(&paths, edits, "Removed.", client, output).await
        }
        Command::Apply {
            file,
            folder,
            check,
        } => apply(&file, folder, check, client, output).await,
        Command::Export { folder, file } => export(folder, file.as_deref(), client, output).await,
    }
}

pub(crate) fn folder_at(path: &str) -> api::FolderRef {
    api::FolderRef {
        folder: Some(folder_ref::Folder::Path(path.to_owned())),
    }
}

/// Everything that is directly in a folder.
pub(crate) async fn browse(
    client: &Client,
    folder: folder_ref::Folder,
) -> std::result::Result<BrowseResponse, Error> {
    let mut pages = client.api().pages(BrowseRequest {
        folder: Some(api::FolderRef {
            folder: Some(folder),
        }),
        ..Default::default()
    });
    let mut all = BrowseResponse::default();
    while let Some(page) = pages.next().await? {
        all.folders.extend(page.folders);
        all.variables.extend(page.variables);
    }
    Ok(all)
}

/// What some paths are: `None` for those that are not variables.
pub(crate) async fn variables_at(
    client: &Client,
    paths: &[String],
) -> Result<Vec<Option<LocatedVariable>>> {
    let mut all = Vec::with_capacity(paths.len());
    // The paths go in the address of the request, which has a limit.
    for some in paths.chunks(50) {
        let request = api::DescribeVariablesRequest {
            paths: some.to_vec(),
            ..Default::default()
        };
        let answer = client.api().describe_variables(request).await?;
        for found in answer.variables {
            all.push(match found.result {
                Some(variable_description::Result::Variable(found)) => Some(found),
                _ => None,
            });
        }
    }
    if all.len() != paths.len() {
        return Err(Failure::new("the server left out a variable"));
    }
    Ok(all)
}

/// What some variables are, in their order: `None` for those that are not there.
pub(crate) async fn located(client: &Client, ids: &[u64]) -> Result<Vec<Option<LocatedVariable>>> {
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

/// What an edit is about.
enum Thing {
    Folder(api::FolderRef),
    Variable(api::VariableRef),
}

/// An edit for each path, which may be of a folder or of a variable.
async fn edits(
    client: &Client,
    paths: &[String],
    edit: impl Fn(Thing) -> Edit,
) -> Result<Vec<Edit>> {
    let variables = variables_at(client, paths).await?;
    let edits = paths.iter().zip(variables).map(|(path, variable)| {
        edit(match variable {
            Some(_) => Thing::Variable(api::VariableRef {
                variable: Some(variable_ref::Variable::Path(path.clone())),
            }),
            // If there is none either, the server says so.
            None => Thing::Folder(folder_at(path)),
        })
    });
    Ok(edits.collect())
}

async fn edit(
    paths: &[String],
    edits: Vec<Edit>,
    done: &str,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let edits = edits.into_iter();
    let request = api::EditNamespaceRequest {
        edits: edits
            .map(|edit| api::NamespaceEdit { edit: Some(edit) })
            .collect(),
    };
    let answer = client.api().edit_namespace(request).await;
    let answer = answer.map_err(|error| match error {
        Error::Server(mut error) => {
            for (position, item) in &mut error.items {
                let path = usize::try_from(*position).ok().and_then(|at| paths.get(at));
                if let (None, Some(path)) = (&item.target, path) {
                    item.target = Some(Target::Path(path.clone()));
                }
            }
            Error::Server(error)
        }
        error => error,
    })?;
    output.show(&answer, || done.to_owned())
}

async fn show(path: &str, recursive: bool, client: &Client, output: &Output) -> Result<()> {
    let first = match browse(client, folder_ref::Folder::Path(path.to_owned())).await {
        Err(Error::Server(error)) if error.code == ErrorCode::NotFound => {
            let found = variables_at(client, &[path.to_owned()])
                .await?
                .pop()
                .flatten();
            return match found {
                Some(found) => output.show(&found, || define(&found)),
                None => Err(Error::Server(error).into()),
            };
        }
        first => first?,
    };
    let mut all = BrowseResponse::default();
    let mut rows = Vec::new();
    // What is left to show, the next one at the end.
    let mut left = vec![(String::new(), first)];
    while let Some((inside, found)) = left.pop() {
        let mut deeper = Vec::new();
        for folder in &found.folders {
            let name = format!("{inside}{}/", folder.name);
            if recursive {
                deeper.push((name, folder.id));
            } else {
                rows.push([name, String::new(), String::new(), String::new()]);
            }
        }
        for variable in &found.variables {
            rows.push([
                format!("{inside}{}", variable.name),
                variable.r#type.as_ref().map(kind).unwrap_or_default(),
                variable.unit.clone().unwrap_or_default(),
                variable.description.clone().unwrap_or_default(),
            ]);
        }
        all.folders.extend(found.folders);
        all.variables.extend(found.variables);
        for (name, id) in deeper {
            let found = browse(client, folder_ref::Folder::Id(id)).await?;
            if found.folders.is_empty() && found.variables.is_empty() {
                rows.push([name, String::new(), String::new(), String::new()]);
            } else {
                left.push((name, found));
            }
        }
    }
    rows.sort_by(|a, b| a[0].cmp(&b[0]));
    output.show(&all, || {
        let header = ["NAME", "TYPE", "UNIT", "DESCRIPTION"];
        table(header, rows, "There is nothing in this folder.")
    })
}

/// A type with its limits.
fn kind(of: &VariableType) -> String {
    fn limits(min: Option<impl ToString>, max: Option<impl ToString>) -> String {
        match (min, max) {
            (None, None) => String::new(),
            (Some(min), None) => format!(" from {}", min.to_string()),
            (None, Some(max)) => format!(" up to {}", max.to_string()),
            (Some(min), Some(max)) => format!(" {} to {}", min.to_string(), max.to_string()),
        }
    }
    match &of.r#type {
        Some(Type::IntType(int)) => format!("int{}", limits(int.min, int.max)),
        Some(Type::FloatType(float)) => format!("float{}", limits(float.min, float.max)),
        Some(Type::BoolType(_)) => "bool".to_owned(),
        Some(Type::TextType(text)) => match &text.limit {
            Some(Limit::MaxChars(max)) => format!("text up to {max}"),
            Some(Limit::Options(options)) => format!("text: {}", options.options.join(", ")),
            _ => "text".to_owned(),
        },
        _ => "?".to_owned(),
    }
}

/// All that a variable is.
fn define(found: &LocatedVariable) -> String {
    let variable = found.variable.clone().unwrap_or_default();
    let alarms = variable.alarms.iter().map(alarm).collect::<Vec<_>>();
    properties([
        ("Path", found.path.clone()),
        ("Id", variable.id.to_string()),
        (
            "Type",
            variable.r#type.as_ref().map(kind).unwrap_or_default(),
        ),
        ("Unit", variable.unit.unwrap_or_default()),
        ("Description", variable.description.unwrap_or_default()),
        ("History", history(variable.history.unwrap_or_default())),
        (
            "Every reading",
            if variable.every_reading { "yes" } else { "" }.to_owned(),
        ),
        ("Alarms", alarms.join("; ")),
    ])
}

fn history(rule: HistoryRule) -> String {
    match rule.mode() {
        HistoryMode::All => "every change".to_owned(),
        HistoryMode::Deadband => format!("changes larger than {}", rule.deadband),
        HistoryMode::Off => "off".to_owned(),
        HistoryMode::Unspecified => "every change".to_owned(),
        _ => "?".to_owned(),
    }
}

fn alarm(alarm: &Alarm) -> String {
    let definition = alarm.definition.clone().unwrap_or_default();
    let condition = definition.condition.clone();
    let condition = condition.and_then(|condition| condition.condition);
    let condition = match condition {
        Some(Condition::Limit(limit)) => {
            let level = LimitLevel::try_from(limit.level).unwrap_or_default();
            format!(
                "{} {}",
                name_of(level.as_str_name(), "LIMIT_LEVEL_"),
                limit.limit
            )
        }
        Some(Condition::Equals(data)) => format!("equals {}", data_text(data)),
        Some(Condition::BadQuality(_)) => "bad quality".to_owned(),
        _ => "?".to_owned(),
    };
    let priority = AlarmPriority::try_from(definition.priority).unwrap_or_default();
    let priority = name_of(priority.as_str_name(), "ALARM_PRIORITY_");
    format!("{condition} ({priority} priority)")
}

async fn apply(
    file: &Path,
    folder: String,
    only_check: bool,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let wrong = |error| Failure::new(format_args!("{}: {error}", file.display()));
    let yaml = if file == Path::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map(|_| text)
    } else {
        fs::read_to_string(file)
    };
    let request = api::ImportNamespaceRequest {
        folder,
        yaml: yaml.map_err(wrong)?,
        only_check,
    };
    let answer = client.api().import_namespace(request).await;
    let answer = answer.map_err(|error| match error {
        Error::Server(mut error) => {
            // Each message has its line, and the field is always the YAML.
            for (_, item) in &mut error.items {
                item.target = None;
            }
            Error::Server(error)
        }
        error => error,
    })?;
    output.show(&answer, || match (answer.folders, answer.variables) {
        (0, 0) => "Nothing changed: the tree is already so.".to_owned(),
        _ if only_check => would_do(&answer),
        (folders, variables) => {
            format!("Created or changed {folders} folders and {variables} variables.")
        }
    })
}

/// What an import that was only checked would do.
fn would_do(answer: &api::ImportNamespaceResponse) -> String {
    let created = answer.created_variables;
    let mut lines = vec![format!(
        "It would create or change {} folders, create {created} variables and change {}. \
         Nothing is done yet.",
        answer.folders,
        answer.variables.saturating_sub(created),
    )];
    let items = answer.items.iter().map(|item| {
        let what = if item.exists { "change" } else { "create" };
        let of = item.variable.as_ref().and_then(|of| of.r#type.as_ref());
        let after = of.map_or_else(|| "/".to_owned(), |of| format!("  {}", kind(of)));
        plain(&format!("{what}  {}{after}", item.path))
    });
    lines.extend(items);
    let all = u64::from(answer.folders) + u64::from(answer.variables);
    let more = all.saturating_sub(answer.items.len() as u64);
    if more > 0 {
        lines.push(format!("and {more} more"));
    }
    lines.join("\n")
}

async fn export(
    folder: String,
    file: Option<&Path>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let request = api::ExportNamespaceRequest { folder };
    let answer = client.api().export_namespace(request).await?;
    if let Some(file) = file {
        fs::write(file, answer.yaml)
            .map_err(|error| Failure::new(format_args!("{}: {error}", file.display())))?;
        note(format_args!("Written to {}.", file.display()));
        return Ok(());
    }
    if output.is_json() {
        return output.show(&answer, String::new);
    }
    Output::raw(&answer.yaml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_says_its_limits() {
        let of = |kind| VariableType { r#type: Some(kind) };
        let float = |min, max| of(Type::FloatType(api::FloatType { min, max }));
        assert_eq!(kind(&float(None, None)), "float");
        assert_eq!(kind(&float(Some(0.0), None)), "float from 0");
        assert_eq!(kind(&float(Some(0.0), Some(2.5))), "float 0 to 2.5");
        let options = api::TextOptions {
            options: vec!["auto".to_owned(), "manual".to_owned()],
        };
        let text = api::TextType {
            limit: Some(Limit::Options(options)),
        };
        assert_eq!(kind(&of(Type::TextType(text))), "text: auto, manual");
    }
}
