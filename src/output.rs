//! What the command shows: tables for people, or the JSON of the API.
//!
//! The result goes to the standard output, and what is only said to a person to
//! the standard error, so that a script can keep the first.

use std::fmt;
use std::io::{self, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::ValueEnum;
use cokuyo::api;
use comfy_table::presets::NOTHING;
use comfy_table::{Cell, ContentArrangement, Table};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Serialize;

use crate::error::Result;

/// How the result is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub(crate) enum Format {
    /// For people.
    #[default]
    Table,
    /// For programs: the JSON of the REST API.
    Json,
}

pub(crate) struct Output {
    format: Format,
}

impl Output {
    pub(crate) fn new(format: Format) -> Self {
        Self { format }
    }

    pub(crate) fn is_json(&self) -> bool {
        self.format == Format::Json
    }

    /// Writes a result: `json` as it is, or the text for people.
    pub(crate) fn show(&self, json: &impl Serialize, text: impl FnOnce() -> String) -> Result<()> {
        let mut out = io::stdout().lock();
        if self.is_json() {
            serde_json::to_writer_pretty(&mut out, json)?;
            writeln!(out)?;
        } else {
            writeln!(out, "{}", text())?;
        }
        Ok(())
    }

    /// Writes one line of something that goes on, and lets it be read at once.
    pub(crate) fn line(&self, json: &impl Serialize, text: impl FnOnce() -> String) -> Result<()> {
        let mut out = io::stdout().lock();
        if self.is_json() {
            serde_json::to_writer(&mut out, json)?;
            writeln!(out)?;
        } else {
            writeln!(out, "{}", text())?;
        }
        Ok(out.flush()?)
    }

    /// Writes a text that is already what was asked for, such as a YAML.
    pub(crate) fn raw(text: &str) -> Result<()> {
        let mut out = io::stdout().lock();
        out.write_all(text.as_bytes())?;
        Ok(out.flush()?)
    }
}

/// Says something to the person, apart from the result.
pub(crate) fn note(text: impl fmt::Display) {
    // There is nobody else to tell that it cannot be said.
    let _ = writeln!(io::stderr(), "{text}");
}

/// A table that fits in the terminal, or `nothing` when it has no rows.
pub(crate) fn table<const N: usize>(
    header: [&str; N],
    rows: impl IntoIterator<Item = [String; N]>,
    nothing: &str,
) -> String {
    let mut table = Table::new();
    table
        .load_style(NOTHING)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(header)
        .add_rows(
            rows.into_iter()
                .map(|row| row.map(|text| Cell::new(plain(&text)))),
        );
    if table.is_empty() {
        return nothing.to_owned();
    }
    for column in table.column_iter_mut() {
        column.set_padding((0, 2));
    }
    table.trim_fmt()
}

/// Some properties, one on each line.
pub(crate) fn properties<const N: usize>(properties: [(&str, String); N]) -> String {
    let properties = properties
        .into_iter()
        .filter(|(_, value)| !value.is_empty());
    let properties: Vec<_> = properties.collect();
    let width = properties.iter().map(|(name, _)| name.len()).max();
    let width = width.unwrap_or_default();
    let lines = properties
        .iter()
        .map(|(name, value)| format!("{name:width$}  {}", plain(value)));
    lines.collect::<Vec<_>>().join("\n")
}

/// A text without what a terminal would obey, such as the codes that move the
/// cursor: names and values come from other people and devices.
pub(crate) fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for letter in text.chars() {
        if letter.is_control() && letter != '\n' {
            plain.extend(letter.escape_default());
        } else {
            plain.push(letter);
        }
    }
    plain
}

/// A name of the protocol, such as `QUALITY_GOOD`, as people read it.
pub(crate) fn name_of(name: &str, prefix: &str) -> String {
    let name = name.strip_prefix(prefix).unwrap_or(name);
    name.to_lowercase().replace('_', " ")
}

/// Data of the protocol.
pub(crate) fn data_text(data: api::Data) -> String {
    use api::data::Data;
    match data.data {
        Some(Data::IntValue(value)) => value.to_string(),
        Some(Data::FloatValue(value)) => value.to_string(),
        Some(Data::BoolValue(value)) => value.to_string(),
        Some(Data::TextValue(value)) => value,
        _ => "?".to_owned(),
    }
}

/// A time of the protocol, in microseconds, where the person is.
pub(crate) fn time(micros: i64) -> String {
    time_in(micros, &TimeZone::system())
}

pub(crate) fn time_in(micros: i64, zone: &TimeZone) -> String {
    let Ok(time) = Timestamp::from_microsecond(micros) else {
        return "?".to_owned();
    };
    let time = time.to_zoned_datetime(zone.clone());
    time.strftime("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

pub(crate) fn micros(time: SystemTime) -> i64 {
    let micros = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_micros()),
        Err(before) => i64::try_from(before.duration().as_micros()).map(|before| -before),
    };
    micros.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_has_its_columns_in_line() {
        let rows = [
            ["Señal".to_owned(), "1".to_owned()],
            ["b".to_owned(), "22".to_owned()],
        ];
        let text = table(["NAME", "ID"], rows, "nothing");
        assert_eq!(text, "NAME   ID\nSeñal  1\nb      22");
        assert_eq!(table(["NAME"], [], "nothing"), "nothing");
    }

    #[test]
    fn a_terminal_does_not_obey_what_others_wrote() {
        assert_eq!(plain("pump\u{1b}[2J\t1"), "pump\\u{1b}[2J\\t1");
        assert_eq!(plain("Año 1"), "Año 1");
    }

    #[test]
    fn names_of_the_protocol_are_read_by_people() {
        assert_eq!(name_of("REASON_SET_BY_HAND", "REASON_"), "set by hand");
    }
}
