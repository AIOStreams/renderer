//! The system's fonts, for characters that the page's own lack.
use crate::FontFamilyName;
use blitz_dom::{BULLET_FONT, FontContext};
use parley::fontique::{
    Blob, Collection, CollectionOptions, FamilyId, FontInfoOverride, FontStyle, FontWeight,
    FontWidth, GenericFamily, Script, SourceCache, SourceKind,
};
use skrifa::{FontRef, MetadataProvider};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use unicode_script::UnicodeScript;

static SYSTEM: OnceLock<Mutex<Collection>> = OnceLock::new();

/// Families to try for a script, the best first. The system's own list leaves many of them out.
#[cfg(not(target_vendor = "apple"))]
const FOR_SCRIPTS: &[(&[u8; 4], &[&str])] = &[
    (b"Arab", &["Noto Naskh Arabic UI", "Noto Naskh Arabic"]),
    (b"Armn", &["Noto Sans Armenian"]),
    (b"Beng", &["Noto Sans Bengali UI", "Noto Sans Bengali"]),
    (b"Bopo", &["Noto Sans CJK TC", "Noto Sans CJK SC"]),
    (b"Cyrl", &[]),
    (
        b"Deva",
        &["Noto Sans Devanagari UI", "Noto Sans Devanagari"],
    ),
    (b"Ethi", &["Noto Sans Ethiopic"]),
    (b"Geor", &["Noto Sans Georgian"]),
    (b"Grek", &[]),
    (b"Gujr", &["Noto Sans Gujarati UI", "Noto Sans Gujarati"]),
    (b"Guru", &["Noto Sans Gurmukhi UI", "Noto Sans Gurmukhi"]),
    (b"Hang", &["Noto Sans CJK KR"]),
    (b"Hani", &["Noto Sans CJK SC", "Noto Sans CJK JP"]),
    (b"Hebr", &["Noto Sans Hebrew"]),
    (b"Hira", &["Noto Sans CJK JP"]),
    (b"Kana", &["Noto Sans CJK JP"]),
    (b"Khmr", &["Noto Sans Khmer UI", "Noto Sans Khmer"]),
    (b"Knda", &["Noto Sans Kannada UI", "Noto Sans Kannada"]),
    (b"Laoo", &["Noto Sans Lao UI", "Noto Sans Lao"]),
    (b"Latn", &[]),
    (b"Mlym", &["Noto Sans Malayalam UI", "Noto Sans Malayalam"]),
    (b"Mymr", &["Noto Sans Myanmar UI", "Noto Sans Myanmar"]),
    (b"Orya", &["Noto Sans Oriya UI", "Noto Sans Oriya"]),
    (b"Sinh", &["Noto Sans Sinhala UI", "Noto Sans Sinhala"]),
    (b"Taml", &["Noto Sans Tamil UI", "Noto Sans Tamil"]),
    (b"Telu", &["Noto Sans Telugu UI", "Noto Sans Telugu"]),
    (b"Thai", &["Noto Sans Thai UI", "Noto Sans Thai"]),
    (b"Tibt", &["Noto Sans Tibetan", "Noto Serif Tibetan"]),
    (b"Zyyy", &["Roboto"]),
];

#[cfg(target_vendor = "apple")]
const FOR_SCRIPTS: &[(&[u8; 4], &[&str])] = &[
    (b"Arab", &["Geeza Pro"]),
    (b"Armn", &["Noto Sans Armenian"]),
    (b"Beng", &["Kohinoor Bangla"]),
    (b"Bopo", &["PingFang TC", "Hiragino Sans"]),
    (b"Cyrl", &["Arial"]),
    (b"Deva", &["Kohinoor Devanagari"]),
    (b"Ethi", &["Kefa III", "Kefa"]),
    (b"Geor", &["Helvetica Neue"]),
    (b"Grek", &["Arial"]),
    (b"Gujr", &["Kohinoor Gujarati"]),
    (b"Guru", &["Mukta Mahee"]),
    (b"Hang", &["Apple SD Gothic Neo"]),
    (b"Hani", &["PingFang SC", "Hiragino Sans"]),
    (b"Hebr", &["Arial Hebrew"]),
    (b"Hira", &["Hiragino Sans"]),
    (b"Kana", &["Hiragino Sans"]),
    (b"Khmr", &["Khmer Sangam MN"]),
    (b"Knda", &["Noto Sans Kannada"]),
    (b"Laoo", &["Lao Sangam MN"]),
    (b"Latn", &["Arial"]),
    (b"Mlym", &["Malayalam Sangam MN"]),
    (b"Mymr", &["Myanmar Sangam MN"]),
    (b"Orya", &["Noto Sans Oriya"]),
    (b"Sinh", &["Sinhala Sangam MN"]),
    (b"Taml", &["Tamil Sangam MN"]),
    (b"Telu", &["Kohinoor Telugu"]),
    (b"Thai", &["Thonburi"]),
    (b"Tibt", &["Kailasa"]),
    (b"Zyyy", &["Arial"]),
];

