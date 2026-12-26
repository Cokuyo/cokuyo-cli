//! The YAML file that has images and symbols, next to their files.

use std::collections::BTreeMap;

use cokuyo::api::symbol_action::Does as Done;
use cokuyo::api::symbol_case::When;
use cokuyo::api::{self, SymbolColors, SymbolDatumKind, SymbolSide};
use serde::{Deserialize, Serialize};
use serde_saphyr::FlowSeq;

use crate::error::{Failure, Result};

/// Everything that a file has.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pictures {
    /// Each image and symbol, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) graphics: BTreeMap<String, Picture>,
}

/// An image, or a symbol when it says what its parts do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Picture {
    /// From the folder of the YAML.
    pub(crate) file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) symbol: Option<Symbol>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Symbol {
    #[serde(default)]
    colors: Colors,
    #[serde(default)]
    data: Vec<Datum>,
    #[serde(default)]
    actions: Vec<Action>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Colors {
    #[default]
    Theme,
    Own,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Datum {
    key: String,
    name: String,
    kinds: FlowSeq<Vec<Kind>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Int,
    Float,
    Bool,
    Text,
    Option,
}

/// What a part does. It has exactly one of the last seven.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Action {
    part: String,
    datum: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fill: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn: Option<Turn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spin: Option<Spin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    r#move: Option<Move>,
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<Vec<Case>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    write: Option<Write>,
}

/// When a value is one of some: `is` for a bool, `text` for a text, or a range.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Case {
    #[serde(skip_serializing_if = "Option::is_none")]
    is: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<f64>,
    /// Only for a color.
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Color {
    cases: Vec<Case>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    otherwise: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fill {
    empty_at: f64,
    full_at: f64,
    #[serde(default)]
    from: Side,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Side {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    from: f64,
    to: f64,
    /// In degrees.
    from_angle: f64,
    to_angle: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    center: Option<FlowSeq<[f64; 2]>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spin {
    cases: Vec<Case>,
    #[serde(default, skip_serializing_if = "is_not")]
    counterclockwise: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    center: Option<FlowSeq<[f64; 2]>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Move {
    from: f64,
    to: f64,
    #[serde(default)]
    right: f64,
    #[serde(default)]
    down: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decimals: Option<u32>,
    #[serde(default, skip_serializing_if = "is_not")]
    without_unit: bool,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives it so")]
const fn is_not(is_it: &bool) -> bool {
    !*is_it
}

impl Symbol {
    pub(crate) fn of(symbol: &api::Symbol) -> Result<Self> {
        let data = symbol.data.iter().map(|datum| {
            Ok(Datum {
                key: datum.key.clone(),
                name: datum.name.clone(),
                kinds: FlowSeq(datum.kinds().map(kind).collect::<Result<_>>()?),
            })
        });
        Ok(Self {
            colors: match symbol.colors() {
                SymbolColors::Own => Colors::Own,
                _ => Colors::Theme,
            },
            data: data.collect::<Result<_>>()?,
            actions: symbol.actions.iter().map(action).collect::<Result<_>>()?,
        })
    }

    pub(crate) fn to_api(&self) -> Result<api::Symbol> {
        let colors = match self.colors {
            Colors::Theme => SymbolColors::Theme,
            Colors::Own => SymbolColors::Own,
        };
        let data = self.data.iter().map(|datum| api::SymbolDatum {
            key: datum.key.clone(),
            name: datum.name.clone(),
            kinds: datum
                .kinds
                .0
                .iter()
                .map(|kind| kind.to_api().into())
                .collect(),
        });
        let actions = self.actions.iter().enumerate().map(|(position, action)| {
            let wrong = |why| Failure::new(format_args!("action {}: {why}", position + 1));
            Ok(api::SymbolAction {
                part: action.part.clone(),
                datum: action.datum.clone(),
                does: Some(action.does().map_err(wrong)?),
            })
        });
        Ok(api::Symbol {
            colors: colors.into(),
            data: data.collect(),
            actions: actions.collect::<Result<_>>()?,
        })
    }
}

fn later(what: &str) -> Failure {
    Failure::new(format_args!(
        "it has {what} of a later release; update this command"
    ))
}

fn kind(kind: SymbolDatumKind) -> Result<Kind> {
    Ok(match kind {
        SymbolDatumKind::Int => Kind::Int,
        SymbolDatumKind::Float => Kind::Float,
        SymbolDatumKind::Bool => Kind::Bool,
        SymbolDatumKind::Text => Kind::Text,
        SymbolDatumKind::Option => Kind::Option,
        _ => return Err(later("a kind of datum")),
    })
}

impl Kind {
    const fn to_api(self) -> SymbolDatumKind {
        match self {
            Self::Int => SymbolDatumKind::Int,
            Self::Float => SymbolDatumKind::Float,
            Self::Bool => SymbolDatumKind::Bool,
            Self::Text => SymbolDatumKind::Text,
            Self::Option => SymbolDatumKind::Option,
        }
    }
}

fn action(given: &api::SymbolAction) -> Result<Action> {
    let mut action = Action {
        part: given.part.clone(),
        datum: given.datum.clone(),
        ..Action::default()
    };
    match given.does.as_ref().ok_or_else(|| later("an action"))? {
        Done::Color(color) => {
            let cases = color.cases.iter().map(|one| {
                let case = one.case.as_ref().ok_or_else(|| later("a case"))?;
                Ok(Case {
                    color: Some(one.color.clone()),
                    ..Case::of(case)?
                })
            });
            action.color = Some(Color {
                cases: cases.collect::<Result<_>>()?,
                otherwise: color.otherwise.clone(),
            });
        }
        Done::Fill(fill) => {
            action.fill = Some(Fill {
                empty_at: fill.empty_at,
                full_at: fill.full_at,
                from: match fill.from() {
                    SymbolSide::Top => Side::Top,
                    SymbolSide::Left => Side::Left,
                    SymbolSide::Right => Side::Right,
                    _ => Side::Bottom,
                },
            });
        }
        Done::Turn(turn) => {
            action.turn = Some(Turn {
                from: turn.from,
                to: turn.to,
                from_angle: turn.from_angle,
                to_angle: turn.to_angle,
                center: turn.center.map(|center| FlowSeq([center.x, center.y])),
            });
        }
        Done::Spin(spin) => {
            action.spin = Some(Spin {
                cases: spin.cases.iter().map(Case::of).collect::<Result<_>>()?,
                counterclockwise: spin.is_counterclockwise,
                center: spin.center.map(|center| FlowSeq([center.x, center.y])),
            });
        }
        Done::Move(one) => {
            action.r#move = Some(Move {
                from: one.from,
                to: one.to,
                right: one.right,
                down: one.down,
            });
        }
        Done::Show(show) => {
            action.show = Some(show.cases.iter().map(Case::of).collect::<Result<_>>()?);
        }
        Done::Write(write) => {
            action.write = Some(Write {
                decimals: write.decimals,
                without_unit: write.without_unit,
            });
        }
        _ => return Err(later("an action")),
    }
    Ok(action)
}

impl Action {
    fn does(&self) -> Result<Done> {
        let color = self.color.as_ref().map(Color::to_api).transpose()?;
        let spin = self.spin.as_ref().map(Spin::to_api).transpose()?;
        let show = self.show.as_ref().map(|all| cases(all)).transpose()?;
        let mut all = [
            color.map(Done::Color),
            self.fill.as_ref().map(|fill| Done::Fill(fill.to_api())),
            self.turn.as_ref().map(|turn| Done::Turn(turn.to_api())),
            spin.map(Done::Spin),
            self.r#move.as_ref().map(|one| Done::Move(one.to_api())),
            show.map(|cases| Done::Show(api::SymbolShow { cases })),
            self.write.as_ref().map(|write| Done::Write(write.to_api())),
        ]
        .into_iter()
        .flatten();
        match (all.next(), all.next()) {
            (Some(one), None) => Ok(one),
            _ => Err(Failure::new(
                "it needs one of color, fill, turn, spin, move, show or write",
            )),
        }
    }
}

impl Color {
    fn to_api(&self) -> Result<api::SymbolColor> {
        let cases = self.cases.iter().map(|case| {
            let color = case.color.clone();
            Ok(api::SymbolColorCase {
                color: color.ok_or_else(|| Failure::new("a case of a color needs its color"))?,
                case: Some(case.to_api()?),
            })
        });
        Ok(api::SymbolColor {
            cases: cases.collect::<Result<_>>()?,
            otherwise: self.otherwise.clone(),
        })
    }
}

impl Fill {
    fn to_api(&self) -> api::SymbolFill {
        let from = match self.from {
            Side::Bottom => SymbolSide::Bottom,
            Side::Top => SymbolSide::Top,
            Side::Left => SymbolSide::Left,
            Side::Right => SymbolSide::Right,
        };
        api::SymbolFill {
            empty_at: self.empty_at,
            full_at: self.full_at,
            from: from.into(),
        }
    }
}

impl Turn {
    fn to_api(&self) -> api::SymbolTurn {
        api::SymbolTurn {
            from: self.from,
            to: self.to,
            from_angle: self.from_angle,
            to_angle: self.to_angle,
            center: self.center.as_ref().map(point),
        }
    }
}

impl Spin {
    fn to_api(&self) -> Result<api::SymbolSpin> {
        Ok(api::SymbolSpin {
            cases: cases(&self.cases)?,
            is_counterclockwise: self.counterclockwise,
            center: self.center.as_ref().map(point),
        })
    }
}

impl Move {
    const fn to_api(&self) -> api::SymbolMove {
        api::SymbolMove {
            from: self.from,
            to: self.to,
            right: self.right,
            down: self.down,
        }
    }
}

impl Write {
    const fn to_api(&self) -> api::SymbolWrite {
        api::SymbolWrite {
            decimals: self.decimals,
            without_unit: self.without_unit,
        }
    }
}

fn point(FlowSeq([x, y]): &FlowSeq<[f64; 2]>) -> api::SymbolPoint {
    api::SymbolPoint { x: *x, y: *y }
}

fn cases(all: &[Case]) -> Result<Vec<api::SymbolCase>> {
    if all.iter().any(|case| case.color.is_some()) {
        return Err(Failure::new("only the cases of a color have one"));
    }
    all.iter().map(Case::to_api).collect()
}

impl Case {
    fn of(case: &api::SymbolCase) -> Result<Self> {
        Ok(match case.when.as_ref().ok_or_else(|| later("a case"))? {
            When::Toggle(is) => Self {
                is: Some(*is),
                ..Self::default()
            },
            When::Text(text) => Self {
                text: Some(text.clone()),
                ..Self::default()
            },
            When::Range(range) => Self {
                from: range.from,
                to: range.to,
                ..Self::default()
            },
            _ => return Err(later("a case")),
        })
    }

    fn to_api(&self) -> Result<api::SymbolCase> {
        let when = match (self.is, &self.text, self.from, self.to) {
            (Some(is), None, None, None) => When::Toggle(is),
            (None, Some(text), None, None) => When::Text(text.clone()),
            (None, None, from, to) if from.or(to).is_some() => {
                When::Range(api::SymbolRange { from, to })
            }
            _ => {
                return Err(Failure::new(
                    "a case has either is, or text, or from and to",
                ));
            }
        };
        Ok(api::SymbolCase { when: Some(when) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOPPER: &str = "\
graphics:
  Hopper:
    file: hopper.svg
    symbol:
      colors: own
      data:
        - {key: weight, name: Weight, kinds: [int, float]}
        - {key: state, name: State, kinds: [bool, option]}
      actions:
        - {part: level, datum: weight, fill: {empty_at: 0, full_at: 500, from: left}}
        - {part: needle, datum: weight, turn: {from: 0, to: 10, from_angle: -45, to_angle: 45, center: [5, 6.5]}}
        - {part: lid, datum: weight, move: {from: 0, to: 1, right: 20}}
        - {part: label, datum: weight, write: {decimals: 1}}
        - part: motor
          datum: state
          color: {cases: [{is: true, color: full}, {text: jam, color: '#1f4e79'}], otherwise: line}
        - {part: fan, datum: weight, spin: {cases: [{from: 1}], counterclockwise: true}}
        - {part: steam, datum: weight, show: [{from: 5, to: 9}]}
  Photo: {file: photo.jpg}
";

    fn read(yaml: &str) -> Pictures {
        serde_saphyr::from_str(yaml).expect("read")
    }

    #[test]
    fn a_symbol_comes_back_as_it_was_written() {
        let pictures = read(HOPPER);
        assert_eq!(pictures.graphics["Photo"].symbol, None);
        let symbol = pictures.graphics["Hopper"].symbol.as_ref();
        let symbol = symbol.expect("a symbol");
        let given = symbol.to_api().expect("whole");
        assert_eq!(given.actions.len(), 7);
        assert_eq!(&Symbol::of(&given).expect("known"), symbol);
        let written = serde_saphyr::to_string(&pictures).expect("written");
        assert_eq!(read(&written), pictures, "{written}");
    }

    #[test]
    fn what_is_not_understood_is_said() {
        for wrong in [
            "",
            "fill: {empty_at: 0, full_at: 1}, write: {}",
            "show: [{}]",
            "show: [{is: true, from: 1}]",
            "show: [{is: true, color: red}]",
            "color: {cases: [{is: true}]}",
        ] {
            let action = format!("{{part: a, datum: b, {wrong}}}");
            let yaml = format!("graphics: {{A: {{file: a.svg, symbol: {{actions: [{action}]}}}}}}");
            let pictures = read(&yaml);
            let symbol = pictures.graphics["A"].symbol.as_ref();
            let refused = symbol.expect("a symbol").to_api().expect_err("refused");
            assert!(refused.to_string().starts_with("action 1: "), "{refused}");
        }
    }
}
