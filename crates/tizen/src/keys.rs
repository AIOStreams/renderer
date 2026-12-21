use browser::Key;
use std::ffi::CStr;

/// With the names and codes the TV's browser gives the keys.
const NAMED: &[(&str, &str, u32)] = &[
    ("Up", "ArrowUp", 38),
    ("Down", "ArrowDown", 40),
    ("Left", "ArrowLeft", 37),
    ("Right", "ArrowRight", 39),
    ("Return", "Enter", 13),
    ("KP_Enter", "Enter", 13),
    ("BackSpace", "Backspace", 8),
    ("Escape", "Escape", 27),
    ("XF86Back", "GoBack", 10009),
    ("XF86AudioPlay", "MediaPlay", 415),
    ("XF86AudioPause", "MediaPause", 19),
    ("XF86PlayBack", "MediaPlayPause", 10252),
    ("XF86AudioStop", "MediaStop", 413),
    ("XF86AudioRewind", "MediaRewind", 412),
    ("XF86AudioForward", "MediaFastForward", 417),
    ("XF86AudioNext", "MediaTrackNext", 10233),
    ("XF86AudioPrev", "MediaTrackPrevious", 10232),
    ("XF86Red", "ColorF0Red", 403),
    ("XF86Green", "ColorF1Green", 404),
    ("XF86Yellow", "ColorF2Yellow", 405),
    ("XF86Blue", "ColorF3Blue", 406),
    ("XF86RaiseChannel", "ChannelUp", 427),
    ("XF86LowerChannel", "ChannelDown", 428),
    ("XF86Info", "Info", 457),
];

/// Those the TV keeps unless the window asks for them.
pub const GRABBED: &[&CStr] = &[
    c"XF86Back",
    c"XF86AudioPlay",
    c"XF86AudioPause",
    c"XF86PlayBack",
    c"XF86AudioStop",
    c"XF86AudioRewind",
    c"XF86AudioForward",
    c"XF86AudioNext",
    c"XF86AudioPrev",
    c"XF86Red",
    c"XF86Green",
    c"XF86Yellow",
    c"XF86Blue",
    c"XF86RaiseChannel",
    c"XF86LowerChannel",
    c"XF86Info",
];

pub fn key_of(name: &str, typed: Option<&str>, is_down: bool, repeats: u32) -> Option<Key> {
    let (name, code) = match NAMED.iter().find(|(own, ..)| *own == name) {
        Some(&(_, name, code)) => (name.to_string(), code),
        None => {
            let mut chars = typed?.chars();
            let char = chars
                .next()
                .filter(|c| !c.is_control() && chars.next().is_none())?;
            let code = match char.is_ascii_alphanumeric() {
                true => char.to_ascii_uppercase() as u32,
                false => 0,
            };
            (char.to_string(), code)
        }
    };
    Some(Key {
        name,
        code,
        is_down,
        repeats,
        modifiers: 0,
    })
}
