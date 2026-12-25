//! `history`: what the variables had in the past.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use cokuyo::api::{self, GetHistoryStatusRequest, HistoryReadMode, Quality, Reason};
use cokuyo::{Client, HistoryFile, HistoryFormat, VariableRef};
use jiff::tz::TimeZone;

use super::values::{read_variable, with_reason};
use crate::error::{Failure, Result};
use crate::output::{Output, data_text, note, plain, properties, table, time, time_in};

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct History {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    read: Option<Read>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show how the history of the tenant is: its size, its delay and since when
    /// there is any.
    Status,
}

#[derive(Debug, Args)]
struct Read {
    /// The variables, such as /north/line1/temperature, or their ids.
    #[arg(required = true, value_name = "PATH", value_parser = read_variable)]
    variables: Vec<VariableRef>,
    /// The first moment, such as 2026-12-01 or 2026-12-01T14:30, in the time zone of
    /// the plant, or 2026-12-01T19:30:00Z.
    #[arg(long, required = true, value_name = "TIME")]
    from: String,
    /// The moment after the last one. It is now if it is not given.
    #[arg(long, value_name = "TIME")]
    to: Option<String>,
    /// Show what each interval was like, such as 10s, 15m, 6h, 1d, 1w, 1mo or 1y.
    #[arg(long, value_name = "INTERVAL")]
    every: Option<String>,
    /// The time zone of the days, such as America/Bogota. It is that of the plant if
    /// it is not given.
    #[arg(long, value_name = "NAME")]
    time_zone: Option<String>,
    /// Download every value, or every interval, as a file of this kind. It leaves an
    /// entry in the audit trail.
    #[arg(long, value_enum)]
    format: Option<Format>,
    /// The file to write, instead of the standard output. Its name says its kind if
    /// --format does not.
    #[arg(long)]
    file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Csv,
    Parquet,
}

pub(crate) async fn run(history: History, client: &Client, output: &Output) -> Result<()> {
    match (history.command, history.read) {
        (Some(Command::Status), _) => status(client, output).await,
        (None, Some(read)) if read.format.is_some() || read.file.is_some() => {
            download(read, client).await
        }
        (None, Some(read)) => show(read, client, output).await,
        (None, None) => Err(Failure::new(
            "say which variables, such as /north/line1/temperature --from 2026-12-01",
        )),
    }
}

async fn show(read: Read, client: &Client, output: &Output) -> Result<()> {
    let mut request = api::ReadHistoryRequest {
        from: read.from,
        to: read.to.unwrap_or_default(),
        time_zone: read.time_zone.unwrap_or_default(),
        ..Default::default()
    };
    if let Some(every) = read.every {
        request.set_mode(HistoryReadMode::Intervals);
        request.interval = every;
    }
    for variable in read.variables {
        match variable {
            VariableRef::Id(id) => request.ids.push(id),
            VariableRef::Path(path) => request.paths.push(path.to_string()),
        }
    }
    let answer = client.api().read_history(request).await?;
    output.show(&answer, || {
        let zone = TimeZone::get(&answer.time_zone).unwrap_or_else(|_| TimeZone::system());
        let series = answer.series.iter().map(|series| of_one(series, &zone));
        series.collect::<Vec<_>>().join("\n\n")
    })?;
    if !output.is_json() {
        if !answer.time_zone.is_empty() {
            note(format_args!(
                "The times are of {}.",
                plain(&answer.time_zone)
            ));
        }
        if let Some(since) = answer.since_us {
            let since = time(since);
            note(format_args!(
                "There is no history like this before {since}."
            ));
        }
        gaps(&answer.gaps);
    }
    Ok(())
}

fn gaps(gaps: &[api::HistoryGap]) {
    for gap in gaps {
        note(format_args!(
            "The server could not keep the history from {} to {}.",
            time(gap.from_us),
            time(gap.to_us)
        ));
    }
}

