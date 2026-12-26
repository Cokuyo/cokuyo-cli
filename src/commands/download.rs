//! What the commands that download a file share.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use cokuyo::{HistoryFile, HistoryFormat};

use crate::error::{Failure, Result};
use crate::output::note;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    Csv,
    Parquet,
}

/// The format that was asked for, or that of the ending of the file.
pub(crate) fn format(format: Option<Format>, file: Option<&Path>) -> Result<HistoryFormat> {
    let format = format.unwrap_or_else(|| match file.and_then(Path::extension) {
        Some(ending) if ending.eq_ignore_ascii_case("parquet") => Format::Parquet,
        _ => Format::Csv,
    });
    if format == Format::Parquet && file.is_none() && io::stdout().is_terminal() {
        return Err(Failure::new(
            "Parquet is not for a terminal: give the --file to write",
        ));
    }
    Ok(match format {
        Format::Csv => HistoryFormat::Csv,
        Format::Parquet => HistoryFormat::Parquet,
    })
}

/// Writes it to the file, or to the standard output.
pub(crate) async fn deliver(from: HistoryFile, file: Option<&Path>) -> Result<()> {
    match file {
        Some(file) => save(from, file).await,
        None => write(from, &mut io::stdout()).await,
    }
}

async fn write(mut from: HistoryFile, to: &mut impl Write) -> Result<()> {
    while let Some(part) = from.next().await? {
        to.write_all(&part)?;
    }
    Ok(to.flush()?)
}

/// Writes a file next to its place, and moves it there only once it is whole.
pub(crate) async fn save(from: HistoryFile, file: &Path) -> Result<()> {
    let wrong = |error| Failure::new(format_args!("{}: {error}", file.display()));
    let mut partial = OsString::from(file);
    partial.push(".part");
    let partial = PathBuf::from(partial);
    let mut disk = File::create(&partial).map_err(wrong)?;
    let mut saved = write(from, &mut disk).await;
    drop(disk);
    if saved.is_ok() {
        saved = fs::rename(&partial, file).map_err(wrong);
    }
    if saved.is_err()
        && let Err(error) = fs::remove_file(&partial)
    {
        note(format_args!("{} is left: {error}", partial.display()));
    }
    saved?;
    note(format_args!("Written to {}.", file.display()));
    Ok(())
}
