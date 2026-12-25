//! `values`: what the variables have.

use std::time::{Duration, SystemTime};

use clap::{Args, Subcommand, ValueEnum};
use cokuyo::api::variable_type::Type;
use cokuyo::api::{self, variable_description};
use cokuyo::{Batch, Change, Client, Data, EveryNews, News, Quality, Reading, Value, VariableRef};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value as Json, json};

use crate::error::{Failure, Result};
use crate::output::{Output, micros, name_of, plain, table, time};

/// How a variable is named, in the help.
const VARIABLE: &str = "PATH";

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show what some variables have now.
    Read {
        /// The variables, such as /north/line1/temperature, or their ids.
        #[arg(required = true, value_name = VARIABLE, value_parser = read_variable)]
        variables: Vec<VariableRef>,
    },
    /// Write values: all of them, or none.
    ///
    /// If the connection is lost before the server answers, the same write is sent
    /// again for a while, and never done twice. If it still has no answer, nobody
    /// knows whether it was done, and the command ends with the code 3.
    Write(Write),
    /// Show what some variables have each time they change, until Ctrl+C.
    Watch(Watch),
}

#[derive(Debug, Args)]
pub(crate) struct Write {
    /// A variable and its value, such as /north/pump1/speed 1200, and others after
    /// them.
    #[arg(required = true, num_args = 2.., value_names = [VARIABLE, "VALUE"], allow_negative_numbers = true)]
    values: Vec<String>,
    /// The type of the values. The server is asked for it when it is not given.
    #[arg(long = "type", value_enum)]
    kind: Option<Kind>,
    /// When the values were produced, such as 2026-12-24T10:00:00Z. It is now if it
    /// is not given.
    #[arg(long, value_name = "TIME")]
    at: Option<Timestamp>,
    /// How long to insist when there is no answer, 10 minutes at most.
    #[arg(long, value_name = "DURATION", default_value = "10s", value_parser = read_duration)]
    insist: Duration,
}

#[derive(Debug, Args)]
pub(crate) struct Watch {
    /// The variables, such as /north/line1/temperature, or their ids.
    #[arg(required = true, value_name = VARIABLE, value_parser = read_variable)]
    variables: Vec<VariableRef>,
    /// Show every change in order, and not only the last one when there are many.
    #[arg(long)]
    every: bool,
    /// Begin after this batch, whose number is the `seq` of the JSON.
    #[arg(long, value_name = "SEQ", requires = "every")]
    after: Option<u64>,
    /// Show each variable at most once in this time.
    #[arg(long, value_name = "DURATION", conflicts_with = "every", value_parser = read_duration)]
    interval: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Kind {
    Int,
    Float,
    Bool,
    Text,
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::Read { variables } => read(&variables, client, output).await,
        Command::Write(command) => write(command, client, output).await,
        Command::Watch(command) if command.every => watch_every(command, client, output).await,
        Command::Watch(command) => watch(command, client, output).await,
    }
}

/// A path, or an id when it is only digits.
#[expect(
    clippy::unnecessary_wraps,
    reason = "clap takes a function that may fail"
)]
pub(super) fn read_variable(text: &str) -> std::result::Result<VariableRef, String> {
    Ok(match text.parse::<u64>() {
        Ok(id) => VariableRef::Id(id),
        Err(_) => VariableRef::from(text),
    })
}

pub(super) fn read_duration(text: &str) -> std::result::Result<Duration, String> {
    let duration: SignedDuration = text
        .parse()
        .map_err(|error: jiff::Error| error.to_string())?;
    duration
        .try_into()
        .map_err(|_| "it cannot be negative".to_owned())
}

