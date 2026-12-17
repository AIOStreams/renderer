//! What an element lets through of what is drawn before it, as `backdrop-filter` has it.
use anyrender::Paint;
use anyrender::filters::displacement::ColorChannel;
use anyrender::filters::{Filter, FilterEffect, FilterId, FilterInput};
use anyrender::recording::RenderCommand;
use kurbo::Rect;
use peniko::ImageData;

/// Rows of a colour's parts, each with what is added to it.
pub type Colors = [[f32; 5]; 4];

const PLAIN: Colors = [
    [1.0, 0.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 0.0, 1.0, 0.0],
];

pub struct Glass {
    pub area: Rect,
    /// The standard deviation of the blur of what is behind it.
    pub blur: f32,
    /// How far the far ends of its maps' colours move a point.
    pub bend: f32,
    pub colors: Colors,
}

/// What a filter does, in the order that glass does it: blur, then bend, then change colours.
pub struct Recipe {
    pub blur: f32,
    pub bend: f32,
    pub colors: Colors,
    /// Red and green say how far each point is moved. Later ones lie over earlier ones.
    pub maps: Vec<(ImageData, Rect)>,
}

impl Recipe {
    pub fn of(filter: &Filter) -> Self {
        let mut recipe = Self {
            blur: 0.0,
            bend: 0.0,
            colors: PLAIN,
            maps: Vec::new(),
        };
        let mut next = Some(filter.output());
        while let Some(id) = next {
            let Some(node) = filter.nodes().get(id.0 as usize) else {
                break;
            };
            match &node.effect {
                FilterEffect::GaussianBlur(blur) => {
                    recipe.blur = recipe.blur.hypot(blur.std_deviation_x);
                }
                FilterEffect::ColorMatrix(matrix) => {
                    let before =
                        std::array::from_fn(|r| std::array::from_fn(|c| matrix.0[r * 5 + c]));
                    recipe.colors = chain(&recipe.colors, &before);
                }
                FilterEffect::DisplacementMap(map)
                    if (map.x_channel, map.y_channel)
                        == (ColorChannel::Red, ColorChannel::Green) =>
                {
                    recipe.bend = map.scale;
                    if let Some(FilterInput::Result(id)) = &node.inputs.secondary {
                        gather(filter, *id, &mut recipe.maps);
                    }
                }
                _ => {}
            }
            next = match &node.inputs.primary {
                Some(FilterInput::Result(id)) => Some(*id),
                _ => None,
            };
        }
        recipe
    }
}

/// How far colours go to grey, the most being 1. Less than nothing makes them stronger.
pub fn greyness(colors: &Colors) -> f32 {
    let [first, ..] = colors;
    let is_balanced = (first[0] + first[1] + first[2] - 1.0).abs() < 0.01;
    if is_balanced {
        1.0 - (first[0] - 0.2126) / 0.7874
    } else {
        0.0
    }
}

pub fn greyed([r, g, b]: [f32; 3], grey: f32) -> [f32; 3] {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [r, g, b].map(|v| v + (luma - v) * grey)
}

fn chain(after: &Colors, before: &Colors) -> Colors {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let own = if c == 4 { after[r][4] } else { 0.0 };
            own + (0..4).map(|k| after[r][k] * before[k][c]).sum::<f32>()
        })
    })
}

/// The pictures a filter merges, from the lowest up.
fn gather(filter: &Filter, id: FilterId, maps: &mut Vec<(ImageData, Rect)>) {
    let Some(node) = filter.nodes().get(id.0 as usize) else {
        return;
    };
    match &node.effect {
        FilterEffect::Image(image) => {
            let picture = image
                .scene
                .commands
                .iter()
                .find_map(|command| match command {
                    RenderCommand::Fill(fill) => match &fill.brush {
                        Paint::Image(brush) => Some(brush.image.clone()),
                        _ => None,
                    },
                    _ => None,
                });
            maps.extend(picture.map(|p| (p, node.subregion)));
        }
        FilterEffect::Composite(_) => {
            for input in [&node.inputs.secondary, &node.inputs.primary] {
                if let Some(FilterInput::Result(id)) = input {
                    gather(filter, *id, maps);
                }
            }
        }
        _ => {}
    }
}

/// What shows of each box when later ones lie over earlier ones, as long as they share an edge's whole length.
pub fn uncovered(places: &[Rect]) -> Vec<Rect> {
    let covers = |from: f64, to: f64, a: f64, b: f64| from <= a + 0.01 && to >= b - 0.01;
    (0..places.len())
        .map(|i| {
            places[i + 1..].iter().fold(places[i], |mut r, over| {
                if covers(over.y0, over.y1, r.y0, r.y1) {
                    if covers(over.x0, over.x1, r.x0, r.x0) {
                        r.x0 = over.x1.min(r.x1);
                    }
                    if covers(over.x0, over.x1, r.x1, r.x1) {
                        r.x1 = over.x0.max(r.x0);
                    }
                } else if covers(over.x0, over.x1, r.x0, r.x1) {
                    if covers(over.y0, over.y1, r.y0, r.y0) {
                        r.y0 = over.y1.min(r.y1);
                    }
                    if covers(over.y0, over.y1, r.y1, r.y1) {
                        r.y1 = over.y0.max(r.y0);
                    }
                }
                r
            })
        })
        .collect()
}
