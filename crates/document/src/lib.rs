//! A page as the CSS engine sees it. Nodes go by numbers the caller gives them.
mod anchor;
#[cfg(feature = "system-fonts")]
mod fonts;
mod measure;
mod resources;
mod select;
mod sheet;

pub use measure::{Metrics, Resized};
pub use resources::{Picture, Resources};

use blitz_dom::{DocumentConfig, LocalName, QualName, local_name, ns};
use blitz_html::HtmlDocument;
use blitz_traits::events::DomEventData;
use blitz_traits::node_id::NodeId;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;
use resources::Provider;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// The numbers every document starts with.
pub const ROOT: u32 = 1;
pub const HEAD: u32 = 2;
pub const BODY: u32 = 3;

/// What a layout did that the page has listeners for.
pub struct Moved {
    pub node: u32,
    pub event: &'static str,
    /// The property or the animation.
    pub name: String,
}

pub struct Document {
    doc: HtmlDocument,
    nodes: HashMap<u32, NodeId>,
    numbers: HashMap<NodeId, u32>,
    /// Boxes whose size is watched, with the size last told.
    watched: HashMap<u32, [f32; 4]>,
    scrolled: HashSet<u32>,
    /// Scrolled by a layout, which the page is yet to be told.
    held: Vec<u32>,
    size: (u32, u32),
    is_settled: bool,
    now: f64,
}