async fn read(variables: &[VariableRef], client: &Client, output: &Output) -> Result<()> {
    let read = client.read(variables).await?;
    let units = if output.is_json() {
        Vec::new()
    } else {
        let found = definitions(variables, client).await?;
        found.into_iter().map(|found| found.ok()?.unit).collect()
    };
    let json: Vec<Json> = read
        .iter()
        .map(|read| match read {
            Ok(reading) => json!({ "current": reading_json(reading) }),
            Err(error) => {
                json!({ "error": { "code": error.code.as_str_name(), "message": error.message } })
            }
        })
        .collect();
    output.show(&json!({ "variables": json }), || {
        let mut units = units.into_iter();
        let rows = variables.iter().zip(&read).map(|(variable, read)| {
            let unit = units.next().flatten().unwrap_or_default();
            let [value, quality, time] = match read {
                Ok(reading) => columns(reading.value.as_ref()),
                Err(error) => [String::new(), error.message.clone(), String::new()],
            };
            [variable.to_string(), value, unit, quality, time]
        });
        table(["VARIABLE", "VALUE", "UNIT", "QUALITY", "TIME"], rows, "")
    })?;
    let failed = read.iter().filter(|read| read.is_err()).count();
    match failed {
        0 => Ok(()),
        1 => Err(Failure::new("one variable cannot be read")),
        failed => Err(Failure::new(format_args!(
            "{failed} variables cannot be read"
        ))),
    }
}

async fn write(command: Write, client: &Client, output: &Output) -> Result<()> {
    let (pairs, alone) = command.values.as_chunks::<2>();
    if let [alone] = alone {
        return Err(Failure::new(format_args!("{alone} has no value")));
    }
    let mut variables = Vec::with_capacity(pairs.len());
    for [variable, _] in pairs {
        variables.push(read_variable(variable).map_err(Failure::new)?);
    }
    let kinds = match command.kind {
        Some(kind) => vec![kind; pairs.len()],
        None => kinds(&variables, client).await?,
    };
    let mut values = Vec::with_capacity(pairs.len());
    for ((variable, [_, text]), kind) in variables.iter().zip(pairs).zip(kinds) {
        let value = kind.read(text);
        let value = value.map_err(|why| Failure::new(format_args!("{variable}: {why}")))?;
        values.push((variable, value));
    }
    let count = values.len();
    let mut write = client.write_all(values).give_up_after(command.insist);
    if let Some(time) = command.at {
        write = write.at(SystemTime::try_from(time).map_err(Failure::new)?);
    }
    let stored = write.await?;
    output.show(&json!({ "seq": stored.seq.to_string() }), || match count {
        1 => "Written.".to_owned(),
        count => format!("{count} values written."),
    })
}

/// The definition of some variables, in their order, or why there is none.
async fn definitions(
    variables: &[VariableRef],
    client: &Client,
) -> Result<Vec<std::result::Result<api::Variable, String>>> {
    let mut all = Vec::with_capacity(variables.len());
    // The names go in the address of the request, which has a limit.
    for some in variables.chunks(50) {
        let mut request = api::DescribeVariablesRequest::default();
        for variable in some {
            match variable {
                VariableRef::Id(id) => request.ids.push(*id),
                VariableRef::Path(path) => request.paths.push(path.to_string()),
            }
        }
        let count = request.ids.len();
        let answer = client.api().describe_variables(request).await?;
        let mut found = answer
            .variables
            .into_iter()
            .map(|found| match found.result {
                Some(variable_description::Result::Variable(found)) => {
                    Ok(found.variable.unwrap_or_default())
                }
                Some(variable_description::Result::Error(error)) => Err(error.message),
                _ => Err(String::new()),
            });
        let mut with_id = found.by_ref().take(count).collect::<Vec<_>>().into_iter();
        for variable in some {
            let next = match variable {
                VariableRef::Id(_) => with_id.next(),
                VariableRef::Path(_) => found.next(),
            };
            all.push(next.ok_or_else(|| Failure::new("the server left out a variable"))?);
        }
    }
    Ok(all)
}

