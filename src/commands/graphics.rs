//! `graphics`: the images and the symbols that the views show.

mod file;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use cokuyo::api::{
    self, Graphic, GraphicFormat, GraphicRemoval, GraphicRemovalReason, ListGraphicsRequest,
    ListGraphicsResponse, ListedGraphic,
};
use cokuyo::{Client, Error};
use file::{Picture, Pictures, Symbol};

use crate::ask;
use crate::commands::integrations::read_yaml;
use crate::error::{Failure, Result};
use crate::output::{Output, note, table, time};

/// The YAML that `export` writes in its folder.
const LIST: &str = "graphics.yaml";

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the images and the symbols.
    List,
    /// Add images: SVG, PNG, JPEG or WebP, up to 5 MB each. What the parts of a symbol do is
    /// said in the web app, or in the file of `apply`.
    ///
    /// They are done one by one until one cannot be. The server takes out of an SVG what is
    /// not a drawing.
    Add {
        #[arg(required = true, value_name = "FILE")]
        files: Vec<PathBuf>,
        /// Its name, when there is only one file. Left out, that of the file.
        #[arg(long)]
        name: Option<String>,
    },
    /// Give an image or a symbol another file. The parts of a symbol that the new one also
    /// has keep what they do.
    Replace {
        /// Its name or its id.
        graphic: String,
        file: PathBuf,
    },
    /// Write the file of an image or a symbol, as the server keeps it.
    Download {
        /// Its name or its id.
        graphic: String,
        /// The file to write.
        #[arg(long)]
        file: PathBuf,
    },
    /// Create the images and the symbols that a YAML file has and the tenant does not, and
    /// change the rest to be as it says. It removes nothing.
    ///
    /// They are done one by one until one cannot be. One that is already so is not touched.
    Apply {
        /// The YAML. The files that it names are looked for from its folder.
        file: PathBuf,
    },
    /// Write images and symbols in a folder, each one with its file and all of them in
    /// graphics.yaml, as `apply` takes it.
    Export {
        /// The folder, which is created if it is missing.
        folder: PathBuf,
        /// Their names or their ids. All of them if none is given.
        #[arg(value_name = "GRAPHIC")]
        graphics: Vec<String>,
    },
    /// Give an image or a symbol another name.
    Rename {
        /// Its name or its id.
        graphic: String,
        /// Its new name.
        name: String,
    },
    /// Remove an image or a symbol. The views that have it say that it is gone.
    Remove {
        /// Its name or its id.
        graphic: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Add { files, name } => add(&files, name, client, output).await,
        Command::Replace { graphic, file } => {
            let request = api::UpdateGraphicRequest {
                id: one(client, &graphic).await?.id,
                file: Some(read(&file)?),
                ..Default::default()
            };
            let answer = client.api().update_graphic(request).await;
            let answer = answer.map_err(|error| wrong(&file.display().to_string(), error))?;
            tell_removed(&answer.removed);
            output.show(&answer, || "It has the new file.".to_owned())
        }
        Command::Download { graphic, file } => {
            let id = one(client, &graphic).await?.id;
            write(&file, &client.api().get_graphic_file(id).await?)?;
            note(format_args!("Written to {}.", file.display()));
            Ok(())
        }
        Command::Apply { file } => apply(&file, client, output).await,
        Command::Export { folder, graphics } => export(&folder, &graphics, client).await,
        Command::Rename { graphic, name } => {
            let request = api::UpdateGraphicRequest {
                id: one(client, &graphic).await?.id,
                name: Some(name),
                ..Default::default()
            };
            let answer = client.api().update_graphic(request).await?;
            output.show(&answer, || "Renamed.".to_owned())
        }
        Command::Remove { graphic, yes } => {
            let all = all(client).await?.graphics;
            let ListedGraphic { graphic, views } = find_in(&all, &graphic)?.clone();
            let graphic = graphic.unwrap_or_default();
            let name = &graphic.name;
            let question = match views {
                0 => format!("Remove {name}?"),
                1 => format!("Remove {name}? 1 view has it."),
                views => format!("Remove {name}? {views} views have it."),
            };
            ask::before_removing(&question, yes)?;
            let request = api::DeleteGraphicRequest {
                id: graphic.id,
                revision: Some(graphic.revision),
            };
            let answer = client.api().delete_graphic(request).await?;
            output.show(&answer, || format!("{name} is removed."))
        }
    }
}

async fn all(client: &Client) -> Result<ListGraphicsResponse> {
    let mut pages = client.api().pages(ListGraphicsRequest::default());
    let mut all = ListGraphicsResponse::default();
    while let Some(page) = pages.next().await? {
        all.graphics.extend(page.graphics);
        (all.used_bytes, all.max_bytes) = (page.used_bytes, page.max_bytes);
    }
    Ok(all)
}

/// The names of the images and the symbols, by their id.
pub(crate) async fn names(client: &Client) -> Result<HashMap<u64, String>> {
    let all = all(client).await?.graphics.into_iter();
    let names = all.filter_map(|one| one.graphic);
    Ok(names.map(|graphic| (graphic.id, graphic.name)).collect())
}

