//! One block per line. What is not understood stays as text, so saving never changes it.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Title(u8),
    Bullet,
    Todo(bool),
    Quote,
    /// Several lines: a header, a line of dashes and the rows.
    Table,
}

impl Kind {
    pub fn mark(self) -> &'static str {
        match self {
            Kind::Text | Kind::Table => "",
            Kind::Title(1) => "# ",
            Kind::Title(2) => "## ",
            Kind::Title(_) => "### ",
            Kind::Bullet => "- ",
            Kind::Todo(false) => "- [ ] ",
            Kind::Todo(true) => "- [x] ",
            Kind::Quote => "> ",
        }
    }

    /// What Enter at the end of this block starts.
    pub fn next(self) -> Kind {
        match self {
            Kind::Bullet => Kind::Bullet,
            Kind::Todo(_) => Kind::Todo(false),
            _ => Kind::Text,
        }
    }
}

const MARKS: [Kind; 8] = [
    Kind::Todo(false),
    Kind::Todo(true),
    Kind::Title(3),
    Kind::Title(2),
    Kind::Title(1),
    Kind::Bullet,
    Kind::Quote,
    Kind::Text,
];

pub fn line(line: &str) -> (Kind, &str) {
    MARKS.iter().find_map(|&k| line.strip_prefix(k.mark()).map(|rest| (k, rest))).unwrap_or((Kind::Text, line))
}

fn is_divider(line: &str) -> bool {
    line.starts_with('|') && line.contains('-') && line.chars().all(|c| "|-: ".contains(c))
}

/// The blocks of a text: one per line, except a table, which is one.
pub fn blocks(text: &str) -> Vec<(Kind, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].starts_with('|') && lines.get(i + 1).is_some_and(|l| is_divider(l)) {
            let end = (i..lines.len()).find(|&j| !lines[j].starts_with('|')).unwrap_or(lines.len());
            found.push((Kind::Table, lines[i..end].join("\n")));
            i = end;
        } else {
            let (kind, rest) = line(lines[i]);
            found.push((kind, rest.to_string()));
            i += 1;
        }
    }
    found
}

/// The cells of a table, without the line of dashes. A `\|` is a bar inside a cell.
pub fn cells(table: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = table
        .lines()
        .enumerate()
        .filter(|(i, _)| *i != 1)
        .map(|(_, line)| {
            let inner = line.trim().strip_prefix('|').unwrap_or(line);
            let inner = inner.strip_suffix('|').filter(|s| !s.ends_with('\\')).unwrap_or(inner);
            let mut row = vec![String::new()];
            let mut escaped = false;
            for c in inner.chars() {
                match c {
                    '|' if !escaped => row.push(String::new()),
                    '|' => {
                        let cell = row.last_mut().expect("never empty");
                        cell.pop();
                        cell.push('|');
                    }
                    _ => row.last_mut().expect("never empty").push(c),
                }
                escaped = c == '\\';
            }
            row.into_iter().map(|c| c.trim().to_string()).collect()
        })
        .collect();
    let width = rows.iter().map(Vec::len).max().unwrap_or(1);
    rows.iter_mut().for_each(|r| r.resize(width, String::new()));
    rows
}

pub fn table(rows: &[Vec<String>]) -> String {
    let line = |row: &[String]| format!("| {} |", row.iter().map(|c| c.replace('|', "\\|")).collect::<Vec<_>>().join(" | "));
    let width = rows.first().map_or(1, Vec::len);
    let mut out = vec![line(&rows[0]), format!("|{}", " --- |".repeat(width))];
    out.extend(rows[1..].iter().map(|r| line(r)));
    out.join("\n")
}

/// The file of a line that is only a picture: `![words](file)`.
pub fn picture(text: &str) -> Option<String> {
    let (_, rest) = text.trim().strip_prefix("![")?.split_once("](")?;
    let target = rest.strip_suffix(')')?;
    (!target.is_empty() && !target.contains("://")).then(|| target.replace("%20", " "))
}

/// The kind a block turns into by what was just typed at its start.
pub fn typed(kind: Kind, text: &str) -> Option<(Kind, &str)> {
    if kind == Kind::Bullet || kind == Kind::Text {
        for (mark, todo) in [("[] ", false), ("[ ] ", false), ("[x] ", true)] {
            if let Some(rest) = text.strip_prefix(mark) {
                return Some((Kind::Todo(todo), rest));
            }
        }
    }
    if kind != Kind::Text {
        return None;
    }
    Some(line(text)).filter(|(k, _)| *k != Kind::Text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_written_back_as_it_was_read() {
        let file = "# A\n## B\n### C\n#### D\n\n- e\n- [ ] f\n- [x] g\n> h\n| i | j |\n  - k";
        let back: Vec<String> = file.split('\n').map(|l| line(l)).map(|(k, t)| format!("{}{t}", k.mark())).collect();
        assert_eq!(back.join("\n"), file);
    }

    #[test]
    fn marks_typed_at_the_start_shape_the_block() {
        assert_eq!(typed(Kind::Text, "## x"), Some((Kind::Title(2), "x")));
        assert_eq!(typed(Kind::Bullet, "[] "), Some((Kind::Todo(false), "")));
        assert_eq!(typed(Kind::Title(1), "- x"), None);
        assert_eq!(typed(Kind::Text, "#x"), None);
    }

    #[test]
    fn tables_and_pictures() {
        let text = "a\n| h | i |\n|---|:-:|\n| 1 | x \\| y |\nb\n| not a table |";
        let found = blocks(text);
        assert_eq!(found.iter().map(|f| f.0).collect::<Vec<_>>(), [Kind::Text, Kind::Table, Kind::Text, Kind::Text]);
        assert_eq!(found.iter().map(|(k, t)| format!("{}{t}", k.mark())).collect::<Vec<_>>().join("\n"), text);
        let rows = cells(&found[1].1);
        assert_eq!(rows, [["h", "i"], ["1", "x | y"]]);
        assert_eq!(cells(&table(&rows)), rows);
        assert_eq!(picture("![](a%20b.assets/x.png)").as_deref(), Some("a b.assets/x.png"));
        assert_eq!(picture("![](https://x/y.png)"), None);
    }
}
