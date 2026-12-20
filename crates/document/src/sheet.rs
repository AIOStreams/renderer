/// The last of Unicode's Latin Extended-B. The system's fonts draw other scripts.
const LAST_LATIN: u32 = 0x24F;

/// A sheet as it goes in the page: addresses in it start from the page, not from its own folder, and
/// faces without Latin letters are left out, as every face named is loaded at once.
pub fn prepare(css: &str, path: &str) -> String {
    // Stylo knows these in Firefox alone.
    let css = css
        .replace("-webkit-line-clamp", "line-clamp")
        .replace("-webkit-box;", "block;")
        .replace("-webkit-box}", "block}");
    let css = select_views(&register_resets(&css));
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let mut out = String::with_capacity(css.len());
    let mut rest = css.as_str();
    while let Some(at) = rest.find("@font-face") {
        rebase(&rest[..at], folder, &mut out);
        let end = rest[at..].find('}').map_or(rest.len(), |end| at + end + 1);
        if is_latin(&rest[at..end]) {
            rebase(&rest[at..end], folder, &mut out);
        }
        rest = &rest[end..];
    }
    rebase(rest, folder, &mut out);
    out
}

/// Registers the variables that a rule sets on every box, as each box computes those it is given.
fn register_resets(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(open) = rest.find("{--") {
        let start = rest[..open].rfind(['{', '}', ';']).map_or(0, |at| at + 1);
        let Some(end) = rest[open..].find('}').map(|len| open + len) else {
            break;
        };
        let variables = variables_for_all(&rest[start..open], &rest[open + 1..end]);
        out.push_str(&rest[..start]);
        match variables {
            Some(variables) => {
                for (name, value) in variables {
                    out.push_str(&format!(
                        "@property {name}{{syntax:\"*\";inherits:false;initial-value:{value}}}"
                    ));
                }
            }
            None => out.push_str(&rest[start..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn variables_for_all<'a>(selector: &str, rule: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let has = |wanted: &str| {
        let mut parts = selector
            .split(',')
            .map(|part| part.trim().replace("::", ":"));
        parts.any(|part| part == wanted)
    };
    if !(has("*") && has(":before") && has(":after")) {
        return None;
    }
    let declarations = rule.split(';').filter(|one| !one.trim().is_empty());
    declarations
        .map(|one| {
            let (name, value) = one.split_once(':')?;
            (name.starts_with("--") && !value.contains("var(")).then_some((name, value))
        })
        .collect()
}

/// Selects the pseudo-elements of view transitions as the elements they are here.
fn select_views(css: &str) -> String {
    let mut parts = css.split("::view-transition");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.push_str(" view-transition");
        let named = part.split_once('(').and_then(|(kind, rest)| {
            let is_kind = matches!(kind, "-group" | "-image-pair" | "-old" | "-new");
            let (name, rest) = rest.split_once(')').filter(|_| is_kind)?;
            Some((kind, name.trim(), rest))
        });
        let Some((kind, name, rest)) = named else {
            out.push_str(part);
            continue;
        };
        out.push_str(kind);
        if name != "*" {
            out.push_str(&format!("[name=\"{name}\"]"));
        }
        out.push_str(rest);
    }
    out
}

fn rebase(css: &str, folder: &str, out: &mut String) {
    let mut parts = css.split("url(");
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        out.push_str("url(");
        let (quote, address) = match part.as_bytes().first() {
            Some(b'"' | b'\'') => part.split_at(1),
            _ => ("", part),
        };
        out.push_str(quote);
        let is_whole = address.starts_with(['/', '#'])
            || address
                .split(['/', ')'])
                .next()
                .is_some_and(|s| s.contains(':'));
        if is_whole {
            out.push_str(address);
            continue;
        }
        let (mut folder, mut address) = (folder, address);
        while let Some(above) = address.strip_prefix("../") {
            address = above;
            folder = folder.rsplit_once('/').map_or("", |(folder, _)| folder);
        }
        if !folder.is_empty() {
            out.push_str(folder);
            out.push('/');
        }
        out.push_str(address.trim_start_matches("./"));
    }
}

fn is_latin(face: &str) -> bool {
    let Some((_, ranges)) = face.split_once("unicode-range:") else {
        return true;
    };
    let ranges = ranges.split([';', '}']).next().unwrap_or_default();
    ranges.split(',').any(|range| {
        let first = range
            .trim()
            .trim_start_matches(['U', 'u'])
            .trim_start_matches('+');
        let first = first
            .split('-')
            .next()
            .unwrap_or_default()
            .replace('?', "0");
        u32::from_str_radix(&first, 16).is_ok_and(|first| first <= LAST_LATIN)
    })
}
