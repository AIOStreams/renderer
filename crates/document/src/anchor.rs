//! Keeps what a scrolled box shows in place while what is above it changes size.
use crate::{Document, ROOT};
use blitz_dom::BaseDocument;
use blitz_traits::node_id::NodeId;
use std::ops::Range;

pub(crate) struct Anchor {
    scroller: u32,
    scroll: f64,
    node: NodeId,
    top: f64,
}

impl Document {
    pub(crate) fn anchors(&self) -> Vec<Anchor> {
        let anchor = |&scroller: &u32| {
            let id = self.id(scroller)?;
            let scroll = self.scroll_of(scroller)?;
            let height = if scroller == ROOT {
                self.doc.viewport().window_size.1 as f64 / self.doc.viewport().scale_f64()
            } else {
                self.doc.get_node(id)?.client_height() as f64
            };
            let (node, top) = first_shown(&self.doc, id, id, &(scroll..scroll + height))?;
            Some(Anchor {
                scroller,
                scroll,
                node,
                top,
            })
        };
        self.scrolled.iter().filter_map(anchor).collect()
    }

    pub(crate) fn hold(&mut self, anchors: Vec<Anchor>) {
        for anchor in anchors {
            let top = self
                .id(anchor.scroller)
                .and_then(|id| top_in(&self.doc, anchor.node, id));
            let shift = top.map_or(0.0, |top| top - anchor.top);
            if shift.abs() < 0.5 {
                continue;
            }
            let was = self.scroll_of(anchor.scroller);
            let x = self.metrics(anchor.scroller).scroll.0;
            self.scroll_to(anchor.scroller, x, anchor.scroll + shift);
            if self.scroll_of(anchor.scroller) != was {
                self.held.push(anchor.scroller);
            }
        }
    }

    fn scroll_of(&self, number: u32) -> Option<f64> {
        if number == ROOT {
            return Some(self.doc.viewport_scroll().y);
        }
        Some(self.doc.get_node(self.id(number)?)?.scroll_offset().y)
    }
}

/// The first box all in view, or the smallest one around the view's top.
fn first_shown(
    doc: &BaseDocument,
    within: NodeId,
    scroller: NodeId,
    view: &Range<f64>,
) -> Option<(NodeId, f64)> {
    for &child in &doc.get_node(within)?.children {
        let Some(top) = top_in(doc, child, scroller) else {
            continue;
        };
        let bottom = top + doc.get_node(child)?.final_layout().size.height as f64;
        if bottom <= view.start || top >= view.end {
            continue;
        }
        if top >= view.start && bottom <= view.end {
            return Some((child, top));
        }
        return first_shown(doc, child, scroller, view).or(Some((child, top)));
    }
    None
}

/// Nothing for a box that isn't in the scroller's flow.
fn top_in(doc: &BaseDocument, node: NodeId, scroller: NodeId) -> Option<f64> {
    // Text has no box of its own.
    let own = doc.get_node(node).filter(|n| n.is_element())?;
    if own.final_layout().size.height <= 0.0 {
        return None;
    }
    let mut top = 0.0;
    let mut at = node;
    while at != scroller {
        let node = doc.get_node(at)?;
        let is_apart = node
            .primary_styles()
            .is_some_and(|style| style.get_box().position.is_absolutely_positioned());
        if is_apart || node.sticky_shift().y != 0.0 || node.skips_contents() {
            return None;
        }
        top += node.final_layout().location.y as f64;
        at = node.containing_block()?;
    }
    Some(top)
}
