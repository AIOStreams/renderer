use crate::sdl::KeyboardEvent;
use browser::Key;

/// With the names and codes the TV's browser gives the keys.
const NAMED: &[(i32, &str, u32)] = &[
    (40, "Enter", 13),
    (88, "Enter", 13),
    (41, "Escape", 27),
    (42, "Backspace", 8),
    (43, "Tab", 9),
    (44, " ", 32),
    (74, "Home", 36),
    (75, "PageUp", 33),
    (76, "Delete", 46),
    (77, "End", 35),
    (78, "PageDown", 34),
    (79, "ArrowRight", 39),
    (80, "ArrowLeft", 37),
    (81, "ArrowDown", 40),
    (82, "ArrowUp", 38),
    (72, "MediaPause", 19),
    (258, "MediaTrackNext", 425),
    (259, "MediaTrackPrevious", 424),
    (260, "MediaStop", 413),
    (261, "MediaPlay", 415),
    (285, "MediaRewind", 412),
    (286, "MediaFastForward", 417),
    // LG's own SDL numbers these apart, with no keycode.
    (300, "ChannelUp", 33),
    (301, "ChannelDown", 34),
    (450, "MediaPlay", 415),
    (451, "MediaFastForward", 417),
    (452, "MediaRewind", 412),
    (480, "ChannelUp", 33),
    (481, "ChannelDown", 34),
    (482, "GoBack", 461),
    (486, "ColorF0Red", 403),
    (487, "ColorF1Green", 404),
    (488, "ColorF2Yellow", 405),
    (489, "ColorF3Blue", 406),
    (495, "Guide", 458),
];

pub fn key_of(event: &KeyboardEvent, repeats: u32) -> Option<Key> {
    let is_down = event.kind == crate::sdl::KEYDOWN;
    let named = NAMED
        .iter()
        .find(|(scancode, ..)| *scancode == event.scancode);
    let (name, code) = match named {
        Some(&(_, name, code)) => (name.to_string(), code),
        None => {
            let char = char::from_u32(event.sym as u32).filter(|c| c.is_ascii_graphic())?;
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
