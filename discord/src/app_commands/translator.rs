//! Dynamic translations applied to cloned command metadata at sync time.
use std::collections::BTreeMap;

use crate::error::{Error, Result};

/// Translation catalog indexed by Discord locale and stable dot-separated key.
///
/// Keys use original names, e.g. `hello.name`, `hello.description`,
/// `root.nested.echo.text.description`, and `pick.fruit.choices.Apple.name`.
/// Missing keys keep the original text; static attributes win for each locale.
/// Values must satisfy Discord's name/description/choice limits at sync time.
#[derive(Clone, Debug, Default)]
pub struct Translator {
    translations: BTreeMap<String, BTreeMap<String, String>>,
}

impl Translator {
    /// Create an empty catalog. An empty catalog leaves every definition intact.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace one translation. Reject unknown locales and blank keys/text.
    pub fn insert(
        &mut self,
        locale: impl Into<String>,
        key: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<()> {
        const LOCALES: &[&str] = &[
            "id", "da", "de", "en-GB", "en-US", "es-ES", "es-419", "fr", "hr", "it", "lt", "hu",
            "nl", "no", "pl", "pt-BR", "ro", "fi", "sv-SE", "vi", "tr", "cs", "el", "bg", "ru",
            "uk", "hi", "th", "zh-CN", "ja", "zh-TW", "ko",
        ];
        let (locale, key, text) = (locale.into(), key.into(), text.into());
        if !LOCALES.contains(&locale.as_str()) || key.trim().is_empty() || text.trim().is_empty() {
            return Err(Error::other(
                "translation requires a Discord locale, nonblank key and nonblank text",
            ));
        }
        self.translations
            .entry(locale)
            .or_default()
            .insert(key, text);
        Ok(())
    }

    /// Read a translation, or `None` when either the locale or key is absent.
    pub fn get(&self, locale: &str, key: &str) -> Option<&str> {
        self.translations.get(locale)?.get(key).map(String::as_str)
    }

    /// Load a map of `{ "vi": { "hello.name": "xin-chao" } }` from JSON text.
    /// Malformed JSON/catalog entries return errors; missing translations do not.
    pub fn from_json(text: &str) -> Result<Self> {
        let translations: BTreeMap<String, BTreeMap<String, String>> = serde_json::from_str(text)
            .map_err(|_| {
            Error::other("invalid translation JSON; expected locale -> key -> text")
        })?;
        Self::from_map(translations)
    }

    /// Load a catalog from an in-code locale -> key -> text map.
    pub fn from_map(translations: BTreeMap<String, BTreeMap<String, String>>) -> Result<Self> {
        let mut catalog = Self::new();
        for (locale, entries) in translations {
            for (key, text) in entries {
                catalog.insert(locale.clone(), key, text)?;
            }
        }
        Ok(catalog)
    }

    /// Read a UTF-8 JSON catalog asynchronously before registration/sync.
    /// Loading is explicit; no watcher or automatic reload is installed.
    pub async fn from_json_file(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let text = tokio::fs::read_to_string(path).await?;
        Self::from_json(&text)
    }

    pub(crate) fn fill(&self, key: &str, static_values: &mut Vec<(String, String)>) {
        for (locale, entries) in &self.translations {
            if static_values.iter().any(|(existing, _)| existing == locale) {
                continue;
            }
            if let Some(text) = entries.get(key) {
                static_values.push((locale.clone(), text.clone()));
            }
        }
    }

    pub(crate) fn command(&self, command: &mut super::SlashCommand, path: &str) {
        self.fill(&format!("{path}.name"), &mut command.name_localizations);
        self.fill(
            &format!("{path}.description"),
            &mut command.description_localizations,
        );
        for option in &mut command.options {
            option.translate(self, &format!("{path}.{}", option.name));
        }
    }

    pub(crate) fn group(&self, group: &mut super::SlashCommandGroup, path: &str) {
        self.fill(&format!("{path}.name"), &mut group.name_localizations);
        self.fill(
            &format!("{path}.description"),
            &mut group.description_localizations,
        );
        group.translate_children(self, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_replacement_missing_locale_and_key() -> Result<()> {
        let mut catalog = Translator::new();
        catalog.insert("vi", "hello.name", "chao")?;
        assert_eq!(catalog.get("vi", "hello.name"), Some("chao"));
        catalog.insert("vi", "hello.name", "xin-chao")?;
        assert_eq!(catalog.get("vi", "hello.name"), Some("xin-chao"));
        assert_eq!(catalog.get("fr", "hello.name"), None);
        assert_eq!(catalog.get("vi", "missing"), None);
        Ok(())
    }

    #[test]
    fn static_locale_wins_and_missing_key_adds_nothing() -> Result<()> {
        let catalog = Translator::from_json(
            r#"{"vi":{"hello.name":"dynamic"},"fr":{"hello.name":"bonjour"}}"#,
        )?;
        let mut values = vec![("vi".into(), "static".into())];
        catalog.fill("hello.name", &mut values);
        assert!(values.contains(&("vi".into(), "static".into())));
        assert!(values.contains(&("fr".into(), "bonjour".into())));
        let before = values.clone();
        catalog.fill("missing", &mut values);
        assert_eq!(values, before);
        Ok(())
    }

    #[test]
    fn json_schema_and_catalog_entries_are_validated() {
        for invalid in [
            "[]",
            "not json",
            r#"{"vi":[]} "#,
            r#"{"xx":{"hello.name":"x"}}"#,
            r#"{"vi":{"hello.name":""}}"#,
        ] {
            assert!(Translator::from_json(invalid).is_err());
        }
    }

    #[tokio::test]
    async fn json_file_load_uses_the_same_catalog_validation() -> Result<()> {
        let path = std::env::temp_dir().join(format!(
            "discordrust-translations-{}.json",
            std::process::id()
        ));
        tokio::fs::write(&path, r#"{"vi":{"hello.description":"Xin chào"}}"#).await?;
        let catalog = Translator::from_json_file(&path).await;
        tokio::fs::remove_file(&path).await?;
        assert_eq!(catalog?.get("vi", "hello.description"), Some("Xin chào"));
        Ok(())
    }
}
