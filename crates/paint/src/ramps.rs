use peniko::color::Srgb;
use peniko::{Extend, Gradient};
use std::collections::HashMap;

pub const WIDTH: usize = 256;
pub const ROWS: usize = 256;

pub type Row = [[u8; 4]; WIDTH];

/// Gradients baked to the rows of a texture. Row 0 is white, for solid fills.
pub struct Ramps {
    rows: Vec<Row>,
    known: HashMap<Vec<u32>, u16>,
    taken: usize,
    pub full: bool,
}

impl Default for Ramps {
    fn default() -> Self {
        Self {
            rows: vec![[[255; 4]; WIDTH]],
            known: HashMap::new(),
            taken: 0,
            full: false,
        }
    }
}

impl Ramps {
    /// The rows added since it was last asked, and which the first of them is.
    pub fn take_changes(&mut self) -> Option<(usize, Vec<Row>)> {
        let from = std::mem::replace(&mut self.taken, self.rows.len());
        (from < self.rows.len()).then(|| (from, self.rows[from..].to_vec()))
    }

    /// Its row, with how it goes on past its ends, as `ramp` in shared.frag reads it.
    pub fn row(&mut self, gradient: &Gradient) -> u16 {
        let spread = match gradient.extend {
            Extend::Pad => 0,
            Extend::Repeat => 1,
            Extend::Reflect => 2,
        };
        self.baked(gradient) + spread * ROWS as u16
    }

    fn baked(&mut self, gradient: &Gradient) -> u16 {
        let mut key = Vec::with_capacity(gradient.stops.len() * 5);
        for stop in gradient.stops.iter() {
            key.push(stop.offset.to_bits());
            key.extend(stop.color.components.map(f32::to_bits));
        }
        if let Some(row) = self.known.get(&key) {
            return *row;
        }
        if self.rows.len() == ROWS {
            self.full = true;
            return 0;
        }
        self.rows.push(bake(gradient));
        let row = (self.rows.len() - 1) as u16;
        self.known.insert(key, row);
        row
    }
}

fn bake(gradient: &Gradient) -> Row {
    let stops: Vec<(f32, [f32; 4])> = gradient
        .stops
        .iter()
        .map(|s| {
            (
                s.offset,
                s.color.to_alpha_color::<Srgb>().premultiply().components,
            )
        })
        .collect();
    std::array::from_fn(|i| {
        let t = i as f32 / (WIDTH - 1) as f32;
        let after = stops
            .iter()
            .position(|s| s.0 >= t)
            .unwrap_or(stops.len() - 1);
        let (a, b) = (stops[after.saturating_sub(1)], stops[after]);
        let span = b.0 - a.0;
        let f = if span > 0.0 {
            ((t - a.0) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        std::array::from_fn(|c| ((a.1[c] + (b.1[c] - a.1[c]) * f) * 255.0 + 0.5) as u8)
    })
}