/// An image or a symbol, by its name or its id.
fn find_in<'a>(all: &'a [ListedGraphic], name: &str) -> Result<&'a ListedGraphic> {
    let is_it =
        |is: &dyn Fn(&Graphic) -> bool| all.iter().find(|one| one.graphic.as_ref().is_some_and(is));
    let found = is_it(&|one| one.name == name).or_else(|| is_it(&|one| name.parse() == Ok(one.id)));
    found.ok_or_else(|| Failure::new(format_args!("there is no image or symbol {name}")))
}

pub(crate) async fn one(client: &Client, name: &str) -> Result<Graphic> {
    let all = all(client).await?.graphics;
    let found = find_in(&all, name)?;
    Ok(found.graphic.clone().unwrap_or_default())
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    output.show(&answer, || {
        let rows = answer.graphics.iter().map(|one| {
            let graphic = one.graphic.clone().unwrap_or_default();
            let change = graphic.last_change.unwrap_or_default();
            let kind = if graphic.symbol.is_some() {
                "symbol"
            } else {
                "image"
            };
            let file = match (&graphic.error, &graphic.file) {
                (Some(error), _) => error.clone(),
                (None, Some(file)) => {
                    format!(
                        "{}, {}",
                        ending(file.format()).to_uppercase(),
                        size(file.size)
                    )
                }
                (None, None) => String::new(),
            };
            let (id, views) = (graphic.id.to_string(), one.views.to_string());
            [
                id,
                graphic.name,
                kind.to_owned(),
                views,
                file,
                time(change.at_us),
                change.by,
            ]
        });
        let heads = ["ID", "NAME", "IS", "VIEWS", "FILE", "LAST CHANGE", "BY"];
        let text = table(heads, rows, "There are no images or symbols.");
        if answer.graphics.is_empty() {
            return text;
        }
        let (used, most) = (size(answer.used_bytes), size(answer.max_bytes));
        format!("{text}\nTheir files have {used} of {most}.")
    })
}

/// How much something takes, as people say it.
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} KB", bytes / 1_000),
        _ => {
            let tenths = bytes / 100_000;
            match tenths % 10 {
                0 => format!("{} MB", tenths / 10),
                tenth => format!("{}.{tenth} MB", tenths / 10),
            }
        }
    }
}

const fn ending(format: GraphicFormat) -> &'static str {
    match format {
        GraphicFormat::Svg => "svg",
        GraphicFormat::Png => "png",
        GraphicFormat::Jpeg => "jpg",
        GraphicFormat::Webp => "webp",
        _ => "file",
    }
}

fn read(file: &Path) -> Result<Vec<u8>> {
    fs::read(file).map_err(|error| Failure::new(format_args!("{}: {error}", file.display())))
}

fn write(file: &Path, data: &[u8]) -> Result<()> {
    fs::write(file, data).map_err(|error| Failure::new(format_args!("{}: {error}", file.display())))
}

fn wrong(what: &str, error: Error) -> Failure {
    Failure::new(format_args!("{what}: {}", Failure::from(error)))
}

/// Says what the server took out of a drawing.
fn tell_removed(removed: &[GraphicRemoval]) {
    let all = removed.iter().map(|one| {
        let what = match one.reason() {
            GraphicRemovalReason::Script => "scripts",
            GraphicRemovalReason::Link => "links",
            GraphicRemovalReason::Outside => "things from outside the file",
            GraphicRemovalReason::Animation => "movements of its own",
            _ => "things that are not a drawing",
        };
        format!("{} {what}", one.count)
    });
    let all: Vec<_> = all.collect();
    if !all.is_empty() {
        note(format_args!("The server took out {}.", all.join(", ")));
    }
}

async fn add(
    files: &[PathBuf],
    name: Option<String>,
    client: &Client,
    output: &Output,
) -> Result<()> {
    if name.is_some() && files.len() > 1 {
        return Err(Failure::new("--name is for only one file"));
    }
    for file in files {
        let own = file.file_stem().unwrap_or_default().to_string_lossy();
        let name = name.clone().unwrap_or_else(|| own.into_owned());
        let request = api::CreateGraphicRequest {
            name: name.clone(),
            file: read(file)?,
            ..Default::default()
        };
        let answer = client.api().create_graphic(request).await;
        let answer = answer.map_err(|error| wrong(&file.display().to_string(), error))?;
        tell_removed(&answer.removed);
        output.line(&answer, || format!("{name} is added."))?;
    }
    Ok(())
}

