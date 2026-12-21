//! Offsets count UTF-16 code units.
use crate::page::Page;
use document::Document;
use script::{Arg, Script};
use serde_json::{Value, json};

/// A rectangle in the view's pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    /// From the window's CSS pixels.
    fn of(corners: (f64, f64, f64, f64), scale: f32) -> Self {
        let (x0, y0, x1, y1) = corners;
        Self {
            left: x0 as f32 * scale,
            top: y0 as f32 * scale,
            width: (x1 - x0) as f32 * scale,
            height: (y1 - y0) as f32 * scale,
        }
    }

    fn around(self, other: Self) -> Self {
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        let right = (self.left + self.width).max(other.left + other.width);
        let bottom = (self.top + self.height).max(other.top + other.height);
        Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
        }
    }

    fn json(&self) -> Value {
        json!([self.left, self.top, self.width, self.height])
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    /// The page's number for it, which [`Handle::fill`](crate::Handle::fill) goes by.
    pub id: u32,
    /// Its `type`, or `textarea`.
    pub kind: String,
    /// What its `inputmode`, `autocomplete`, `enterkeyhint` and `autocapitalize` say, if anything.
    pub mode: String,
    pub autocomplete: String,
    pub enter: String,
    pub capitalize: String,
    /// With anything being composed in it.
    pub text: String,
    pub anchor: u32,
    pub focus: u32,
    pub composing: Option<(u32, u32)>,
    pub area: Area,
    pub caret: Area,
    /// Each UTF-16 unit's, unless the text is a password's or long.
    pub characters: Vec<Area>,
    pub others: Vec<Other>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Other {
    pub id: u32,
    pub kind: String,
    pub autocomplete: String,
    pub text: String,
    pub area: Area,
}

impl Field {
    /// For apps that take it whole: the fields by these names, areas as `[left, top, width, height]` and `composing`
    /// as `[start, end]` or null.
    pub fn to_json(&self) -> String {
        let others: Vec<Value> = self
            .others
            .iter()
            .map(|o| {
                json!({
                    "id": o.id,
                    "kind": o.kind,
                    "autocomplete": o.autocomplete,
                    "text": o.text,
                    "area": o.area.json(),
                })
            })
            .collect();
        json!({
            "id": self.id,
            "kind": self.kind,
            "mode": self.mode,
            "autocomplete": self.autocomplete,
            "enter": self.enter,
            "capitalize": self.capitalize,
            "text": self.text,
            "anchor": self.anchor,
            "focus": self.focus,
            "composing": self.composing.map(|(start, end)| [start, end]),
            "area": self.area.json(),
            "caret": self.caret.json(),
            "characters": self.characters.iter().map(Area::json).collect::<Vec<_>>(),
            "others": others,
        })
        .to_string()
    }

    fn selected_area(&self) -> Area {
        let (start, end) = (self.anchor.min(self.focus), self.anchor.max(self.focus));
        let selected = self
            .characters
            .get(start as usize..end as usize)
            .unwrap_or_default();
        selected
            .iter()
            .copied()
            .reduce(Area::around)
            .unwrap_or(self.caret)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Insert(String),
    /// The caret this far into the text.
    Compose(String, u32),
    EndCompose,
    /// Deletes this many units before the selection and after it.
    DeleteAround(u32, u32),
    /// The anchor, then the focus.
    Select(u32, u32),
    Replace(u32, u32, String),
    SetText(String),
    Copy,
    Cut,
    Paste(String),
    SelectAll,
    /// The keyboard's action key.
    Action,
}

impl Edit {
    /// To `hostEdit` in `dom/src/fields.ts`, as a name, two numbers and a text.
    pub(crate) fn send(&self, script: &Script) {
        let (name, a, b, text) = match self {
            Edit::Insert(text) => ("insert", 0, 0, text.as_str()),
            Edit::Compose(text, caret) => ("compose", *caret, 0, text.as_str()),
            Edit::EndCompose => ("endCompose", 0, 0, ""),
            Edit::DeleteAround(before, after) => ("deleteAround", *before, *after, ""),
            Edit::Select(anchor, focus) => ("select", *anchor, *focus, ""),
            Edit::Replace(start, end, text) => ("replace", *start, *end, text.as_str()),
            Edit::SetText(text) => ("setText", 0, 0, text.as_str()),
            Edit::Copy => ("copy", 0, 0, ""),
            Edit::Cut => ("cut", 0, 0, ""),
            Edit::Paste(text) => ("paste", 0, 0, text.as_str()),
            Edit::SelectAll => ("selectAll", 0, 0, ""),
            Edit::Action => ("action", 0, 0, ""),
        };
        let args = [
            Arg::Text(name),
            Arg::Number(a as f64),
            Arg::Number(b as f64),
            Arg::Text(text),
        ];
        script.call(c"hostEdit", &args);
    }
}

#[derive(Default)]
pub struct Fields {
    /// Without what changes as it is typed in.
    focused: Option<Field>,
    told: Option<Field>,
}

impl Fields {
    /// `others` as the page gives them: a line each, with a number, a type and what `autocomplete` says, between tabs.
    pub fn focus(&mut self, field: Option<Field>, others: &str) {
        self.focused = field.map(|mut field| {
            field.others = others
                .lines()
                .filter_map(|line| {
                    let mut parts = line.split('\t');
                    Some(Other {
                        id: parts.next()?.parse().ok()?,
                        kind: parts.next()?.into(),
                        autocomplete: parts.next().unwrap_or_default().into(),
                        ..Default::default()
                    })
                })
                .collect();
            field
        });
    }

    fn current(&self, document: &mut Document) -> Option<Field> {
        let mut field = self.focused.clone()?;
        let state = document.field_state(field.id)?;
        let scale = document.scale();
        field.text = state.value;
        (field.anchor, field.focus) = (state.anchor as u32, state.focus as u32);
        field.composing = state
            .composing
            .map(|(start, end)| (start as u32, end as u32));
        if let Some(boxes) = document.field_boxes(field.id) {
            let area = |r: kurbo::Rect| Area::of((r.x0, r.y0, r.x1, r.y1), scale);
            field.area = area(boxes.area);
            field.caret = area(boxes.caret);
            field.characters = boxes.characters.into_iter().map(area).collect();
        }
        for other in &mut field.others {
            other.text = document
                .field_state(other.id)
                .map(|s| s.value)
                .unwrap_or_default();
            let r = document.rect(other.id);
            other.area = Area::of((r.x0, r.y0, r.x1, r.y1), scale);
        }
        Some(field)
    }
}

pub fn tell(page: &mut Page) {
    let field = page.fields.current(&mut page.document);
    if field != page.fields.told {
        page.app.on_field(field.as_ref());
        page.fields.told = field;
    }
}

pub fn show_menu(page: &mut Page, shows: bool) {
    tell(page);
    let beside = page
        .fields
        .told
        .as_ref()
        .filter(|_| shows)
        .map(Field::selected_area);
    page.app.on_edit_menu(beside);
}