fn attribute(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

impl Document {
    /// An empty page, its size in device pixels.
    pub fn new(size: (u32, u32), scale: f32, resources: Arc<dyn Resources>) -> Self {
        let config = DocumentConfig {
            base_url: Some("file:///".into()),
            net_provider: Some(Arc::new(Provider(resources))),
            viewport: Some(Viewport::new(size.0, size.1, scale, ColorScheme::Dark)),
            #[cfg(feature = "system-fonts")]
            font_ctx: Some(fonts::system()),
            ..Default::default()
        };
        let empty = "<!doctype html><html><head></head><body></body></html>";
        let doc = HtmlDocument::from_html(empty, config);
        let own = [
            (ROOT, doc.root_element().id),
            (HEAD, doc.find_head_node().unwrap().id),
            (BODY, doc.find_body_node().unwrap().id),
        ];
        Self {
            nodes: own.into_iter().collect(),
            numbers: own.into_iter().map(|(number, id)| (id, number)).collect(),
            watched: HashMap::new(),
            scrolled: HashSet::new(),
            held: Vec::new(),
            size,
            is_settled: false,
            now: 0.0,
            doc,
        }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn note(&mut self, number: u32, id: NodeId) {
        self.nodes.insert(number, id);
        self.numbers.insert(id, number);
    }

    fn id(&self, number: u32) -> Option<NodeId> {
        self.nodes.get(&number).copied()
    }

    fn number(&self, id: Option<NodeId>) -> Option<u32> {
        self.numbers.get(&id?).copied()
    }

    pub fn create_element(&mut self, number: u32, tag: &str, is_svg: bool) {
        let space = if is_svg { ns!(svg) } else { ns!(html) };
        let name = QualName::new(None, space, LocalName::from(tag));
        let id = self.doc.mutate().create_element(name, vec![]);
        self.note(number, id);
    }

    pub fn create_text(&mut self, number: u32, text: &str) {
        let id = self.doc.mutate().create_text_node(text);
        self.note(number, id);
    }

    pub fn set_text(&mut self, number: u32, text: &str) {
        let Some(id) = self.id(number) else { return };
        self.doc.mutate().set_node_text(id, text);
        self.is_settled = false;
        let parent = self.doc.get_node(id).and_then(|n| n.parent);
        let is_style = |id: &NodeId| {
            let node = self.doc.get_node(*id);
            node.is_some_and(|n| n.data.is_element_with_tag_name(&local_name!("style")))
        };
        if let Some(style) = parent.filter(is_style) {
            self.doc.process_style_element(style);
        }
    }

    pub fn set_attribute(&mut self, number: u32, name: &str, value: Option<&str>) {
        let Some(id) = self.id(number) else { return };
        let mut doc = self.doc.mutate();
        match value {
            Some(value) => doc.set_attribute(id, attribute(name), value),
            None => doc.clear_attribute(id, attribute(name)),
        }
        drop(doc);
        self.is_settled = false;
    }

    /// Sets one property of the node's own style.
    pub fn set_style(&mut self, number: u32, property: &str, value: Option<&str>) {
        let Some(id) = self.id(number) else { return };
        let mut doc = self.doc.mutate();
        match value {
            Some(value) => doc.set_style_property(id, property, value),
            None => doc.remove_style_property(id, property),
        }
        drop(doc);
        self.is_settled = false;
    }

    pub fn supports(&self, condition: &str) -> bool {
        self.doc.css_supports_condition(condition)
    }

    /// Fills a `<style>` that isn't in the page yet with a file's sheet.
    pub fn set_sheet(&mut self, number: u32, path: &str, css: &str) {
        let Some(id) = self.id(number) else { return };
        let css = sheet::prepare(css, path);
        let mut doc = self.doc.mutate();
        let text = doc.create_text_node(&css);
        doc.append_children(id, &[text]);
    }

    /// Moves a node from wherever it is to the end of its parent, or before another child.
    pub fn insert(&mut self, parent: u32, number: u32, before: Option<u32>) {
        let (Some(parent), Some(id)) = (self.id(parent), self.id(number)) else {
            return;
        };
        let before = before.and_then(|n| self.id(n));
        let mut doc = self.doc.mutate();
        if doc.node_has_parent(id) {
            doc.remove_node(id);
        }
        match before.filter(|next| doc.parent_id(*next) == Some(parent)) {
            Some(next) => doc.insert_nodes_before(next, &[id]),
            None => doc.append_children(parent, &[id]),
        }
        drop(doc);
        self.is_settled = false;
    }

    /// Takes a node out of the page, to be put back or forgotten.
    pub fn remove(&mut self, number: u32) {
        let Some(id) = self.id(number) else { return };
        let mut doc = self.doc.mutate();
        if doc.node_has_parent(id) {
            doc.remove_node(id);
        }
        drop(doc);
        self.is_settled = false;
    }

    /// Drops a removed node and everything in it, whose numbers are free again.
    pub fn forget(&mut self, number: u32) {
        let Some(id) = self.id(number) else { return };
        let Self {
            doc,
            nodes,
            numbers,
            watched,
            scrolled,
            ..
        } = self;
        doc.mutate().remove_and_drop_node_with(id, &mut |gone| {
            if let Some(number) = numbers.remove(&gone) {
                nodes.remove(&number);
                watched.remove(&number);
                scrolled.remove(&number);
            }
        });
        self.is_settled = false;
    }

    pub fn set_focus(&mut self, number: Option<u32>) {
        match number.and_then(|n| self.id(n)) {
            Some(id) => drop(self.doc.set_focus_to(id)),
            None => self.doc.clear_focus(),
        }
        // The caller tells of focus itself.
        while self.doc.pop_pending_event().is_some() {}
        self.is_settled = false;
    }

    /// Brings styles and layout up to date without moving time on.
    fn settle(&mut self) {
        if !self.is_settled {
            let anchors = self.anchors();
            self.is_settled = true;
            self.doc.resolve_at_frame_time();
            self.hold(anchors);
        }
    }

    /// Moves time on, in ms, and says whether something still moves.
    pub fn advance(&mut self, now: f64) -> bool {
        self.now = self.now.max(now);
        let anchors = if self.is_settled {
            Vec::new()
        } else {
            self.anchors()
        };
        self.is_settled = true;
        let at = Timestamp::from_duration(Duration::from_secs_f64(self.now / 1e3));
        self.doc.resolve_frame(at);
        self.hold(anchors);
        self.doc.is_animating()
    }

    pub fn take_moved(&mut self) -> Vec<Moved> {
        let scrolled = |node| Moved {
            node,
            event: "scroll",
            name: String::new(),
        };
        let mut moved: Vec<Moved> = self.held.drain(..).map(scrolled).collect();
        while let Some(event) = self.doc.pop_pending_event() {
            let (kind, name, pseudo_element) = match &event.data {
                DomEventData::TransitionStart(e) => {
                    ("transitionstart", &e.property_name, &e.pseudo_element)
                }
                DomEventData::TransitionEnd(e) => {
                    ("transitionend", &e.property_name, &e.pseudo_element)
                }
                DomEventData::TransitionCancel(e) => {
                    ("transitioncancel", &e.property_name, &e.pseudo_element)
                }
                DomEventData::AnimationStart(e) => {
                    ("animationstart", &e.animation_name, &e.pseudo_element)
                }
                DomEventData::AnimationCancel(e) => {
                    ("animationcancel", &e.animation_name, &e.pseudo_element)
                }
                DomEventData::AnimationEnd(e) => {
                    ("animationend", &e.animation_name, &e.pseudo_element)
                }
                DomEventData::Scroll(_) => {
                    moved.extend(self.number(Some(event.target)).map(scrolled));
                    continue;
                }
                _ => continue,
            };
            if let Some(node) = self
                .number(Some(event.target))
                .filter(|_| pseudo_element.is_empty())
            {
                moved.push(Moved {
                    node,
                    event: kind,
                    name: name.to_string(),
                });
            }
        }
        moved
    }

    pub fn paint(&mut self, scene: &mut impl anyrender::PaintScene) {
        let (width, height) = self.size;
        blitz_paint::paint_scene(scene, &mut self.doc, 1.0, width, height, 0, 0);
    }
}
