//! The programs quads are drawn with: one for any of them, and one for each sort that covers a lot of the
//! screen, which does no more than that sort needs.
use crate::drawing::{FILL, MASK, PICTURE, Quad, SHADOW, UNCLIPPED, Vertex};
use crate::frame::Batch;
use crate::gl::{kept_program, program};
use crate::tint::Tint;
use glow::HasContext;
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

const VERTEX: &str = include_str!("shaders/quad.vert");
const SHARED: &str = include_str!("shaders/shared.frag");
const QUADS: &str = include_str!("shaders/quad.frag");
const GLASS: &str = include_str!("shaders/glass.frag");
/// In the order of the fields of `Vertex`, which the painter points them at.
const ATTRIBUTES: [&str; 8] = [
    "aPos",
    "aUv",
    "aColor",
    "aKind",
    "aShape",
    "aRadii",
    "aClip",
    "aClipRadii",
];
/// Beside the programs in the cache, the sorts made before, a line each.
const SORTS: &str = "sorts";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Sort {
    kind: u8,
    /// A single colour, without a ramp to look it up in.
    is_plain: bool,
    has_edge: bool,
    is_round: bool,
    is_clipped: bool,
    masks: u8,
    is_cut: bool,
    /// Where a shadow falls, as in `Vertex::blur`.
    side: i8,
    is_blurred: bool,
    /// By pictures that are masked as one with it.
    is_covered: bool,
    is_tinted: bool,
    /// With the picture beneath it.
    is_paired: bool,
}

impl Sort {
    /// Nothing for what only the program for any quad draws.
    pub fn of(corners: &[Vertex], quad: &Quad) -> Option<Self> {
        let (v, last) = (&corners[0], &corners[3]);
        if v.kind == PICTURE && v.blur[1] > 0.0 {
            return None;
        }
        let is_round = v.radii != [0.0; 4];
        let [x, y, half_width, half_height] = v.shape;
        let is_past = v.pos[0] < x - half_width
            || v.pos[1] < y - half_height
            || last.pos[0] > x + half_width
            || last.pos[1] > y + half_height;
        let is_shadow = v.kind == SHADOW;
        let side = if is_shadow { v.blur[1] as i8 } else { 0 };
        Some(Self {
            kind: v.kind as u8,
            is_plain: v.kind == FILL && v.uv[1] == 0.0 && last.uv[1] == 0.0,
            has_edge: !is_shadow && v.kind != MASK && (is_round || v.kind != PICTURE && is_past),
            is_round,
            is_clipped: v.clip[2] < UNCLIPPED && (!is_shadow || side < 0),
            masks: quad.masks.len() as u8,
            is_cut: quad.cut.is_some(),
            side,
            is_blurred: is_shadow && v.blur[0] > 0.3,
            is_covered: v.kind == PICTURE && v.blur[1] < 0.0,
            is_tinted: quad.tint.is_some_and(|tint| tint != Tint::NONE),
            is_paired: quad.under.is_some(),
        })
    }

    /// Whether all of it is as opaque as its colour and its picture.
    pub fn is_whole(&self) -> bool {
        let is_filled = self.is_plain || self.kind == PICTURE as u8;
        is_filled && !self.has_edge && !self.is_clipped && self.masks == 0 && !self.is_cut
    }

    fn line(&self) -> String {
        let flags = [
            self.is_plain,
            self.has_edge,
            self.is_round,
            self.is_clipped,
            self.is_cut,
            self.is_blurred,
            self.is_covered,
            self.is_tinted,
            self.is_paired,
        ];
        let flags: Vec<String> = flags.iter().map(|&f| (f as u8).to_string()).collect();
        format!(
            "{} {} {} {}",
            self.kind,
            self.masks,
            self.side,
            flags.join(" ")
        )
    }

    fn parse(line: &str) -> Option<Self> {
        let parts: Vec<i16> = line
            .split(' ')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        let [kind, masks, side, flags @ ..] = parts.as_slice() else {
            return None;
        };
        let &[
            plain,
            edge,
            round,
            clipped,
            cut,
            blurred,
            covered,
            tinted,
            paired,
        ] = flags
        else {
            return None;
        };
        Some(Self {
            kind: *kind as u8,
            is_plain: plain != 0,
            has_edge: edge != 0,
            is_round: round != 0,
            is_clipped: clipped != 0,
            masks: *masks as u8,
            is_cut: cut != 0,
            side: *side as i8,
            is_blurred: blurred != 0,
            is_covered: covered != 0,
            is_tinted: tinted != 0,
            is_paired: paired != 0,
        })
    }

    fn defines(&self) -> String {
        format!(
            "#define SORTED\n#define KIND {}\n#define PLAIN {}\n#define EDGED {}\n#define ROUND {}\n\
             #define CLIPPED {}\n#define MASKS {}\n#define CUT {}\n#define SIDE {}\n#define BLURRED {}\n\
             #define COVERED {}\n#define TINTED {}\n#define PAIRED {}\n",
            self.kind,
            self.is_plain,
            self.has_edge,
            self.is_round,
            self.is_clipped,
            self.masks,
            self.is_cut,
            self.side,
            self.is_blurred,
            self.is_covered,
            self.is_tinted,
            self.is_paired,
        )
    }
}