async fn kinds(variables: &[VariableRef], client: &Client) -> Result<Vec<Kind>> {
    let found = definitions(variables, client).await?;
    let kinds = variables.iter().zip(found).map(|(variable, found)| {
        let found = found.map_err(|refused| {
            let why = "to write without seeing the variable, give its --type";
            Failure::new(format_args!("{variable}: {refused}; {why}"))
        })?;
        match found.r#type.and_then(|kind| kind.r#type) {
            Some(Type::IntType(_)) => Ok(Kind::Int),
            Some(Type::FloatType(_)) => Ok(Kind::Float),
            Some(Type::BoolType(_)) => Ok(Kind::Bool),
            Some(Type::TextType(_)) => Ok(Kind::Text),
            _ => Err(Failure::new(format_args!(
                "{variable} is of a type that this version does not know"
            ))),
        }
    });
    kinds.collect()
}

impl Kind {
    fn read(self, text: &str) -> std::result::Result<Data, String> {
        let wrong = |what| format!("{text} is not {what}");
        match self {
            Self::Int => text.parse().map(Data::Int).map_err(|_| wrong("an integer")),
            Self::Float => match text.parse::<f64>() {
                Ok(value) if value.is_finite() => Ok(Data::Float(value)),
                _ => Err(wrong("a number")),
            },
            Self::Bool => text
                .parse()
                .map(Data::Bool)
                .map_err(|_| wrong("true or false")),
            Self::Text => Ok(Data::Text(text.to_owned())),
        }
    }
}

async fn watch(command: Watch, client: &Client, output: &Output) -> Result<()> {
    let mut follow = client.follow(command.variables);
    if let Some(interval) = command.interval {
        follow = follow.interval(interval);
    }
    let mut following = follow.await?;
    loop {
        match following.next().await? {
            News::Value {
                name,
                reading,
                is_current,
                ..
            } => {
                let json = json!({
                    "path": path_json(&name),
                    "current": reading_json(&reading),
                    "isCurrent": is_current,
                });
                let note = if is_current { "" } else { "  (no connection)" };
                output.line(&json, || line(&name, reading.value.as_ref(), note))?;
            }
            News::Lost { name, error, .. } => lost(&name, &error, output)?,
        }
    }
}

async fn watch_every(command: Watch, client: &Client, output: &Output) -> Result<()> {
    let mut follow = client.follow_every(command.variables);
    if let Some(seq) = command.after {
        follow = follow.after(seq);
    }
    let mut following = follow.await?;
    loop {
        match following.next().await? {
            EveryNews::Start(readings) => {
                for (name, reading) in readings {
                    let json = json!({
                        "path": path_json(&name),
                        "current": reading_json(&reading),
                    });
                    output.line(&json, || line(&name, reading.value.as_ref(), ""))?;
                }
            }
            EveryNews::Batch(batch) => show_batch(&batch, output)?,
            EveryNews::Gap { through_seq, .. } => {
                let json = json!({ "gap": { "throughSeq": through_seq.to_string() } });
                output.line(&json, || {
                    "(some changes are missing here; they may be in the history)".to_owned()
                })?;
            }
            EveryNews::Lost { name, error, .. } => lost(&name, &error, output)?,
        }
    }
}

fn show_batch(batch: &Batch, output: &Output) -> Result<()> {
    for change in &batch.changes {
        let Change {
            name,
            id,
            value,
            is_late,
            ..
        } = change;
        let mut current = current_json(*id, value.as_ref());
        current["seq"] = batch.seq.to_string().into();
        let json = json!({ "path": path_json(name), "current": current, "late": is_late });
        let note = if *is_late { "  (late)" } else { "" };
        output.line(&json, || line(name, value.as_ref(), note))?;
    }
    Ok(())
}

fn lost(name: &VariableRef, error: &cokuyo::ServerError, output: &Output) -> Result<()> {
    let json = json!({
        "path": path_json(name),
        "error": { "code": error.code.as_str_name(), "message": error.message },
    });
    output.line(&json, || {
        format!("{name} is no longer followed: {}", plain(&error.message))
    })
}

