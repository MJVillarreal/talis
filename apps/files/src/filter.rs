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