/// The table of a variable, after its path.
fn of_one(series: &api::HistorySeries, zone: &TimeZone) -> String {
    let nothing = "It has no values in this time.";
    let rows = if series.intervals.is_empty() {
        let values = series.before.iter().chain(&series.values);
        let rows = values.map(|value| {
            [
                time_in(value.source_time_us, zone),
                known(value.data.as_ref()),
                quality(value.quality(), value.reason()),
            ]
        });
        table(["TIME", "VALUE", "QUALITY"], rows, nothing)
    } else {
        let rows = series.intervals.iter().map(|interval| {
            [
                time_in(interval.start_us, zone),
                interval.average.map(rounded).unwrap_or_default(),
                known(interval.min.as_ref()),
                known(interval.max.as_ref()),
                known(interval.last.as_ref()),
                interval.changes.to_string(),
                quality(interval.last_quality(), interval.last_reason()),
            ]
        });
        let header = [
            "FROM", "AVERAGE", "MIN", "MAX", "LAST", "CHANGES", "QUALITY",
        ];
        table(header, rows, nothing)
    };
    format!("{}\n{rows}", plain(&series.path))
}

fn known(data: Option<&api::Data>) -> String {
    data.cloned().map(data_text).unwrap_or_default()
}

/// An average with the digits that a person reads. The JSON has all.
fn rounded(average: f64) -> String {
    let text = format!("{average:.3}");
    let short = text.trim_end_matches('0').trim_end_matches('.');
    // A small one would seem to be nothing.
    if average != 0.0 && matches!(short, "0" | "-0") {
        return format!("{average:.3e}");
    }
    short.to_owned()
}

fn quality(quality: Quality, reason: Reason) -> String {
    let reason = Some(reason).filter(|reason| *reason != Reason::Unspecified);
    match quality {
        Quality::Good => "good".to_owned(),
        Quality::Uncertain => with_reason("uncertain", reason),
        _ => with_reason("bad", reason),
    }
}

async fn download(read: Read, client: &Client) -> Result<()> {
    let format = read.format.unwrap_or_else(|| {
        let ending = read.file.as_deref().and_then(Path::extension);
        match ending {
            Some(ending) if ending.eq_ignore_ascii_case("parquet") => Format::Parquet,
            _ => Format::Csv,
        }
    });
    if format == Format::Parquet && read.file.is_none() && io::stdout().is_terminal() {
        return Err(Failure::new(
            "Parquet is not for a terminal: give the --file to write",
        ));
    }
    let mut history = client.history(read.variables, read.from);
    if let Some(to) = read.to {
        history = history.until(to);
    }
    if let Some(every) = read.every {
        history = history.every(every);
    }
    if let Some(name) = read.time_zone {
        history = history.time_zone(name);
    }
    let format = match format {
        Format::Csv => HistoryFormat::Csv,
        Format::Parquet => HistoryFormat::Parquet,
    };
    let from = history.download(format).await?;
    match read.file {
        Some(file) => save(from, &file).await,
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
async fn save(from: HistoryFile, file: &Path) -> Result<()> {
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

async fn status(client: &Client, output: &Output) -> Result<()> {
    let answer = client.api().get_history_status(GetHistoryStatusRequest {});
    let answer = answer.await?;
    output.show(&answer, || {
        let since = |micros: Option<i64>| micros.map(time).unwrap_or_default();
        properties([
            ("Up to date until", since(answer.through_us)),
            ("Batches behind", answer.batches_behind.to_string()),
            ("Size", size(answer.bytes)),
            ("Free", answer.free_bytes.map(size).unwrap_or_default()),
            ("Every value since", since(answer.values_since_us)),
            ("Minutes since", since(answer.minutes_since_us)),
            ("Hours since", since(answer.hours_since_us)),
        ])
    })?;
    if !output.is_json() {
        gaps(&answer.gaps);
    }
    Ok(())
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    let mut whole = bytes;
    let mut shown = format!("{bytes} bytes");
    for unit in UNITS {
        if whole < 1_000 {
            break;
        }
        shown = format!("{}.{} {unit}", whole / 1_000, whole % 1_000 / 100);
        whole /= 1_000;
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_has_its_unit() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (999, "999 bytes"),
            (1_250, "1.2 kB"),
            (999_999, "999.9 kB"),
            (3_400_000_000, "3.4 GB"),
            (5_000_000_000_000_000, "5000.0 TB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn an_average_is_short() {
        for (average, text) in [
            (0.0, "0"),
            (100.0, "100"),
            (2.0 / 3.0, "0.667"),
            (-0.000_01, "-1.000e-5"),
        ] {
            assert_eq!(rounded(average), text);
        }
    }
}