pub struct Program {
    pub program: glow::Program,
    pub view: Option<glow::UniformLocation>,
    pub mask: Option<glow::UniformLocation>,
    pub masks: Option<glow::UniformLocation>,
    pub is_cut: Option<glow::UniformLocation>,
    pub cut_from: Option<glow::UniformLocation>,
    pub cut_last: Option<glow::UniformLocation>,
    pub tint: Option<glow::UniformLocation>,
    pub is_tinted: Option<glow::UniformLocation>,
    pub from_upper: Option<glow::UniformLocation>,
}

impl Program {
    unsafe fn new(
        gl: &glow::Context,
        defines: &str,
        fragment: &str,
        cache: Option<&Path>,
    ) -> Result<Self, String> {
        let source = format!("{defines}{SHARED}{fragment}");
        unsafe {
            Ok(Self::located(
                gl,
                program(gl, VERTEX, &source, &ATTRIBUTES, cache)?,
            ))
        }
    }

    unsafe fn kept(gl: &glow::Context, defines: &str, cache: &Path) -> Option<Self> {
        let source = format!("{defines}{SHARED}{QUADS}");
        unsafe { Some(Self::located(gl, kept_program(gl, VERTEX, &source, cache)?)) }
    }

    unsafe fn located(gl: &glow::Context, program: glow::Program) -> Self {
        unsafe {
            Self {
                view: gl.get_uniform_location(program, "uView"),
                mask: gl.get_uniform_location(program, "uMask"),
                masks: gl.get_uniform_location(program, "uMasks"),
                is_cut: gl.get_uniform_location(program, "uIsCut"),
                cut_from: gl.get_uniform_location(program, "uCutFrom"),
                cut_last: gl.get_uniform_location(program, "uCutLast"),
                tint: gl.get_uniform_location(program, "uTint"),
                is_tinted: gl.get_uniform_location(program, "uIsTinted"),
                from_upper: gl.get_uniform_location(program, "uFromUpper"),
                program,
            }
        }
    }
}

pub struct Programs {
    pub any: Program,
    pub glass: Program,
    sorted: HashMap<Sort, Option<Program>>,
    /// Asked for and not made yet.
    wanted: HashSet<Sort>,
    listed: HashSet<Sort>,
    cache: Option<PathBuf>,
}

impl Programs {
    pub unsafe fn new(gl: &glow::Context, cache: Option<PathBuf>) -> Result<Self, String> {
        if let Some(cache) = &cache {
            let _ = std::fs::create_dir_all(cache);
        }
        let folder = cache.as_deref();
        let mut programs = unsafe {
            Self {
                any: Program::new(gl, "", QUADS, folder)?,
                glass: Program::new(gl, "", GLASS, folder)?,
                sorted: HashMap::new(),
                wanted: HashSet::new(),
                listed: HashSet::new(),
                cache: cache.clone(),
            }
        };
        let made =
            cache.and_then(|cache| Some((std::fs::read_to_string(cache.join(SORTS)).ok()?, cache)));
        if let Some((list, cache)) = made {
            for sort in list.lines().filter_map(Sort::parse) {
                if !programs.listed.insert(sort) {
                    continue;
                }
                if let Some(program) = unsafe { Program::kept(gl, &sort.defines(), &cache) } {
                    programs.sorted.insert(sort, Some(program));
                }
            }
        }
        Ok(programs)
    }

    pub fn of(&mut self, batch: &Batch) -> &Program {
        if batch.pane.is_some() {
            return &self.glass;
        }
        let Some(sort) = batch.sort else {
            return &self.any;
        };
        self.ask_for(sort);
        match self.sorted.get(&sort) {
            Some(Some(program)) => program,
            _ => &self.any,
        }
    }

    /// Has it made once there is time, if it isn't there. Says whether it is.
    pub fn ask_for(&mut self, sort: Sort) -> bool {
        let made = self.sorted.get(&sort);
        if made.is_none() {
            self.wanted.insert(sort);
        }
        made.is_some_and(Option::is_some)
    }

    /// Makes one that was asked for, which takes longer than a frame may. Says whether there was any.
    pub unsafe fn make_wanted(&mut self, gl: &glow::Context) -> bool {
        let Some(sort) = self.wanted.iter().next().copied() else {
            return false;
        };
        self.wanted.remove(&sort);
        let made = unsafe { Program::new(gl, &sort.defines(), QUADS, self.cache.as_deref()) };
        match &made {
            Err(reason) => log::warn!("no program for {sort:?}: {reason}"),
            Ok(_) => {
                if let Some(cache) = &self.cache
                    && self.listed.insert(sort)
                {
                    let list = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(cache.join(SORTS));
                    let _ = list.and_then(|mut list| writeln!(list, "{}", sort.line()));
                }
            }
        }
        self.sorted.insert(sort, made.ok());
        true
    }
}
