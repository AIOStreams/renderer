//! Offsets count UTF-16 code units.
use crate::Document;
use crate::measure::box_to_window;
use blitz_dom::BaseDocument;
use blitz_dom::node::TextInputData;
use blitz_traits::node_id::NodeId;
use kurbo::{Affine, Rect};
use parley::{Affinity, BoundingBox, Cursor};

pub enum Edit<'a> {
    Insert(&'a str),
    /// The caret this far into the text.
    Compose(&'a str, usize),
    EndCompose,
    Delete {
        forward: bool,
        word: bool,
    },
    Move {
        to: To,
        extend: bool,
    },
    Select {
        anchor: usize,
        focus: usize,
    },
    SelectAll,
    /// In the window's CSS pixels.
    Point {
        x: f32,
        y: f32,
        pick: Pick,
    },
}

#[derive(Clone, Copy)]
pub enum To {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Start,
    End,
}

#[derive(Clone, Copy)]
pub enum Pick {
    Caret,
    Word,
    Extend,
}

pub struct FieldState {
    /// With anything being composed in it.
    pub value: String,
    pub anchor: usize,
    pub focus: usize,
    pub composing: Option<(usize, usize)>,
}

/// In the window's CSS pixels.
pub struct FieldBoxes {
    pub area: Rect,
    pub caret: Rect,
    /// Each UTF-16 unit's, unless the value is masked or long.
    pub characters: Vec<Rect>,
}

const MOST_CHARACTERS: usize = 2000;

fn input(doc: &BaseDocument, id: NodeId) -> Option<&TextInputData> {
    doc.get_node(id)?.element_data()?.text_input_data()
}

fn utf16_at(text: &str, byte: usize) -> usize {
    text.get(..byte)
        .map_or(0, |before| before.encode_utf16().count())
}

fn byte_at(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (byte, c) in text.char_indices() {
        if units >= utf16 {
            return byte;
        }
        units += c.len_utf16();
    }
    text.len()
}

fn text_origin(doc: &BaseDocument, id: NodeId) -> Option<(f64, f64)> {
    let node = doc.get_node(id)?;
    let layout = node.final_layout();
    let input = node.element_data()?.text_input_data()?;
    let shift = input.content_box_subpixel_offset;
    let (across, down) = match input.is_multiline {
        true => (0.0, input.scroll_offset),
        false => (input.scroll_offset, 0.0),
    };
    let centring = input.vertical_centering_offset(layout.content_box_height());
    let x = layout.border.left + layout.padding.left + shift.x - across;
    let y = layout.border.top + layout.padding.top + centring + shift.y - down;
    Some((x as f64, y as f64))
}

impl Document {
    /// Whether its text changed, counting what is being composed.
    pub fn edit(&mut self, number: u32, edit: Edit) -> bool {
        let Some(id) = self.id(number) else {
            return false;
        };
        let mut to_text = None;
        if let Edit::Point { .. } = edit {
            self.settle();
            let (Some(to_window), Some(origin)) =
                (box_to_window(&self.doc, id), text_origin(&self.doc, id))
            else {
                return false;
            };
            to_text = Some((to_window * Affine::translate(origin)).inverse());
        }
        let Some(before) = input(&self.doc, id).map(|i| i.editor.raw_text().to_owned()) else {
            return false;
        };
        self.doc.with_text_input(id, |mut driver| {
            let text = driver.editor().raw_text();
            match edit {
                Edit::Insert(insert) => {
                    driver.clear_compose();
                    driver.insert_or_replace_selection(insert);
                }
                Edit::Compose("", _) => driver.clear_compose(),
                Edit::Compose(composed, caret) => {
                    let caret = byte_at(composed, caret);
                    driver.set_compose(composed, Some((caret, caret)));
                }
                Edit::EndCompose => {
                    let composing = driver.editor().compose_range();
                    if let Some(composed) = composing.map(|r| text[r.start..r.end].to_owned()) {
                        driver.clear_compose();
                        driver.insert_or_replace_selection(&composed);
                    }
                }
                Edit::Delete { forward, word } => match (forward, word) {
                    (true, false) => driver.delete(),
                    (true, true) => driver.delete_word(),
                    (false, false) => driver.backdelete(),
                    (false, true) => driver.backdelete_word(),
                },
                Edit::Move { to, extend } => match (to, extend) {
                    (To::Left, false) => driver.move_left(),
                    (To::Left, true) => driver.select_left(),
                    (To::Right, false) => driver.move_right(),
                    (To::Right, true) => driver.select_right(),
                    (To::Up, false) => driver.move_up(),
                    (To::Up, true) => driver.select_up(),
                    (To::Down, false) => driver.move_down(),
                    (To::Down, true) => driver.select_down(),
                    (To::WordLeft, false) => driver.move_word_left(),
                    (To::WordLeft, true) => driver.select_word_left(),
                    (To::WordRight, false) => driver.move_word_right(),
                    (To::WordRight, true) => driver.select_word_right(),
                    (To::LineStart, false) => driver.move_to_line_start(),
                    (To::LineStart, true) => driver.select_to_line_start(),
                    (To::LineEnd, false) => driver.move_to_line_end(),
                    (To::LineEnd, true) => driver.select_to_line_end(),
                    (To::Start, false) => driver.move_to_text_start(),
                    (To::Start, true) => driver.select_to_text_start(),
                    (To::End, false) => driver.move_to_text_end(),
                    (To::End, true) => driver.select_to_text_end(),
                },
                Edit::Select { anchor, focus } => {
                    let (anchor, focus) = (byte_at(text, anchor), byte_at(text, focus));
                    driver.select_byte_range(anchor, focus);
                }
                Edit::SelectAll => driver.select_all(),
                Edit::Point { x, y, pick } => {
                    let Some(to_text) = to_text else { return };
                    let at = to_text * kurbo::Point::new(x as f64, y as f64);
                    let scale = driver.editor().scale();
                    let (x, y) = (at.x as f32 * scale, at.y as f32 * scale);
                    match pick {
                        Pick::Caret => driver.move_to_point(x, y),
                        Pick::Word => driver.select_word_at_point(x, y),
                        Pick::Extend => driver.extend_selection_to_point(x, y),
                    }
                }
            }
        });
        self.doc.clamp_text_input_scroll(id);
        self.is_settled = false;
        input(&self.doc, id).is_some_and(|i| i.editor.raw_text() != before)
    }

    pub fn field_state(&self, number: u32) -> Option<FieldState> {
        let editor = &input(&self.doc, self.id(number)?)?.editor;
        let text = editor.raw_text();
        let composing = editor.compose_range();
        Some(FieldState {
            value: text.to_owned(),
            anchor: utf16_at(text, editor.selection_anchor()),
            focus: utf16_at(text, editor.selection_focus()),
            composing: composing.map(|r| (utf16_at(text, r.start), utf16_at(text, r.end))),
        })
    }

    /// Never a masked value's, which mustn't reach the clipboard.
    pub fn selected_text(&self, number: u32) -> Option<String> {
        let editor = &input(&self.doc, self.id(number)?)?.editor;
        editor.selected_text().map(str::to_owned)
    }

    pub fn field_boxes(&mut self, number: u32) -> Option<FieldBoxes> {
        self.settle();
        let id = self.id(number)?;
        let to_window = box_to_window(&self.doc, id)?;
        let node = self.doc.get_node(id)?;
        let size = node.final_layout().size;
        let area = Rect::new(0.0, 0.0, size.width as f64, size.height as f64);
        let area = to_window.transform_rect_bbox(area);
        let editor = &node.element_data()?.text_input_data()?.editor;
        // The editor lays its text out in device pixels.
        let scale = editor.scale() as f64;
        let to_window =
            to_window * Affine::translate(text_origin(&self.doc, id)?) * Affine::scale(1.0 / scale);
        let shown =
            |b: BoundingBox| to_window.transform_rect_bbox(Rect::new(b.x0, b.y0, b.x1, b.y1));
        let caret = editor
            .cursor_geometry(scale as f32)
            .map_or(Rect::ZERO, shown);
        let text = editor.raw_text();
        let characters = match editor.try_layout() {
            Some(layout) if !editor.is_masked() && text.len() <= MOST_CHARACTERS => {
                let edge = |byte, affinity| {
                    Cursor::from_byte_index(layout, byte, affinity).geometry(layout, 0.0)
                };
                text.char_indices()
                    .flat_map(|(byte, c)| {
                        let (start, end) = (
                            edge(byte, Affinity::Downstream),
                            edge(byte + c.len_utf8(), Affinity::Upstream),
                        );
                        // Edges swap at a line's end and right to left.
                        let one_line = (start.y0 - end.y0).abs() < 1.0;
                        let (left, right) = match one_line {
                            true => (start.x0.min(end.x0), start.x0.max(end.x0)),
                            false => (start.x0, start.x0),
                        };
                        let box_ = shown(BoundingBox::new(left, start.y0, right, start.y1));
                        std::iter::repeat_n(box_, c.len_utf16())
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        Some(FieldBoxes {
            area,
            caret,
            characters,
        })
    }
}
