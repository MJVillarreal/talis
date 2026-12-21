//! English by default; Spanish when the system is in Spanish.

use std::sync::LazyLock;

static SPANISH: LazyLock<bool> = LazyLock::new(|| {
    // `TALIS_LANG=en` or `es` forces a language (for screenshots and for testing the other one).
    match std::env::var("TALIS_LANG").as_deref() {
        Ok("es") => return true,
        Ok("en") => return false,
        _ => {}
    }
    system_is_spanish()
});

#[cfg(windows)]
fn system_is_spanish() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    is_spanish(unsafe { GetUserDefaultUILanguage() })
}

/// The first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is set says it ("es_AR.UTF-8").
#[cfg(not(windows))]
fn system_is_spanish() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty())).is_some_and(|v| v.starts_with("es"))
}

/// The low ten bits of a Windows language id are the primary language; 0x0A is Spanish.
#[cfg(any(windows, test))]
fn is_spanish(id: u16) -> bool {
    id & 0x3ff == 0x0a
}

pub fn spanish() -> bool {
    *SPANISH
}

pub fn tr(en: &'static str, es: &'static str) -> &'static str {
    if spanish() { es } else { en }
}

/// `format!` in the user's language: `trf!("{n} items", "{n} elementos")`.
#[macro_export]
macro_rules! trf {
    ($en:literal, $es:literal $(, $($arg:tt)*)?) => {
        if $crate::i18n::spanish() { format!($es $(, $($arg)*)?) } else { format!($en $(, $($arg)*)?) }
    };
}
pub use crate::trf;

#[cfg(test)]
mod tests {
    #[test]
    fn any_spanish_variant_counts_as_spanish() {
        // es-AR, es-ES; en-US, pt-BR.
        assert!(super::is_spanish(0x2c0a) && super::is_spanish(0x0c0a));
        assert!(!super::is_spanish(0x0409) && !super::is_spanish(0x0416));
    }
}
