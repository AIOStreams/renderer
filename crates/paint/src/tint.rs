//! What filters make of colours.
use crate::glass::Colors;

/// What red, green and blue each take of a premultiplied colour's parts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tint([[f32; 4]; 3]);

impl Tint {
    pub const NONE: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);

    pub fn of(colors: &Colors) -> Self {
        // What is added to a colour goes by its alpha once it is premultiplied.
        Self(std::array::from_fn(|row| {
            let [r, g, b, a, added] = colors[row];
            [r, g, b, a + added]
        }))
    }

    pub fn after(&self, before: &Self) -> Self {
        Self(self.0.map(|row| {
            std::array::from_fn(|column| {
                let own = if column == 3 { row[3] } else { 0.0 };
                own + (0..3).map(|k| row[k] * before.0[k][column]).sum::<f32>()
            })
        }))
    }

    pub fn apply(&self, color: [f32; 4]) -> [f32; 4] {
        let alpha = color[3];
        let [r, g, b] = self.0.map(|row| {
            let parts = row.iter().zip(color).map(|(share, part)| share * part);
            parts.sum::<f32>().clamp(0.0, alpha)
        });
        [r, g, b, alpha]
    }

    pub fn columns(&self) -> [[f32; 3]; 4] {
        std::array::from_fn(|column| self.0.map(|row| row[column]))
    }
}