fn line(name: &VariableRef, value: Option<&Value>, note: &str) -> String {
    let [value, quality, time] = columns(value);
    let quality = if quality == "good" { "" } else { &quality };
    let line = format!("{time:23}  {name}  {value}  {quality}");
    format!("{}{note}", plain(line.trim_end()))
}

/// The value, its quality and its time.
pub(super) fn columns(value: Option<&Value>) -> [String; 3] {
    let Some(value) = value else {
        return [String::new(), "no value yet".to_owned(), String::new()];
    };
    let quality = match value.quality {
        Quality::Good => "good".to_owned(),
        Quality::Uncertain(reason) => with_reason("uncertain", reason),
        Quality::Bad(reason) => with_reason("bad", reason),
    };
    [value.data.to_string(), quality, time(micros(value.time))]
}

pub(super) fn with_reason(quality: &str, reason: Option<cokuyo::Reason>) -> String {
    match reason {
        Some(reason) => format!("{quality}: {}", name_of(reason.as_str_name(), "REASON_")),
        None => quality.to_owned(),
    }
}

/// `null` for a variable that was named by its id.
fn path_json(name: &VariableRef) -> Json {
    name.path().into()
}

/// A `CurrentValue` of the protocol, in its JSON.
pub(super) fn reading_json(reading: &Reading) -> Json {
    current_json(reading.id, reading.value.as_ref())
}

fn current_json(id: u64, value: Option<&Value>) -> Json {
    let mut json = json!({ "variable": id.to_string() });
    if let Some(value) = value {
        json["value"] = value_json(value);
    }
    json
}

/// A `Value` of the protocol, in its JSON.
pub(super) fn value_json(value: &Value) -> Json {
    let data = match &value.data {
        Data::Int(value) => json!({ "intValue": value.to_string() }),
        // JSON has no other way to write these.
        Data::Float(value) if value.is_nan() => json!({ "floatValue": "NaN" }),
        Data::Float(value) if value.is_infinite() => {
            let text = if *value > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            };
            json!({ "floatValue": text })
        }
        Data::Float(value) => json!({ "floatValue": value }),
        Data::Bool(value) => json!({ "boolValue": value }),
        Data::Text(value) => json!({ "textValue": value }),
    };
    let (quality, reason) = match value.quality {
        Quality::Good => ("QUALITY_GOOD", None),
        Quality::Uncertain(reason) => ("QUALITY_UNCERTAIN", reason),
        Quality::Bad(reason) => ("QUALITY_BAD", reason),
    };
    let mut json = json!({
        "data": data,
        "sourceTimeUs": micros(value.time).to_string(),
        "quality": quality,
    });
    if let Some(reason) = reason {
        json["reason"] = reason.as_str_name().into();
    }
    json
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_read_as_the_type_of_its_variable() {
        assert_eq!(Kind::Int.read("-5"), Ok(Data::Int(-5)));
        assert_eq!(Kind::Float.read("1200"), Ok(Data::Float(1200.0)));
        assert_eq!(Kind::Bool.read("true"), Ok(Data::Bool(true)));
        assert_eq!(Kind::Text.read("true"), Ok(Data::Text("true".to_owned())));
        for (kind, text) in [
            (Kind::Int, "1.5"),
            (Kind::Float, "fast"),
            (Kind::Float, "NaN"),
            (Kind::Bool, "1"),
        ] {
            assert!(kind.read(text).is_err(), "{kind:?} {text}");
        }
    }

    #[test]
    fn digits_alone_are_an_id() {
        assert_eq!(read_variable("12"), Ok(VariableRef::Id(12)));
        assert_eq!(read_variable("/12"), Ok(VariableRef::from("/12")));
    }

    #[test]
    fn a_duration_has_its_unit() {
        assert_eq!(read_duration("5m"), Ok(Duration::from_secs(300)));
        assert_eq!(read_duration("1500ms"), Ok(Duration::from_millis(1500)));
        assert!(read_duration("5").is_err());
        assert!(read_duration("-5s").is_err());
    }
}
