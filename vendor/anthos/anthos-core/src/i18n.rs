//! Opt-in zero-ceremony internationalization (`anthos-core`).
//!
//! Call [`tr(cx, "key", "English default")`](tr) anywhere an `&App` is available.
//! Applications that never configure locales pay zero setup cost and automatically
//! receive `default_en`; interactive demos and localized apps can switch locales live
//! via [`set_locale`].

use std::collections::HashMap;
use std::fmt;

use gpui::{App, Global, SharedString};

/// BCP-47 locale tag wrapper (e.g. `"en"`, `"es"`, `"ja"`, `"de"`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Locale(pub SharedString);

impl Locale {
    pub const EN: Self = Self(SharedString::new_static("en"));
    pub const ES: Self = Self(SharedString::new_static("es"));
    pub const JA: Self = Self(SharedString::new_static("ja"));
    pub const DE: Self = Self(SharedString::new_static("de"));

    pub fn new(code: impl Into<SharedString>) -> Self {
        Self(code.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self::EN
    }
}

impl AsRef<str> for Locale {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.as_str())
    }
}

/// Global message catalog registry keyed by `locale -> (message_key -> translation)`.
#[derive(Clone, Debug)]
pub struct I18n {
    current: Locale,
    catalogs: HashMap<SharedString, HashMap<SharedString, SharedString>>,
}

impl Global for I18n {}

impl Default for I18n {
    fn default() -> Self {
        Self::new()
    }
}

const BUILTIN_SEEDS: &[(&str, &[(&str, &str)])] = &[
    (
        "en",
        &[
            ("common.search", "Search"),
            ("common.reset", "Reset"),
            ("common.cancel", "Cancel"),
            ("common.save", "Save"),
            ("common.apply", "Apply"),
            ("common.close", "Close"),
            ("common.copy", "Copy"),
            ("common.settings", "Settings"),
            ("handbook.components", "Components"),
            ("handbook.icons", "Icons"),
            ("handbook.themes", "Themes"),
            ("handbook.accessibility", "Accessibility"),
        ],
    ),
    (
        "es",
        &[
            ("common.search", "Buscar"),
            ("common.reset", "Restablecer"),
            ("common.cancel", "Cancelar"),
            ("common.save", "Guardar"),
            ("common.apply", "Aplicar"),
            ("common.close", "Cerrar"),
            ("common.copy", "Copiar"),
            ("common.settings", "Ajustes"),
            ("handbook.components", "Componentes"),
            ("handbook.icons", "Iconos"),
            ("handbook.themes", "Temas"),
            ("handbook.accessibility", "Accesibilidad"),
        ],
    ),
    (
        "ja",
        &[
            ("common.search", "検索"),
            ("common.reset", "リセット"),
            ("common.cancel", "キャンセル"),
            ("common.save", "保存"),
            ("common.apply", "適用"),
            ("common.close", "閉じる"),
            ("common.copy", "コピー"),
            ("common.settings", "設定"),
            ("handbook.components", "コンポーネント"),
            ("handbook.icons", "アイコン"),
            ("handbook.themes", "テーマ"),
            ("handbook.accessibility", "アクセシビリティ"),
        ],
    ),
    (
        "de",
        &[
            ("common.search", "Suchen"),
            ("common.reset", "Zurücksetzen"),
            ("common.cancel", "Abbrechen"),
            ("common.save", "Speichern"),
            ("common.apply", "Anwenden"),
            ("common.close", "Schließen"),
            ("common.copy", "Kopieren"),
            ("common.settings", "Einstellungen"),
            ("handbook.components", "Komponenten"),
            ("handbook.icons", "Symbole"),
            ("handbook.themes", "Themen"),
            ("handbook.accessibility", "Barrierefreiheit"),
        ],
    ),
];

impl I18n {
    /// Construct an [`I18n`] registry pre-seeded with `"en"`, `"es"`, `"ja"`, and `"de"` demo keys.
    pub fn new() -> Self {
        let mut i18n = Self {
            current: Locale::EN,
            catalogs: HashMap::new(),
        };
        for &(loc, entries) in BUILTIN_SEEDS {
            for &(k, v) in entries {
                i18n.insert(
                    SharedString::new_static(loc),
                    SharedString::new_static(k),
                    SharedString::new_static(v),
                );
            }
        }
        i18n
    }

    pub fn current_locale(&self) -> &Locale {
        &self.current
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.current = locale;
    }

    pub fn insert(
        &mut self,
        locale: impl Into<SharedString>,
        key: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) {
        self.catalogs
            .entry(locale.into())
            .or_default()
            .insert(key.into(), value.into());
    }

    /// Look up `key` in the active locale, falling back to `"en"` and finally `default_en`.
    pub fn translate(&self, key: &str, default_en: &'static str) -> SharedString {
        if let Some(val) = self
            .catalogs
            .get(self.current.0.as_str())
            .and_then(|cat| cat.get(key))
        {
            return val.clone();
        }
        if self.current != Locale::EN {
            return self
                .catalogs
                .get("en")
                .and_then(|cat| cat.get(key))
                .cloned()
                .unwrap_or_else(|| SharedString::new_static(default_en));
        }
        SharedString::new_static(default_en)
    }

    /// Deterministic list of registered locale codes (`"en"` first when present).
    pub fn locale_codes(&self) -> Vec<SharedString> {
        let mut codes: Vec<SharedString> = self.catalogs.keys().cloned().collect();
        codes.sort_by(|a, b| match (a.as_str() == "en", b.as_str() == "en") {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        });
        codes
    }
}

/// Zero-ceremony translation helper reading the global [`I18n`] catalog if present.
pub fn tr(cx: &App, key: &str, default_en: &'static str) -> SharedString {
    match cx.try_global::<I18n>() {
        Some(i18n) => i18n.translate(key, default_en),
        None => SharedString::new_static(default_en),
    }
}

/// Switch the active [`Locale`] in GPUI's global [`I18n`] state and refresh all windows.
pub fn set_locale(locale: Locale, cx: &mut App) {
    if !cx.has_global::<I18n>() {
        cx.set_global(I18n::new());
    }
    cx.global_mut::<I18n>().set_locale(locale);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preseeded_locales_and_fallback_translation() {
        let mut i18n = I18n::new();
        assert_eq!(i18n.current_locale(), &Locale::EN);
        assert_eq!(i18n.locale_codes()[0], "en");
        assert_eq!(i18n.translate("common.search", "Search"), "Search");

        i18n.set_locale(Locale::ES);
        assert_eq!(i18n.translate("common.search", "Search"), "Buscar");
        assert_eq!(i18n.translate("handbook.components", "Components"), "Componentes");

        i18n.set_locale(Locale::JA);
        assert_eq!(i18n.translate("common.save", "Save"), "保存");

        i18n.set_locale(Locale::DE);
        assert_eq!(i18n.translate("common.cancel", "Cancel"), "Abbrechen");
        assert_eq!(i18n.translate("unregistered.key", "Fallback"), "Fallback");

        i18n.insert("fr", "common.search", "Rechercher");
        i18n.set_locale(Locale::new("fr"));
        assert_eq!(i18n.translate("common.search", "Search"), "Rechercher");
        // Falls back to "en" catalog when "fr" lacks a key present in "en"
        assert_eq!(i18n.translate("common.reset", "DefaultReset"), "Reset");
    }
}