/// Tried last for all of them, as symbols count as part of the text before them.
#[cfg(not(target_vendor = "apple"))]
const SYMBOLS: &[&str] = &[
    "Noto Sans Symbols",
    MORE_SYMBOLS,
    "Noto Sans CJK JP",
    "Droid Sans Mono",
];

#[cfg(target_vendor = "apple")]
const SYMBOLS: &[&str] = &["Apple Symbols", "Zapf Dingbats", "STIX Two Math", "Menlo"];

/// A second file of the same family, which would never be looked in under that name.
const MORE_SYMBOLS: &str = "Noto Sans Symbols 2";
const MORE_SYMBOLS_FILE: &str = "/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf";

#[cfg(target_vendor = "apple")]
const GENERIC: &[(GenericFamily, &[&str])] = &[
    (GenericFamily::Monospace, &["Menlo"]),
    (GenericFamily::Emoji, &["Apple Color Emoji"]),
];
#[cfg(not(target_vendor = "apple"))]
const GENERIC: &[(GenericFamily, &[&str])] = &[
    (
        GenericFamily::Monospace,
        &["Droid Sans Mono", "Cutive Mono"],
    ),
    // The larger one has pictures of "no glyph" for flags.
    (
        GenericFamily::Emoji,
        &["Noto Color Emoji Flags", "Noto Color Emoji"],
    ),
];

pub fn system() -> FontContext {
    let mut fonts = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    fonts.register_fonts(Blob::new(Arc::new(BULLET_FONT)), None);
    if let Ok(file) = std::fs::read(MORE_SYMBOLS_FILE) {
        let named = FontInfoOverride {
            family_name: Some(MORE_SYMBOLS),
            ..Default::default()
        };
        fonts.register_fonts(Blob::new(Arc::new(file)), Some(named));
    }
    for (kind, names) in GENERIC {
        let mut found = ids(&mut fonts, names);
        found.extend(fonts.generic_families(*kind));
        fonts.set_generic_families(*kind, found.into_iter());
    }
    let symbols = ids(&mut fonts, SYMBOLS);
    for (script, names) in FOR_SCRIPTS {
        let script = Script::from_bytes(**script);
        let mut found = ids(&mut fonts, names);
        found.extend(fonts.fallback_families(script));
        found.extend(&symbols);
        fonts.set_fallbacks(script, found.into_iter());
    }
    let _ = SYSTEM.set(Mutex::new(fonts.clone()));
    FontContext {
        collection: fonts,
        source_cache: SourceCache::new_shared(),
    }
}

pub fn file(name: &FontFamilyName, bold: bool) -> Option<(PathBuf, u32)> {
    let mut fonts = SYSTEM.get()?.lock().unwrap();
    let weight = if bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let id = match name {
        FontFamilyName::Named(name) => fonts.family_id(name),
        FontFamilyName::Generic(generic) => fonts.generic_families(*generic).next(),
    }?;
    face_file(&mut fonts, id, weight)
}

pub fn file_with(family: &str, ch: char) -> Option<(PathBuf, u32)> {
    let script = Script::from_bytes(ch.script().short_name().as_bytes().try_into().ok()?);
    let files: Vec<_> = {
        let mut fonts = SYSTEM.get()?.lock().unwrap();
        let mut ids: Vec<FamilyId> = fonts.family_id(family).into_iter().collect();
        ids.extend(fonts.fallback_families(script));
        ids.into_iter()
            .filter_map(|id| face_file(&mut fonts, id, FontWeight::NORMAL))
            .collect()
    };
    files
        .into_iter()
        .find(|(path, index)| has(path, *index, ch))
}

fn face_file(fonts: &mut Collection, id: FamilyId, weight: FontWeight) -> Option<(PathBuf, u32)> {
    let family = fonts.family(id)?;
    let font = family.match_font(FontWidth::NORMAL, FontStyle::Normal, weight, false)?;
    match &font.source().kind {
        SourceKind::Path(path) => Some((path.to_path_buf(), font.index())),
        SourceKind::Memory(_) => None,
    }
}

fn has(path: &Path, index: u32, ch: char) -> bool {
    let Ok(data) = std::fs::read(path) else {
        return false;
    };
    FontRef::from_index(&data, index).is_ok_and(|font| font.charmap().map(ch).is_some())
}

fn ids(fonts: &mut Collection, names: &[&str]) -> Vec<FamilyId> {
    names
        .iter()
        .filter_map(|name| fonts.family_id(name))
        .collect()
}
