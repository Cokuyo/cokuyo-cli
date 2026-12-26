//! The YAML file that has views.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cokuyo::api::view_element::Place;
use cokuyo::api::{View, ViewBinding, ViewBox, ViewElement, ViewEnd, ViewPath, ViewPoint};
use serde::{Deserialize, Serialize};
use serde_saphyr::FlowSeq;

use crate::commands::definitions::{Fields, fields, to_fields};
use crate::error::{Failure, Result};

/// Everything that a file has.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Drawn {
    /// Each view, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) views: BTreeMap<String, Drawing>,
}

/// A view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Drawing {
    /// Its width and its height.
    #[serde(default = "usual_size")]
    pub(crate) size: FlowSeq<[u32; 2]>,
    /// Nothing in it moves, such as a fan that turns.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) still: bool,
    /// From back to front.
    #[serde(default)]
    elements: Vec<Element>,
}

/// The size of a new view, as the server has it.
const fn usual_size() -> FlowSeq<[u32; 2]> {
    FlowSeq([1920, 1080])
}

/// A widget, with `at` and `size`, or a connector, with `from` and `to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Element {
    /// Only so that a connector can name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<u32>,
    r#type: String,
    /// The version of its settings.
    #[serde(default = "first", skip_serializing_if = "is_first")]
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<FlowSeq<[i32; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<FlowSeq<[u32; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<End>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<End>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    corners: Vec<FlowSeq<[i32; 2]>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settings: Fields,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    variables: BTreeMap<String, Variables>,
    /// The view that it leads to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<Named>,
    /// The image or the symbol that it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    graphic: Option<Named>,
}

const fn first() -> u32 {
    1
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives it so")]
fn is_first(version: &u32) -> bool {
    *version == first()
}

/// An end of a connector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct End {
    /// The widget that it is joined to. `at` is then from its corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    element: Option<u32>,
    at: FlowSeq<[i32; 2]>,
}

/// What an element has for one thing, which for some types may be several.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Variables {
    One(Named),
    Several(Vec<Named>),
}

/// The path of a variable or the name of a view, an image or a symbol or, for one that
/// cannot be seen or was removed, its id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Named {
    Id(u64),
    Name(String),
}

impl Variables {
    fn all(&self) -> &[Named] {
        match self {
            Self::One(one) => std::slice::from_ref(one),
            Self::Several(all) => all,
        }
    }
}

impl Named {
    fn of(id: u64, names: &HashMap<u64, String>) -> Self {
        names
            .get(&id)
            .map_or(Self::Id(id), |name| Self::Name(name.clone()))
    }

    pub(crate) fn id(&self, ids: &HashMap<String, u64>) -> Option<u64> {
        match self {
            Self::Id(id) => Some(*id),
            Self::Name(name) => ids.get(name).copied(),
        }
    }

    fn name(&self) -> Option<&str> {
        match self {
            Self::Id(_) => None,
            Self::Name(name) => Some(name),
        }
    }
}

/// What an element can name: the ids by their names, or the names by their ids.
#[derive(Debug, Default)]
pub(crate) struct Known<K, T> {
    /// The paths of the variables.
    pub(crate) paths: HashMap<K, T>,
    pub(crate) views: HashMap<K, T>,
    /// The images and the symbols.
    pub(crate) graphics: HashMap<K, T>,
}

/// The ids of the variables of a view.
pub(crate) fn variables_of(view: &View) -> impl Iterator<Item = u64> {
    let bindings = view.elements.iter().flat_map(|element| &element.bindings);
    bindings.map(|binding| binding.variable)
}

impl Drawing {
    /// What a view has now, with names instead of ids.
    pub(crate) fn of(view: &View, names: &Known<u64, String>) -> Result<Self> {
        let elements = view.elements.iter();
        let elements = elements.map(|element| Element::of(element, names));
        let elements = elements.collect::<Result<_>>();
        let drawing = Self {
            size: FlowSeq([view.width, view.height]),
            still: view.is_still,
            elements: elements
                .map_err(|failure| Failure::new(format_args!("{}: {failure}", view.name)))?,
        };
        Ok(drawing.simplest())
    }

    /// Without the ids that no connector names, and with each variable in the one way that
    /// [`Drawing::of`] writes it.
    pub(crate) fn simplest(mut self) -> Self {
        let ends = self.elements.iter();
        let ends = ends.flat_map(|element| [&element.from, &element.to]);
        let joined: BTreeSet<_> = ends.flatten().filter_map(|end| end.element).collect();
        for element in &mut self.elements {
            element.id = element.id.filter(|id| joined.contains(id));
            element
                .variables
                .retain(|_, variables| !variables.all().is_empty());
            for variables in element.variables.values_mut() {
                if let [one] = variables.all() {
                    *variables = Variables::One(one.clone());
                }
            }
        }
        self
    }