async fn apply(file: &Path, client: &Client, output: &Output) -> Result<()> {
    let wanted: Pictures = read_yaml(file)?;
    let folder = file.parent().unwrap_or(Path::new(""));
    let known = all(client).await?.graphics;
    let mut ready = Vec::with_capacity(wanted.graphics.len());
    // Everything is checked before anything changes.
    for (name, picture) in &wanted.graphics {
        let of = |failure: Failure| Failure::new(format_args!("{name}: {failure}"));
        let symbol = picture.symbol.as_ref().map(Symbol::to_api);
        let request = api::CreateGraphicRequest {
            name: name.clone(),
            file: read(&folder.join(&picture.file)).map_err(of)?,
            symbol: symbol.transpose().map_err(of)?,
            only_check: true,
        };
        let checked = client.api().create_graphic(request.clone()).await;
        let checked = checked.map_err(|error| wrong(name, error))?;
        let hash = checked.graphic.and_then(|graphic| graphic.file);
        ready.push((request, hash.unwrap_or_default().hash));
    }
    for (request, hash) in ready {
        let name = request.name.clone();
        let mut graphics = known.iter().filter_map(|one| one.graphic.as_ref());
        let Some(current) = graphics.find(|graphic| graphic.name == name) else {
            let request = api::CreateGraphicRequest {
                only_check: false,
                ..request
            };
            let answer = client.api().create_graphic(request).await;
            let answer = answer.map_err(|error| wrong(&name, error))?;
            tell_removed(&answer.removed);
            output.line(&answer, || format!("{name} is created."))?;
            continue;
        };
        let has_file = current.file.as_ref().is_some_and(|file| file.hash == hash);
        if has_file && current.symbol == request.symbol {
            let answer = api::UpdateGraphicResponse {
                graphic: Some(current.clone()),
                ..Default::default()
            };
            output.line(&answer, || format!("{name} is already so."))?;
            continue;
        }
        let request = api::UpdateGraphicRequest {
            id: current.id,
            revision: Some(current.revision),
            name: None,
            file: Some(request.file),
            is_image: request.symbol.is_none(),
            symbol: request.symbol,
        };
        let answer = client.api().update_graphic(request).await;
        let answer = answer.map_err(|error| wrong(&name, error))?;
        tell_removed(&answer.removed);
        output.line(&answer, || format!("{name} is changed."))?;
    }
    if wanted == Pictures::default() {
        note("The file has no images or symbols.");
    }
    Ok(())
}

async fn export(folder: &Path, names: &[String], client: &Client) -> Result<()> {
    let known = all(client).await?.graphics;
    let found: Vec<_> = if names.is_empty() {
        known.iter().collect()
    } else {
        let found = names.iter().map(|name| find_in(&known, name));
        found.collect::<Result<_>>()?
    };
    fs::create_dir_all(folder)
        .map_err(|error| Failure::new(format_args!("{}: {error}", folder.display())))?;
    let (mut pictures, mut taken) = (Pictures::default(), HashSet::new());
    for graphic in found.iter().filter_map(|one| one.graphic.as_ref()) {
        let of =
            |why: &dyn std::fmt::Display| Failure::new(format_args!("{}: {why}", graphic.name));
        let Some(file) = &graphic.file else {
            return Err(of(&graphic.error.as_deref().unwrap_or("it has no file")));
        };
        let name = file_name(&graphic.name, ending(file.format()), &mut taken);
        write(
            &folder.join(&name),
            &client.api().get_graphic_file(graphic.id).await?,
        )?;
        let symbol = graphic.symbol.as_ref().map(Symbol::of).transpose();
        let symbol = symbol.map_err(|failure| of(&failure))?;
        let picture = Picture { file: name, symbol };
        pictures.graphics.insert(graphic.name.clone(), picture);
    }
    let list = folder.join(LIST);
    write(&list, serde_saphyr::to_string(&pictures)?.as_bytes())?;
    note(format_args!("Written to {}.", list.display()));
    Ok(())
}

/// The name of the file of a picture, which any system takes and no other one has.
fn file_name(name: &str, ending: &str, taken: &mut HashSet<String>) -> String {
    let plain = |c: char| if c.is_alphanumeric() { c } else { '-' };
    let plain: String = name.to_lowercase().chars().map(plain).collect();
    let words: Vec<_> = plain.split('-').filter(|word| !word.is_empty()).collect();
    let plain = match words.join("-") {
        plain if plain.is_empty() => "graphic".to_owned(),
        plain => plain,
    };
    let mut file = format!("{plain}.{ending}");
    let mut number = 2;
    while !taken.insert(file.clone()) {
        file = format!("{plain}-{number}.{ending}");
        number += 1;
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_leaves_the_folder() {
        let mut taken = HashSet::new();
        let mut name = |name: &str| file_name(name, "svg", &mut taken);
        assert_eq!(name("../../Tolva Nº 1"), "tolva-nº-1.svg");
        assert_eq!(name("/tolva nº 1"), "tolva-nº-1-2.svg");
        assert_eq!(name(".."), "graphic.svg");
    }

    #[test]
    fn a_size_is_short() {
        let sizes = [900, 1_200, 5_000_000, 2_140_000, 200_000_000].map(size);
        assert_eq!(sizes, ["900 B", "1 KB", "5 MB", "2.1 MB", "200 MB"]);
    }
}
