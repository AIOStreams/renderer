use crate::{Document, ROOT};
use blitz_dom::BaseDocument;
use blitz_traits::node_id::NodeId;
use kurbo::{Affine, Rect, Size};

/// A node's sizes, in CSS pixels. The root's scroll and client boxes are the window's.
#[derive(Default)]
pub struct Metrics {
    pub scroll: (f64, f64),
    pub scroll_size: (f64, f64),
    pub client_size: (f64, f64),
    pub offset: (f64, f64),
    pub offset_size: (f64, f64),
}

/// A watched box whose size changed.
pub struct Resized {
    pub node: u32,
    pub client_size: (f32, f32),
    pub border_size: (f32, f32),
}

impl Document {
    /// Where a node shows in the window, scrolling and transforms included.
    pub fn rect(&mut self, number: u32) -> Rect {
        self.settle();
        self.id(number)
            .and_then(|id| rect_of(&self.doc, id))
            .unwrap_or_default()
    }

    pub fn metrics(&mut self, number: u32) -> Metrics {
        self.settle();
        let doc: &BaseDocument = &self.doc;
        let node = self.nodes.get(&number).and_then(|id| doc.get_node(*id));
        let Some(node) = node.filter(|n| n.is_element() && n.primary_styles().is_some()) else {
            return Metrics::default();
        };
        let offset = doc.offset_rect(node.id);
        let mut metrics = Metrics {
            scroll: (node.scroll_offset().x, node.scroll_offset().y),
            scroll_size: (node.scroll_width() as f64, node.scroll_height() as f64),
            client_size: (node.client_width() as f64, node.client_height() as f64),
            offset: offset.as_ref().map_or((0.0, 0.0), |o| (o.x, o.y)),
            offset_size: offset.as_ref().map_or((0.0, 0.0), |o| (o.width, o.height)),
        };
        if number == ROOT {
            let scroll = doc.viewport_scroll();
            let (width, height) = doc.viewport().window_size;
            let scale = doc.viewport().scale_f64();
            let window = (width as f64 / scale, height as f64 / scale);
            let page = node.final_layout().size.height as f64;
            metrics.scroll = (scroll.x, scroll.y);
            metrics.client_size = window;
            metrics.scroll_size.0 = metrics.scroll_size.0.max(window.0);
            metrics.scroll_size.1 = metrics.scroll_size.1.max(window.1).max(page);
        }
        metrics
    }

    /// Scrolls as far as there is to scroll.
    pub fn scroll_to(&mut self, number: u32, x: f64, y: f64) {
        let Metrics {
            scroll_size,
            client_size,
            ..
        } = self.metrics(number);
        let x = x.clamp(0.0, (scroll_size.0 - client_size.0).max(0.0));
        let y = y.clamp(0.0, (scroll_size.1 - client_size.1).max(0.0));
        if number == ROOT {
            let mut scroll = self.doc.viewport_scroll();
            (scroll.x, scroll.y) = (x, y);
            return self.doc.set_viewport_scroll(scroll);
        }
        let Some(id) = self.id(number) else { return };
        if let Some(node) = self.doc.get_node_mut(id) {
            let offset = node.scroll_offset_mut();
            (offset.x, offset.y) = (x, y);
            // Whether its drawing can be kept depends on it being scrolled.
            node.paint_weight.set((0, 0));
        }
        self.is_settled = false;
    }

    pub fn computed_style(&mut self, number: u32, property: &str) -> String {
        self.settle();
        self.id(number)
            .map(|id| self.doc.resolved_style_value(id, property))
            .unwrap_or_default()
    }

    /// What the node's properties are on their way to, each on a line after its name and a tab.
    pub fn transitions(&mut self, number: u32) -> String {
        self.settle();
        let ends = self.id(number).map(|id| self.doc.transition_ends(id));
        ends.unwrap_or_default()
            .iter()
            .map(|(name, end)| format!("{name}\t{end}\n"))
            .collect()
    }

    pub fn watch_size(&mut self, number: u32, is_watched: bool) {
        if is_watched {
            self.watched.insert(number, [f32::NAN; 4]);
        } else {
            self.watched.remove(&number);
        }
    }

    pub fn take_resized(&mut self) -> Vec<Resized> {
        let Self {
            watched,
            nodes,
            doc,
            ..
        } = self;
        let mut out = Vec::new();
        for (&number, last) in watched {
            let Some(node) = nodes.get(&number).and_then(|id| doc.get_node(*id)) else {
                continue;
            };
            let border = node.final_layout().size;
            let (width, height) = (node.client_width(), node.client_height());
            let now = [width, height, border.width, border.height];
            if now != *last {
                *last = now;
                out.push(Resized {
                    node: number,
                    client_size: (width, height),
                    border_size: (border.width, border.height),
                });
            }
        }
        out
    }
}

fn rect_of(doc: &BaseDocument, id: NodeId) -> Option<Rect> {
    let tree = doc.tree();
    let size = tree.get(id)?.final_layout().size;
    if size.width <= 0.0 && size.height <= 0.0 {
        // An inline element has only its lines' boxes.
        let r = doc.get_client_bounding_rect(id)?;
        return Some(Rect::new(r.x, r.y, r.x + r.width, r.y + r.height));
    }
    let scale = doc.viewport().scale_f64();
    let mut to_page = Affine::IDENTITY;
    let mut at = Some(id);
    while let Some(node) = at.and_then(|id| tree.get(id)) {
        let place = node.placement();
        let [a, b, c, d, x, y] = node
            .transform()
            .as_deref()
            .copied()
            .unwrap_or_default()
            .as_coeffs();
        let transform = Affine::new([a, b, c, d, x / scale, y / scale]);
        to_page = Affine::translate((place.x as f64, place.y as f64)) * transform * to_page;
        at = node.containing_block();
        if let Some(parent) = at.and_then(|id| tree.get(id)) {
            let scroll = parent.scroll_offset();
            to_page = Affine::translate((-scroll.x, -scroll.y)) * to_page;
        }
    }
    let scroll = tree.viewport_scroll();
    let own = Size::new(size.width as f64, size.height as f64).to_rect();
    Some(to_page.transform_rect_bbox(own) - kurbo::Vec2::new(scroll.x, scroll.y))
}
