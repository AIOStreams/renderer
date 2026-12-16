//! Draws AnyRender scenes with OpenGL ES 3, as batches of textured quads and without offscreen buffers.
mod atlas;
mod painter;
mod pictures;
mod ramps;
mod scene;
mod shapes;

pub use painter::{FrameStats, Hole, Painter};
pub use pictures::{Pictures, Pixels};
pub use scene::Scene;