    /// The paths of its variables.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        let variables = self.elements.iter().flat_map(|one| one.variables.values());
        variables.flat_map(Variables::all).filter_map(Named::name)
    }

    /// The names of the views that it leads to.
    pub(crate) fn views(&self) -> impl Iterator<Item = &str> {
        let views = self.elements.iter().filter_map(|one| one.view.as_ref());
        views.filter_map(Named::name)
    }

    /// What an element is, to say which one is wrong.
    pub(crate) fn element(&self, position: usize) -> Option<String> {
        let element = self.elements.get(position)?;
        Some(format!("element {} ({})", position + 1, element.r#type))
    }

    /// Its elements, with ids instead of names. One that leads to a view that is not known
    /// leads nowhere.
    pub(crate) fn to_api(&self, ids: &Known<String, u64>) -> Result<Vec<ViewElement>> {
        let given: BTreeSet<_> = self.elements.iter().filter_map(|one| one.id).collect();
        let mut free = (1..=u32::MAX).filter(|id| !given.contains(id));
        let elements = self.elements.iter().enumerate().map(|(position, element)| {
            let id = element.id.or_else(|| free.next()).unwrap_or_default();
            element.to_api(id, ids).map_err(|failure| {
                let what = self.element(position).unwrap_or_default();
                Failure::new(format_args!("{what}: {failure}"))
            })
        });
        elements.collect()
    }
}

impl Element {
    fn of(element: &ViewElement, names: &Known<u64, String>) -> Result<Self> {
        let mut variables: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for ViewBinding { key, variable } in &element.bindings {
            let named = Named::of(*variable, &names.paths);
            variables.entry(key.clone()).or_default().push(named);
        }
        let variables = variables.into_iter();
        let mut told = Self {
            id: Some(element.id),
            r#type: element.r#type.clone(),
            version: element.settings_version,
            at: None,
            size: None,
            from: None,
            to: None,
            corners: Vec::new(),
            settings: fields(&element.settings)?,
            variables: variables
                .map(|(key, all)| (key, Variables::Several(all)))
                .collect(),
            view: element.view.map(|id| Named::of(id, &names.views)),
            graphic: element.graphic.map(|id| Named::of(id, &names.graphics)),
        };
        match &element.place {
            Some(Place::Box(place)) => {
                told.at = Some(FlowSeq([place.x, place.y]));
                told.size = Some(FlowSeq([place.width, place.height]));
            }
            Some(Place::Path(path)) => {
                told.from = Some(End::of(&path.from.unwrap_or_default()));
                told.to = Some(End::of(&path.to.unwrap_or_default()));
                told.corners = path.corners.iter().map(|corner| pair(*corner)).collect();
            }
            _ => {
                let why = "has a place of a later release; update this command";
                return Err(Failure::new(format_args!("the {} {why}", told.r#type)));
            }
        }
        Ok(told)
    }

    fn to_api(&self, id: u32, ids: &Known<String, u64>) -> Result<ViewElement> {
        let mut bindings = Vec::new();
        for (key, variables) in &self.variables {
            for named in variables.all() {
                let variable = named.id(&ids.paths).ok_or_else(|| {
                    let path = named.name().unwrap_or_default();
                    Failure::new(format_args!("there is no variable {path}"))
                })?;
                bindings.push(ViewBinding {
                    key: key.clone(),
                    variable,
                });
            }
        }
        let graphic = self.graphic.as_ref().map(|graphic| {
            graphic.id(&ids.graphics).ok_or_else(|| {
                let name = graphic.name().unwrap_or_default();
                Failure::new(format_args!("there is no image or symbol {name}"))
            })
        });
        Ok(ViewElement {
            id,
            r#type: self.r#type.clone(),
            settings_version: self.version,
            settings: to_fields(&self.settings),
            bindings,
            view: self.view.as_ref().and_then(|view| view.id(&ids.views)),
            graphic: graphic.transpose()?,
            place: Some(self.place()?),
        })
    }

    fn place(&self) -> Result<Place> {
        match (&self.at, &self.size, &self.from, &self.to) {
            (Some(FlowSeq([x, y])), Some(FlowSeq([width, height])), None, None)
                if self.corners.is_empty() =>
            {
                Ok(Place::Box(ViewBox {
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                }))
            }
            (None, None, Some(from), Some(to)) => Ok(Place::Path(ViewPath {
                from: Some(from.to_api()),
                to: Some(to.to_api()),
                corners: self.corners.iter().map(point).collect(),
            })),
            _ => Err(Failure::new(
                "it has either at and size, or from and to, with its corners",
            )),
        }
    }
}

impl End {
    fn of(end: &ViewEnd) -> Self {
        Self {
            element: end.element,
            at: pair(end.point.unwrap_or_default()),
        }
    }

    fn to_api(&self) -> ViewEnd {
        ViewEnd {
            element: self.element,
            point: Some(point(&self.at)),
        }
    }
}

fn pair(point: ViewPoint) -> FlowSeq<[i32; 2]> {
    FlowSeq([point.x, point.y])
}

fn point(FlowSeq([x, y]): &FlowSeq<[i32; 2]>) -> ViewPoint {
    ViewPoint { x: *x, y: *y }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OVENS: &str = "\
views:
  Ovens:
    size: [800, 600]
    still: true
    elements:
      - {type: text, at: [0, -5], size: [80, 20], settings: {text: '12', bold: true}}
      - id: 1
        type: tank
        version: 2
        at: [10, 20]
        size: [100, 200]
        settings: {decimals: 1.5}
        variables: {level: /north/level, more: [/north/a, 77]}
      - type: pipe
        from: {element: 1, at: [100, 50]}
        to: {at: [400, 70]}
        corners: [[300, 70]]
      - {type: link, at: [1, 1], size: [9, 9], view: Pumps}
      - {type: symbol, at: [1, 1], size: [9, 9], graphic: Hopper}
";

    fn read(yaml: &str) -> std::result::Result<Drawn, String> {
        serde_saphyr::from_str(yaml).map_err(|error| error.to_string())
    }

    fn turned(names: &HashMap<String, u64>) -> HashMap<u64, String> {
        let names = names.iter();
        names.map(|(name, id)| (*id, name.clone())).collect()
    }

    #[test]
    fn a_view_comes_back_as_it_was_written() {
        let drawn = read(OVENS).expect("read");
        let ovens = &drawn.views["Ovens"];
        let paths = ["/north/level", "/north/a"].map(str::to_owned);
        let paths = HashMap::from_iter(paths.into_iter().zip([5, 6]));
        let views = HashMap::from([("Pumps".to_owned(), 9)]);
        let graphics = HashMap::from([("Hopper".to_owned(), 8)]);
        let names = Known {
            paths: turned(&paths),
            views: turned(&views),
            graphics: turned(&graphics),
        };
        let ids = Known {
            paths,
            views,
            graphics,
        };
        let elements = ovens.to_api(&ids).expect("whole");
        let ids: Vec<_> = elements.iter().map(|element| element.id).collect();
        assert_eq!(ids, [2, 1, 3, 4, 5], "the one that is given is kept");
        assert_eq!((elements[3].view, elements[4].graphic), (Some(9), Some(8)));
        let view = View {
            width: 800,
            height: 600,
            is_still: true,
            elements,
            ..Default::default()
        };
        assert_eq!(variables_of(&view).collect::<Vec<_>>(), [5, 6, 77]);
        let views = Drawing::of(&view, &names).expect("known");
        let views = BTreeMap::from([("Ovens".to_owned(), views)]);
        assert_eq!(Drawn { views }, drawn);
        let written = serde_saphyr::to_string(&drawn).expect("written");
        assert_eq!(read(&written).expect("read"), drawn, "{written}");
        assert!(written.contains("at: [10, 20]\n"), "{written}");
        assert!(written.contains("- [300, 70]\n"), "{written}");
    }

    #[test]
    fn two_ways_to_write_the_same_are_the_same() {
        let one =
            "views: {A: {elements: [{type: x, at: [0, 0], size: [1, 1], variables: {a: /b}}]}}";
        let other = one
            .replace("{type", "{id: 7, type")
            .replace("/b}", "[/b], c: []}");
        let simplest = |yaml: &str| {
            let mut drawn = read(yaml).expect("read");
            drawn.views.remove("A").expect("it is there").simplest()
        };
        assert_eq!(simplest(one), simplest(&other));
        assert_eq!(simplest(one).size, usual_size());
    }

    #[test]
    fn what_is_not_understood_is_said() {
        for wrong in [
            "view: {}",
            "views: {A: {elements: [{at: [0, 0], size: [1, 1]}]}}",
            "views: {A: {elements: [{type: x, at: [0], size: [1, 1]}]}}",
            "views: {A: {elements: [{type: x, at: [0, 0], size: [-1, 1]}]}}",
            "views: {A: {elements: [{type: x, position: [0, 0]}]}}",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        for place in ["at: [0, 0]", "at: [0, 0], size: [1, 1], to: {at: [2, 2]}"] {
            let yaml = format!("views: {{A: {{elements: [{{type: x, {place}}}]}}}}");
            let drawn = read(&yaml).expect("read");
            let refused = drawn.views["A"].to_api(&Known::default());
            let why = refused.expect_err("it has no place").to_string();
            assert!(why.starts_with("element 1 (x): "), "{why}");
        }
    }
}
