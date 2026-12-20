//! Narrowing what is listed by kind, size and date. Applies to the names shown, so it works over a folder and over
//! search results alike.

use std::time::{Duration, SystemTime};

use crate::i18n::tr;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Kind {
    #[default]
    Any,
    Folders,
    Documents,
    Images,
    Audio,
    Video,
    Archives,
    Code,
    Programs,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Size {
    #[default]
    Any,
    Empty,
    Small,
    Over1Mb,
    Over100Mb,
    Over1Gb,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Date {
    #[default]
    Any,
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Filter {
    pub kind: Kind,
    pub size: Size,
    pub date: Date,
}

pub const KINDS: [(Kind, &str, &str); 9] = [
    (Kind::Any, "Any", "Cualquiera"),
    (Kind::Folders, "Folders", "Carpetas"),
    (Kind::Documents, "Documents", "Documentos"),
    (Kind::Images, "Images", "Imágenes"),
    (Kind::Audio, "Audio", "Audio"),
    (Kind::Video, "Video", "Vídeo"),
    (Kind::Archives, "Archives", "Comprimidos"),
    (Kind::Code, "Code", "Código"),
    (Kind::Programs, "Programs", "Programas"),
];
pub const SIZES: [(Size, &str, &str); 6] = [
    (Size::Any, "Any", "Cualquiera"),
    (Size::Empty, "Empty", "Vacío"),
    (Size::Small, "Under 1 MB", "Menos de 1 MB"),
    (Size::Over1Mb, "Over 1 MB", "Más de 1 MB"),
    (Size::Over100Mb, "Over 100 MB", "Más de 100 MB"),
    (Size::Over1Gb, "Over 1 GB", "Más de 1 GB"),
];
pub const DATES: [(Date, &str, &str); 5] = [
    (Date::Any, "Any", "Cualquiera"),
    (Date::Day, "Last 24 hours", "Últimas 24 horas"),
    (Date::Week, "Last 7 days", "Últimos 7 días"),
    (Date::Month, "Last 30 days", "Últimos 30 días"),
    (Date::Year, "Last year", "Último año"),
];

/// What was typed in the search box: the name looked for and the filters written with it,
/// like `kind:image >100mb report`.
#[derive(Default, Debug, PartialEq)]
pub struct Query {
    pub text: String,
    filter: Filter,
    /// A kind that is no group is an extension: `kind:pdf`.
    extension: Option<String>,
    /// Bytes: more than, and less than.
    over: Option<u64>,
    under: Option<u64>,
}

fn bytes(text: &str) -> Option<u64> {
    let at = text.find(|c: char| c.is_ascii_alphabetic())?;
    let unit = match &text[at..] {
        "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        _ => return None,
    };
    let number: f64 = text[..at].replace(',', ".").parse().ok()?;
    (number >= 0.0).then_some((number * unit) as u64)
}

fn kind_named(word: &str) -> Option<Kind> {
    Some(match word {
        "folder" | "folders" | "carpeta" | "carpetas" => Kind::Folders,
        "document" | "documents" | "documento" | "documentos" => Kind::Documents,
        "image" | "images" | "imagen" | "imágenes" | "imagenes" | "photo" | "foto" | "fotos" => Kind::Images,
        "audio" => Kind::Audio,
        "video" | "videos" | "vídeo" | "vídeos" => Kind::Video,
        "archive" | "archives" | "comprimido" | "comprimidos" => Kind::Archives,
        "code" | "código" | "codigo" => Kind::Code,
        "program" | "programs" | "programa" | "programas" => Kind::Programs,
        _ => return None,
    })
}

fn date_named(word: &str) -> Option<Date> {
    Some(match word {
        "today" | "hoy" => Date::Day,
        "week" | "semana" => Date::Week,
        "month" | "mes" => Date::Month,
        "year" | "año" => Date::Year,
        _ => return None,
    })
}

impl Query {
    pub fn parse(typed: &str) -> Query {
        let mut query = Query::default();
        let mut words = Vec::new();
        for word in typed.split_whitespace() {
            let lower = word.to_lowercase();
            let kind = lower.strip_prefix("kind:").or_else(|| lower.strip_prefix("tipo:")).map(|k| k.trim_start_matches('.'));
            // Still being written: it filters nothing yet.
            if matches!(lower.as_str(), "kind:" | "tipo:" | "date:" | "fecha:") {
                continue;
            }
            if let Some(kind) = kind {
                match kind_named(kind) {
                    Some(group) => query.filter.kind = group,
                    None => query.extension = Some(kind.to_owned()),
                }
            } else if let Some(date) = lower.strip_prefix("date:").or_else(|| lower.strip_prefix("fecha:")).and_then(date_named) {
                query.filter.date = date;
            } else if let Some(size) = lower.strip_prefix('>').and_then(bytes) {
                query.over = Some(size);
            } else if let Some(size) = lower.strip_prefix('<').and_then(bytes) {
                query.under = Some(size);
            } else {
                words.push(word);
            }
        }
        // Without filters the text stays exactly as typed, spaces included.
        query.text = if words.len() == typed.split_whitespace().count() { typed.to_owned() } else { words.join(" ") };
        query
    }

    pub fn allows(&self, name: &str, is_dir: bool, size: u64, modified: Option<SystemTime>, now: SystemTime) -> bool {
        // A folder has no size of its own.
        let sized = self.over.is_some() || self.under.is_some();
        let fits = !sized || (!is_dir && self.over.is_none_or(|least| size > least) && self.under.is_none_or(|most| size < most));
        let typed = self.extension.as_ref().is_none_or(|wanted| !is_dir && name.rsplit_once('.').is_some_and(|(_, ext)| ext.to_lowercase() == *wanted));
        fits && typed && self.filter.allows(name, is_dir, size, modified, now)
    }
}

/// A way to finish the filter being typed: the word and its group (`None` for dates).
pub type Suggestion = (&'static str, Option<Kind>);

/// What can complete the last word of `typed`, and where that word's value starts.
pub fn suggest(typed: &str) -> (usize, Vec<Suggestion>) {
    let start = typed.rfind(char::is_whitespace).map_or(0, |at| at + typed[at..].chars().next().map_or(1, char::len_utf8));
    let word = typed[start..].to_lowercase();
    let Some((filter, partial)) = word.split_once(':') else {
        return (0, Vec::new());
    };
    let mut options: Vec<Suggestion> = Vec::new();
    match filter {
        "kind" | "tipo" => {
            for &(kind, ..) in KINDS.iter().skip(1) {
                let written = match kind {
                    Kind::Folders => tr("folder", "carpeta"),
                    Kind::Documents => tr("document", "documento"),
                    Kind::Images => tr("image", "imagen"),
                    Kind::Video => "video",
                    Kind::Archives => tr("archive", "comprimido"),
                    Kind::Code => tr("code", "código"),
                    Kind::Programs => tr("program", "programa"),
                    Kind::Audio | Kind::Any => "audio",
                };
                options.push((written, Some(kind)));
            }
            for (extension, kind) in [("pdf", Kind::Documents), ("docx", Kind::Documents), ("xlsx", Kind::Documents), ("txt", Kind::Documents), ("png", Kind::Images), ("jpg", Kind::Images), ("mp4", Kind::Video), ("mp3", Kind::Audio), ("zip", Kind::Archives), ("exe", Kind::Programs)] {
                options.push((extension, Some(kind)));
            }
        }
        "date" | "fecha" => {
            options.extend([tr("today", "hoy"), tr("week", "semana"), tr("month", "mes"), tr("year", "año")].map(|written| (written, None)));
        }
        _ => {}
    }
    // Once a whole word is written the list gets out of the way, so that Enter searches.
    if options.iter().any(|o| o.0 == partial) {
        options.clear();
    }
    options.retain(|o| o.0.starts_with(partial));
    (start + filter.len() + 1, options)
}

pub fn name<T: Copy + PartialEq>(table: &[(T, &'static str, &'static str)], value: T) -> &'static str {
    table.iter().find(|(v, ..)| *v == value).map(|(_, en, es)| tr(en, es)).unwrap_or_default()
}

fn kind_of_extension(name: &str) -> Kind {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" | "epub" => Kind::Documents,
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "svg" | "ico" | "heic" | "avif" => Kind::Images,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma" => Kind::Audio,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "m4v" | "flv" => Kind::Video,
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "iso" => Kind::Archives,
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "kt" | "go" | "rb" | "php" | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "sh" | "ps1" | "sql" | "lua" => Kind::Code,
        "exe" | "msi" | "bat" | "cmd" | "lnk" | "appx" | "msix" => Kind::Programs,
        _ => Kind::Any,
    }
}

impl Filter {
    pub fn is_active(&self) -> bool {
        *self != Filter::default()
    }

    pub fn allows(&self, name: &str, is_dir: bool, size: u64, modified: Option<SystemTime>, now: SystemTime) -> bool {
        let kind = match self.kind {
            Kind::Any => true,
            Kind::Folders => is_dir,
            wanted => !is_dir && kind_of_extension(name) == wanted,
        };
        // A folder has no size of its own.
        let big = match self.size {
            Size::Any => true,
            _ if is_dir => false,
            Size::Empty => size == 0,
            Size::Small => size < 1_000_000,
            Size::Over1Mb => size >= 1_000_000,
            Size::Over100Mb => size >= 100_000_000,
            Size::Over1Gb => size >= 1_000_000_000,
        };
        let days = match self.date {
            Date::Any => return kind && big,
            Date::Day => 1,
            Date::Week => 7,
            Date::Month => 30,
            Date::Year => 365,
        };
        let recent = modified.is_some_and(|m| now.duration_since(m).map_or(true, |age| age <= Duration::from_secs(days * 86_400)));
        kind && big && recent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_filters_typed_with_the_name() {
        let now = SystemTime::now();
        let q = Query::parse("tipo:imagen >1,5MB  holiday photo");
        assert_eq!(q.text, "holiday photo");
        assert!(q.allows("a.jpg", false, 2_000_000, None, now));
        assert!(!q.allows("a.jpg", false, 1_000_000, None, now));
        assert!(!q.allows("a.txt", false, 2_000_000, None, now));
        assert!(!Query::parse("<1kb").allows("dir", true, 0, None, now));
        // What is not a filter is part of the name.
        let pdf = Query::parse("tipo:.PDF");
        assert!(pdf.allows("Invoice.Pdf", false, 1, None, now));
        assert!(!pdf.allows("pdf", false, 1, None, now) && !pdf.allows("a.pdf", true, 0, None, now));
        assert_eq!(Query::parse("tipo: a").text, "a");
        for plain in ["two  spaces ", ">100", "a>b"] {
            assert_eq!(Query::parse(plain).text, plain);
        }
    }

    #[test]
    fn completes_the_filter_being_typed() {
        let words = |typed| suggest(typed).1.iter().map(|o| o.0).collect::<Vec<_>>();
        assert_eq!(suggest("año kind:p").0, "año kind:".len());
        assert!(words("kind:p").contains(&"pdf") && words("kind:p").contains(&"png"));
        assert_eq!(words("date:").len(), 4);
        for done in ["kind:pdf", "kind:pdf ", "report", "a:b", ""] {
            assert!(words(done).is_empty(), "{done}");
        }
    }

    #[test]
    fn narrows_by_kind_size_and_date() {
        let now = SystemTime::now();
        let old = now - Duration::from_secs(10 * 86_400);
        let f = |kind, size, date| Filter { kind, size, date };
        assert!(Filter::default().allows("a.bin", false, 5, None, now));
        assert!(f(Kind::Images, Size::Any, Date::Any).allows("Photo.JPG", false, 1, None, now));
        assert!(!f(Kind::Images, Size::Any, Date::Any).allows("photo", true, 1, None, now));
        assert!(f(Kind::Folders, Size::Any, Date::Any).allows("photo", true, 0, None, now));
        // A folder is never "big" or "empty".
        assert!(!f(Kind::Any, Size::Empty, Date::Any).allows("dir", true, 0, None, now));
        assert!(f(Kind::Any, Size::Over100Mb, Date::Any).allows("x.iso", false, 200_000_000, None, now));
        assert!(!f(Kind::Any, Size::Any, Date::Week).allows("x", false, 1, Some(old), now));
        assert!(f(Kind::Any, Size::Any, Date::Month).allows("x", false, 1, Some(old), now));
        // Without a date it cannot be said to be recent.
        assert!(!f(Kind::Any, Size::Any, Date::Day).allows("x", false, 1, None, now));
    }
}
