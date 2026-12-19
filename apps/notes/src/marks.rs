//! The marks inside a line, written as other programs understand them: markdown, the little HTML it lacks and
//! `[[links]]` as in Obsidian.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Highlight,
    Link,
    Color(u32),
    /// The signs themselves, shown faded.
    Syntax,
}

const SPAN: &str = "<span style=\"color:#";

/// Where each `open ... close` is: the sign, what is inside, the sign.
fn pairs(text: &str, open: &str, close: &str) -> Vec<(Range<usize>, Range<usize>, Range<usize>)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find(open).map(|i| i + from) {
        let inside = start + open.len();
        let Some(end) = text[inside..].find(close).map(|i| i + inside) else { break };
        let body = &text[inside..end];
        // "2 ** 3 ** 4" is arithmetic, not bold.
        if !body.is_empty() && !body.starts_with(' ') && !body.ends_with(' ') {
            found.push((start..inside, inside..end, end..end + close.len()));
            from = end + close.len();
        } else {
            from = inside;
        }
    }
    found
}

/// Single asterisks, two by two.
fn italics(text: &str) -> Vec<(Range<usize>, Range<usize>, Range<usize>)> {
    let b = text.as_bytes();
    let lone: Vec<usize> = (0..b.len()).filter(|&i| b[i] == b'*' && (i == 0 || b[i - 1] != b'*') && b.get(i + 1) != Some(&b'*')).collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 1 < lone.len() {
        let (a, z) = (lone[i], lone[i + 1]);
        let body = &text[a + 1..z];
        if !body.is_empty() && !body.starts_with(' ') && !body.ends_with(' ') {
            found.push((a..a + 1, a + 1..z, z..z + 1));
            i += 2;
        } else {
            i += 1;
        }
    }
    found
}

pub fn spans(text: &str) -> Vec<(Range<usize>, Mark)> {
    let mut all = Vec::new();
    let kinds = [("**", "**", Mark::Bold), ("~~", "~~", Mark::Strike), ("==", "==", Mark::Highlight), ("<u>", "</u>", Mark::Underline)];
    let found = kinds.iter().flat_map(|&(o, c, m)| pairs(text, o, c).into_iter().map(move |p| (p, m)));
    for ((a, body, z), mark) in found.chain(italics(text).into_iter().map(|p| (p, Mark::Italic))) {
        all.extend([(a, Mark::Syntax), (body, mark), (z, Mark::Syntax)]);
    }
    for (a, body, z) in pairs(text, SPAN, "</span>") {
        // Inside: `rrggbb">words`.
        let inner = &text[body.clone()];
        let Some(color) = inner.get(..6).and_then(|h| u32::from_str_radix(h, 16).ok()).filter(|_| inner.get(6..8) == Some("\">")) else { continue };
        all.extend([(a.start..body.start + 8, Mark::Syntax), (body.start + 8..body.end, Mark::Color(color)), (z, Mark::Syntax)]);
    }
    for (a, body, z) in pairs(text, "[[", "]]") {
        let shown = text[body.clone()].find('|').map_or(body.start, |i| body.start + i + 1);
        all.extend([(a.start..shown, Mark::Syntax), (shown..body.end, Mark::Link), (z, Mark::Syntax)]);
    }
    all.retain(|(r, _)| !r.is_empty());
    all
}

/// The spans cut so that none overlaps another, each piece with all its marks.
pub fn flat(spans: &[(Range<usize>, Mark)]) -> Vec<(Range<usize>, Vec<Mark>)> {
    let mut cuts: Vec<usize> = spans.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
    cuts.sort();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|w| {
            let marks: Vec<Mark> = spans.iter().filter(|(r, _)| r.start <= w[0] && r.end >= w[1]).map(|(_, m)| *m).collect();
            (!marks.is_empty()).then(|| (w[0]..w[1], marks))
        })
        .collect()
}

/// Without the spaces a double click takes along.
fn trimmed(text: &str, sel: Range<usize>) -> Range<usize> {
    let part = &text[sel.clone()];
    let start = sel.start + (part.len() - part.trim_start().len());
    start..start + part.trim().len()
}

/// Puts the signs around the selection, or takes them off if it has them. Returns the text and the selection.
pub fn toggle(text: &str, sel: Range<usize>, open: &str, close: &str) -> (String, Range<usize>) {
    let sel = trimmed(text, sel);
    let (before, inner, after) = (&text[..sel.start], &text[sel.clone()], &text[sel.end..]);
    let stars = |s: &mut dyn Iterator<Item = char>| s.take_while(|&c| c == '*').count();
    let around = match open {
        // One asterisk inside two is bold, not italic.
        "*" => stars(&mut before.chars().rev()) % 2 == 1 && stars(&mut after.chars()) % 2 == 1,
        _ => before.ends_with(open) && after.starts_with(close),
    };
    if around {
        let out = format!("{}{inner}{}", &before[..before.len() - open.len()], &after[close.len()..]);
        return (out, sel.start - open.len()..sel.end - open.len());
    }
    let within = inner.len() >= open.len() + close.len() && inner.starts_with(open) && inner.ends_with(close) && !(open == "*" && inner.starts_with("**"));
    if within {
        let body = &inner[open.len()..inner.len() - close.len()];
        return (format!("{before}{body}{after}"), sel.start..sel.start + body.len());
    }
    (format!("{before}{open}{inner}{close}{after}"), sel.start + open.len()..sel.end + open.len())
}

