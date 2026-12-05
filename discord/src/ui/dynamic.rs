//! Regex-based component handlers independent of static view instances.

use crate::{
    error::{Error, Result},
    ext::commands::Context,
};
use regex::Regex;
use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc};

/// Owned regex captures for one component custom ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicMatch {
    custom_id: String,
    groups: Vec<Option<String>>,
    named: HashMap<String, String>,
}

impl DynamicMatch {
    /// Original custom ID supplied by Discord.
    pub fn custom_id(&self) -> &str {
        &self.custom_id
    }
    /// Capture by index; zero is the entire ID, unmatched optional groups are absent.
    pub fn get(&self, index: usize) -> Option<&str> {
        self.groups.get(index).and_then(Option::as_deref)
    }
    /// Capture by name; an unmatched optional group is absent.
    pub fn name(&self, name: &str) -> Option<&str> {
        self.named.get(name).map(String::as_str)
    }
}

type Callback = Arc<
    dyn Fn(Context, DynamicMatch) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync,
>;

/// A handler for a full regex match of a component's custom ID.
///
/// Register with `Bot::add_dynamic_item`. Static live/persistent views take
/// priority; otherwise the first registered matching pattern wins. Patterns
/// use Rust `regex` syntax (no lookaround/backreferences). Captures are owned
/// and available across await points. Registrations last for the bot lifetime;
/// restart requires registering them again. These handlers have no view timeout.
///
/// Custom IDs are untrusted input: check the user/guild and authorize actions
/// in the callback. A matching ID alone does not establish ownership.
#[derive(Clone)]
pub struct DynamicItem {
    pattern: Regex,
    callback: Callback,
}

impl DynamicItem {
    /// Compile a full-match pattern and attach an asynchronous handler.
    /// Invalid/unsupported regex syntax returns an error before registration.
    pub fn new<F, Fut>(pattern: &str, callback: F) -> Result<Self>
    where
        F: Fn(Context, DynamicMatch) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        let pattern = Regex::new(&format!(r"\A(?:{pattern})\z"))
            .map_err(|error| Error::other(format!("invalid dynamic custom_id pattern: {error}")))?;
        Ok(Self {
            pattern,
            callback: Arc::new(move |ctx, captures| Box::pin(callback(ctx, captures))),
        })
    }

    /// Match an ID and extract its captures without executing the handler.
    /// Empty IDs and IDs longer than Discord's 100-character limit do not match.
    pub fn captures(&self, custom_id: &str) -> Option<DynamicMatch> {
        if custom_id.is_empty() || custom_id.chars().count() > 100 {
            return None;
        }
        let captures = self.pattern.captures(custom_id)?;
        Some(DynamicMatch {
            custom_id: custom_id.to_owned(),
            groups: captures
                .iter()
                .map(|value| value.map(|value| value.as_str().to_owned()))
                .collect(),
            named: self
                .pattern
                .capture_names()
                .flatten()
                .filter_map(|name| {
                    captures
                        .name(name)
                        .map(|value| (name.to_owned(), value.as_str().to_owned()))
                })
                .collect(),
        })
    }

    pub(crate) async fn dispatch(&self, ctx: Context, captures: DynamicMatch) -> Result<()> {
        (self.callback)(ctx, captures).await
    }
}

pub(crate) fn first_match(items: &[DynamicItem], id: &str) -> Option<(DynamicItem, DynamicMatch)> {
    items
        .iter()
        .find_map(|item| item.captures(id).map(|captures| (item.clone(), captures)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(pattern: &str) -> DynamicItem {
        DynamicItem::new(pattern, |_, _| async { Ok(()) }).unwrap()
    }

    #[test]
    fn dynamic_matches_extract_named_numbered_and_optional_captures() {
        let item = item(r"counter:(?<user>[0-9]+)(?::([0-9]+))?");
        let captures = item.captures("counter:123:4").unwrap();
        assert_eq!(captures.custom_id(), "counter:123:4");
        assert_eq!(captures.get(0), Some("counter:123:4"));
        assert_eq!(captures.get(1), Some("123"));
        assert_eq!(captures.get(2), Some("4"));
        assert_eq!(captures.name("user"), Some("123"));
        assert_eq!(captures.name("absent"), None);
        assert_eq!(captures.get(99), None);
        assert_eq!(item.captures("counter:123").unwrap().get(2), None);
    }

    #[test]
    fn dynamic_requires_whole_id_and_valid_length() {
        let pattern = item(r"counter:[0-9]+");
        for id in [
            "",
            "other:1",
            "prefix-counter:1",
            "counter:1-suffix",
            "counter:٣",
        ] {
            assert!(pattern.captures(id).is_none(), "{id}");
        }
        assert!(item(".*").captures(&"a".repeat(101)).is_none());
        assert!(item(".*").captures(&"a".repeat(100)).is_some());
        assert!(item(".*").captures(&"日".repeat(100)).is_some());
    }

    #[test]
    fn overlapping_dynamic_patterns_use_registration_order() {
        let broad = item(r"counter:(?<broad>.+)");
        let specific = item(r"counter:(?<specific>[0-9]+)");
        let (_, captures) = first_match(&[broad.clone(), specific.clone()], "counter:5").unwrap();
        assert_eq!(captures.name("broad"), Some("5"));
        assert_eq!(captures.name("specific"), None);
        let (_, captures) = first_match(&[specific, broad], "counter:5").unwrap();
        assert_eq!(captures.name("specific"), Some("5"));
        assert!(first_match(&[], "counter:5").is_none());
    }

    #[test]
    fn invalid_dynamic_patterns_fail_before_registration() {
        for pattern in ["[", "(?=x)x", r"(x)\1"] {
            assert!(DynamicItem::new(pattern, |_, _| async { Ok(()) }).is_err());
        }
    }
}
