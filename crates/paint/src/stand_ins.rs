//! Pictures drawn on the GPU from another blur of them, until their own is decoded.
use crate::offscreen::{Blurring, Target};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

const LIFE: u64 = 120;

#[derive(Clone, Copy, PartialEq)]
pub struct StandIn {
    pub id: u64,
    pub from: u64,
    /// What it adds to its copy's blur, in its own texels.
    pub sigma: f32,
    pub size: [u32; 2],
}

struct Made {
    target: Target,
    stand_in: StandIn,
    used: u64,
}

#[derive(Default)]
pub struct StandIns(HashMap<u64, Made>);

impl StandIns {
    pub fn last_for(&self, picture: u64) -> Option<u64> {
        self.0.get(&picture).map(|made| made.stand_in.id)
    }

    pub unsafe fn draw(
        &mut self,
        gl: &glow::Context,
        blurring: &Blurring,
        picture: u64,
        stand_in: StandIn,
        from: glow::Texture,
        frame: u64,
    ) -> Option<glow::Texture> {
        if let Some(made) = self.0.get_mut(&picture) {
            if made.used == frame && made.stand_in.id != stand_in.id {
                return None;
            }
            if made.stand_in == stand_in {
                made.used = frame;
                return Some(made.target.texture());
            }
        }
        if self
            .0
            .get(&picture)
            .is_some_and(|made| made.target.size() != stand_in.size)
            && let Some(old) = self.0.remove(&picture)
        {
            unsafe { old.target.delete(gl) };
        }
        let made = match self.0.entry(picture) {
            Entry::Occupied(made) => made.into_mut(),
            Entry::Vacant(place) => {
                let [width, height] = stand_in.size;
                let target = unsafe { Target::new(gl, width, height, 2) }.ok()?;
                place.insert(Made {
                    target,
                    stand_in,
                    used: frame,
                })
            }
        };
        unsafe {
            blurring.copy(gl, from, &made.target);
            blurring.blur(gl, &made.target, stand_in.size, stand_in.sigma);
        }
        (made.stand_in, made.used) = (stand_in, frame);
        Some(made.target.texture())
    }

    pub fn let_go(&mut self, gl: &glow::Context, frame: u64) {
        let old = self.0.extract_if(|_, made| made.used + LIFE < frame);
        for (_, made) in old {
            unsafe { made.target.delete(gl) };
        }
    }
}
