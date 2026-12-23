//! Fonts a page makes from bytes, as its `FontFace`s.
use crate::{Document, FontFamilyName, system_font};
use blitz_dom::decode_font_bytes;
use blitz_dom::net::{FontFaceOverrides, Resource, ResourceLoadResponse};
use blitz_dom::text::FaceDescriptors;
use blitz_traits::net::Bytes;
use parley::fontique::{FontStyle, FontWeight, FontWidth};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub struct Face {
    family: String,
    data: Arc<[u8]>,
    weight: FontWeight,
    style: FontStyle,
}

impl Face {
    fn is_like(&self, other: &Face) -> bool {
        (&self.family, self.weight, self.style) == (&other.family, other.weight, other.style)
    }
}

pub enum FontSource {
    /// At its index in a file.
    System(PathBuf, u32),
    /// By the number the page gave the face.
    Page(u32, Arc<[u8]>),
}

pub fn is_font(data: &[u8]) -> bool {
    skrifa::raw::FileRef::new(&decode_font_bytes(data)).is_ok()
}

impl Document {
    pub fn add_font_face(
        &mut self,
        number: u32,
        family: &str,
        data: &[u8],
        weight: f32,
        is_italic: bool,
    ) {
        let face = Face {
            family: family.into(),
            data: decode_font_bytes(data).into(),
            weight: FontWeight::new(weight),
            style: if is_italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
        };
        self.register(&face);
        self.faces.insert(number, face);
    }

    pub fn remove_font_face(&mut self, number: u32) {
        let Some(gone) = self.faces.remove(&number) else {
            return;
        };
        let width = FontWidth::NORMAL;
        self.doc
            .unregister_font(&gone.family, width, gone.style, gone.weight);
        // The collection takes out every face of the family that looks the same.
        let kept: Vec<Face> = self
            .faces
            .values()
            .filter(|face| face.is_like(&gone))
            .cloned()
            .collect();
        for face in &kept {
            self.register(face);
        }
        self.is_settled = false;
    }

    fn register(&mut self, face: &Face) {
        let descriptors = FaceDescriptors {
            weight: Some((face.weight, face.weight)),
            style: Some((face.style, face.style)),
            width: Some((FontWidth::NORMAL, FontWidth::NORMAL)),
        };
        let overrides = FontFaceOverrides {
            family_name: Some(face.family.clone()),
            descriptors,
        };
        self.doc.load_resource(ResourceLoadResponse {
            request_id: usize::MAX,
            node_id: None,
            request_url: String::new(),
            resolved_url: None,
            result: Ok(Resource::Font(
                Bytes::from_owner(face.data.clone()),
                overrides,
            )),
        });
        self.is_settled = false;
    }

    /// The first family of a CSS `font-family` list that the page or the system has.
    pub fn font_source(&self, families: &str, bold: bool) -> Option<FontSource> {
        let weight = if bold { 700.0 } else { 400.0 };
        let mut names = FontFamilyName::parse_css_list(families).flatten();
        names.find_map(|name| {
            if let FontFamilyName::Named(family) = &name {
                let own = self
                    .faces
                    .iter()
                    .filter(|(_, f)| f.family.eq_ignore_ascii_case(family));
                let nearest = own.min_by(|(_, a), (_, b)| {
                    let off = |face: &Face| (face.weight.value() - weight).abs();
                    off(a).total_cmp(&off(b))
                });
                if let Some((number, face)) = nearest {
                    return Some(FontSource::Page(*number, face.data.clone()));
                }
            }
            let (path, index) = system_font(&name, bold)?;
            Some(FontSource::System(path, index))
        })
    }
}
