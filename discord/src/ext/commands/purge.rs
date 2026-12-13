//! Pure, combinable conditions for paginated message purges.

use crate::error::{Error, Result};
use crate::model::{Message, Timestamp, UserId};

/// Conditions combined with AND by [`super::Context::purge_filtered`].
/// Time bounds are inclusive and refer to creation time; text is case-sensitive.
#[derive(Clone, Debug, Default)]
pub struct PurgeFilter {
    author: Option<UserId>,
    content: Option<String>,
    after: Option<Timestamp>,
    before: Option<Timestamp>,
}

impl PurgeFilter {
    /// Match every message until conditions are added.
    pub fn new() -> Self {
        Self::default()
    }

    /// Match messages by this author only.
    pub fn author(mut self, author: UserId) -> Self {
        self.author = Some(author);
        self
    }

    /// Require a case-sensitive substring (empty text matches every message).
    /// Message content requires the appropriate gateway intent/API access.
    pub fn content_contains(mut self, text: impl Into<String>) -> Self {
        self.content = Some(text.into());
        self
    }

    /// Require creation at or after this timestamp.
    pub fn after(mut self, timestamp: Timestamp) -> Self {
        self.after = Some(timestamp);
        self
    }

    /// Require creation at or before this timestamp.
    pub fn before(mut self, timestamp: Timestamp) -> Self {
        self.before = Some(timestamp);
        self
    }

    /// Reject a reversed time range before any request or deletion.
    pub fn validate(&self) -> Result<()> {
        if self.after.zip(self.before).is_some_and(|(a, b)| a > b) {
            return Err(Error::other(
                "purge 'after' must not be later than 'before'",
            ));
        }
        Ok(())
    }

    /// Evaluate the conditions locally without HTTP or cache access.
    /// Invalid time ranges match nothing; `purge_filtered` also validates them.
    pub fn matches(&self, message: &Message) -> bool {
        self.author.is_none_or(|id| message.author.id == id)
            && self
                .content
                .as_ref()
                .is_none_or(|text| message.content.contains(text))
            && self.after.is_none_or(|time| message.timestamp >= time)
            && self.before.is_none_or(|time| message.timestamp <= time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Message {
        let mut message = Message::default();
        message.author.id = UserId::new(7);
        message.content = "Hello 🌻 world".into();
        message.timestamp = Timestamp::from_unix_timestamp(1_700_000_000).unwrap();
        message
    }

    #[test]
    fn all_conditions_combine_and_time_bounds_are_inclusive() {
        let message = message();
        let filter = PurgeFilter::new()
            .author(message.author.id)
            .content_contains("🌻")
            .after(message.timestamp)
            .before(message.timestamp);
        assert!(filter.validate().is_ok());
        assert!(filter.matches(&message));
        assert!(!filter.clone().author(UserId::new(8)).matches(&message));
        assert!(!filter.clone().content_contains("hello").matches(&message));
        let earlier = Timestamp::from_unix_timestamp(1_699_999_999).unwrap();
        let later = Timestamp::from_unix_timestamp(1_700_000_001).unwrap();
        assert!(!filter.clone().before(earlier).matches(&message));
        assert!(!filter.after(later).matches(&message));
    }

    #[test]
    fn individual_and_empty_conditions() {
        let message = message();
        for filter in [
            PurgeFilter::new(),
            PurgeFilter::new().content_contains(""),
            PurgeFilter::new().author(message.author.id),
            PurgeFilter::new().content_contains("world"),
            PurgeFilter::new().after(message.timestamp),
            PurgeFilter::new().before(message.timestamp),
        ] {
            assert!(filter.matches(&message));
        }
    }

    #[test]
    fn reversed_range_fails_validation_and_matches_nothing() {
        let message = message();
        let filter = PurgeFilter::new()
            .after(message.timestamp)
            .before(Timestamp::from_unix_timestamp(1_699_999_999).unwrap());
        assert!(filter.validate().is_err());
        assert!(!filter.matches(&message));
    }
}
