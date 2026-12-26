//! The language of azukari's own windows, which is the desktop's. The terminal interface, the
//! commands and what goes to other programs are in English.

/// Another one is a word here and its sentences in `words.rs`: each `match` asks for them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    English,
    Portuguese,
}

impl Language {
    pub fn of_the_desktop() -> Self {
        Self::from_env(|name| std::env::var(name).ok())
    }

    /// As gettext chooses: the first of these that is set names the locale, and in any locale
    /// but `C` the list in `LANGUAGE` goes first.
    fn from_env(get: impl Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| get(name).filter(|value| !value.is_empty());
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(set)
            .unwrap_or_default();
        if matches!(locale.split('.').next(), Some("" | "C" | "POSIX")) {
            return Self::English;
        }
        let list = set("LANGUAGE").unwrap_or_default();
        list.split(':')
            .chain([locale.as_str()])
            .find_map(Self::named)
            .unwrap_or(Self::English)
    }

    /// `pt_BR.UTF-8`, `pt`.
    fn named(locale: &str) -> Option<Self> {
        match locale.split(['_', '.', '@']).next()? {
            "pt" => Some(Self::Portuguese),
            "en" => Some(Self::English),
            _ => None,
        }
    }

    pub fn pick(self, english: &'static str, portuguese: &'static str) -> &'static str {
        match self {
            Self::English => english,
            Self::Portuguese => portuguese,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_says_which_language() {
        let of = |vars: &[(&str, &str)]| {
            Language::from_env(|name| {
                let found = vars.iter().find(|(one, _)| *one == name);
                found.map(|(_, value)| (*value).to_owned())
            })
        };
        for (vars, language) in [
            (&[][..], Language::English),
            (&[("LANG", "pt_BR.UTF-8")], Language::Portuguese),
            (&[("LANG", "en_US.UTF-8")], Language::English),
            (&[("LANG", "de_DE.UTF-8")], Language::English),
            (
                &[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "pt_BR.UTF-8")],
                Language::Portuguese,
            ),
            (
                &[("LANG", "pt_BR.UTF-8"), ("LC_ALL", "C.UTF-8")],
                Language::English,
            ),
            // KDE's list. The languages azukari does not speak are passed over.
            (
                &[("LANG", "en_US.UTF-8"), ("LANGUAGE", "gl:pt_BR:en_US")],
                Language::Portuguese,
            ),
            (&[("LANG", "C"), ("LANGUAGE", "pt_BR")], Language::English),
            (
                &[("LC_ALL", ""), ("LANG", "pt_PT@euro")],
                Language::Portuguese,
            ),
        ] {
            assert_eq!(of(vars), language, "{vars:?}");
        }
    }
}
