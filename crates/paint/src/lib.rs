//! Draws AnyRender scenes with OpenGL ES 3, as batches of textured quads. Only masks and what a glass
//! shows are drawn offscreen. A [`Recorder`] and the [`Painter`] it records for can be on different threads.
mod atlas;
mod clips;
mod drawing;
mod frame;
mod gl;
mod glass;
mod layered;
mod offscreen;
mod painted;
mod painter;
mod pictures;
mod programs;
mod ramps;
mod recorder;
mod scene;
mod shapes;
mod tint;

pub use painter::{Fetched, FrameStats, Hole, Painter};
pub use pictures::{Pictures, Pixels};
pub use recorder::{Recorder, Recording};
pub use scene::Scene;