/// Gives the selection a color, replacing the one it had; `None` takes it off.
pub fn color(text: &str, sel: Range<usize>, color: Option<u32>) -> (String, Range<usize>) {
    let sel = trimmed(text, sel);
    let (mut before, inner, mut after) = (text[..sel.start].to_string(), text[sel.clone()].to_string(), &text[sel.end..]);
    if let Some(at) = before.rfind(SPAN)
        && before[at..].find('>') == Some(before.len() - at - 1)
        && let Some(rest) = after.strip_prefix("</span>")
    {
        before.truncate(at);
        after = rest;
    }
    let (open, close) = color.map_or((String::new(), ""), |c| (format!("{SPAN}{c:06x}\">"), "</span>"));
    let start = before.len() + open.len();
    (format!("{before}{open}{inner}{close}{after}"), start..start + inner.len())
}

/// The line without its signs, the marks over it, and where each of its bytes is in the written one.
pub struct Shown {
    pub text: String,
    pub marks: Vec<(Range<usize>, Vec<Mark>)>,
    pieces: Vec<(usize, usize)>,
}

impl Shown {
    pub fn written(&self, at: usize) -> usize {
        self.pieces.iter().rev().find(|(shown, _)| *shown <= at).map_or(at, |(shown, source)| source + at - shown)
    }
}

pub fn shown(text: &str) -> Shown {
    let mut out = Shown { text: String::new(), marks: Vec::new(), pieces: Vec::new() };
    let keep = |out: &mut Shown, from: usize, to: usize, marks: Vec<Mark>| {
        if from >= to {
            return;
        }
        let start = out.text.len();
        out.pieces.push((start, from));
        out.text.push_str(&text[from..to]);
        if !marks.is_empty() {
            out.marks.push((start..out.text.len(), marks));
        }
    };
    let mut at = 0;
    for (range, marks) in flat(&spans(text)) {
        keep(&mut out, at, range.start, Vec::new());
        if !marks.contains(&Mark::Syntax) {
            keep(&mut out, range.start, range.end, marks);
        }
        at = range.end;
    }
    keep(&mut out, at, text.len(), Vec::new());
    out
}

/// The name a `[[...]]` points at.
fn target(body: &str) -> &str {
    body.split(['|', '#']).next().unwrap_or("").trim()
}

pub fn links(text: &str) -> Vec<&str> {
    text.lines().flat_map(|l| pairs(l, "[[", "]]").into_iter().map(move |(_, body, _)| target(&l[body]))).collect()
}

/// The link under the cursor.
pub fn link_at(text: &str, at: usize) -> Option<&str> {
    pairs(text, "[[", "]]").into_iter().find(|(a, _, z)| at >= a.start && at <= z.end).map(|(_, body, _)| target(&text[body]))
}

/// Points the links to `old` at `new`. `None` if there were none.
pub fn relink(text: &str, old: &str, new: &str) -> Option<String> {
    let mut out = String::new();
    let mut done = 0;
    for (at, _) in text.match_indices("[[") {
        let rest = &text[at + 2..];
        let Some(end) = rest.find("]]") else { break };
        let name = rest[..end].split(['|', '#']).next().unwrap_or("");
        if name.trim().to_lowercase() == old.to_lowercase() && at + 2 >= done {
            out.push_str(&text[done..at + 2]);
            out.push_str(new);
            done = at + 2 + name.len();
        }
    }
    (done > 0).then(|| out + &text[done..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_go_on_and_off() {
        let (bold, sel) = toggle("a word b", 2..7, "**", "**");
        assert_eq!((bold.as_str(), &bold[sel.clone()]), ("a **word** b", "word"));
        assert_eq!(toggle(&bold, sel.clone(), "**", "**").0, "a word b");
        let (both, sel) = toggle(&bold, sel, "*", "*");
        assert_eq!(both, "a ***word*** b");
        assert_eq!(toggle(&both, sel, "*", "*").0, "a **word** b");

        let (red, sel) = color("hi", 0..2, Some(0xff0000));
        let (blue, sel2) = color(&red, sel, Some(0x0000ff));
        assert_eq!(&blue[sel2.clone()], "hi");
        assert_eq!(spans(&blue)[1].1, Mark::Color(0x0000ff));
        assert_eq!(color(&blue, sel2, None).0, "hi");
    }

    #[test]
    fn marks_are_found_and_arithmetic_is_not() {
        assert!(spans("2 ** 3 ** 4, a == b == c, 5 * 6 * 7").is_empty());
        let marks = flat(&spans("**[[n|x]]**"));
        assert!(marks.iter().any(|(_, m)| m.contains(&Mark::Bold) && m.contains(&Mark::Link)));
    }

    #[test]
    fn signs_are_not_shown_and_clicks_land_where_written() {
        let line = "a **bold** [[Note|link]].";
        let s = shown(line);
        assert_eq!(s.text, "a bold link.");
        assert_eq!(&line[s.written(2)..s.written(2) + 4], "bold");
        assert_eq!(&line[s.written(7)..s.written(7) + 4], "link");
    }

    #[test]
    fn links_follow_a_rename() {
        let text = "[[Old]] and [[old|that]] but not [[Older]] [[old#part]]";
        assert_eq!(relink(text, "Old", "New").unwrap(), "[[New]] and [[New|that]] but not [[Older]] [[New#part]]");
        assert_eq!(relink("nothing", "a", "b"), None);
        assert_eq!(links(text), ["Old", "old", "Older", "old"]);
        assert_eq!(link_at("see [[A]] now", 6), Some("A"));
    }
}
