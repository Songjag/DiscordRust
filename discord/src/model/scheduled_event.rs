//! Guild scheduled-event venues and shared creation/edit payload validation.
use super::{ChannelId, Timestamp};
use crate::error::{Error, Result};

/// The supported event venues. External events require an end time.
#[derive(Clone, Debug)]
pub enum ScheduledEventKind {
    /// An event hosted in a guild voice channel.
    Voice {
        /// Voice channel where the event takes place.
        channel_id: ChannelId,
    },
    /// An event hosted outside Discord with an explicit end time.
    External {
        /// Nonblank event location, limited to 100 characters.
        location: String,
        /// Event end time, which must be later than its start time.
        end_time: Timestamp,
    },
}

pub(crate) fn event_builder(
    name: &str,
    start_time: Timestamp,
    kind: ScheduledEventKind,
    description: Option<&str>,
    now: Timestamp,
) -> Result<serenity::builder::CreateScheduledEvent<'static>> {
    use serenity::{builder::CreateScheduledEvent, model::guild::ScheduledEventType};
    if start_time <= now {
        return Err(Error::other(
            "scheduled event start time must be in the future",
        ));
    }
    if name.trim().is_empty() || !(1..=100).contains(&name.chars().count()) {
        return Err(Error::other(
            "scheduled event name must contain 1–100 characters and not be blank",
        ));
    }
    if description.is_some_and(|text| text.chars().count() > 1000) {
        return Err(Error::other(
            "scheduled event description must not exceed 1000 characters",
        ));
    }
    let builder = match kind {
        ScheduledEventKind::Voice { channel_id } => {
            CreateScheduledEvent::new(ScheduledEventType::Voice, name, start_time)
                .channel_id(channel_id)
        }
        ScheduledEventKind::External { location, end_time } => {
            if location.trim().is_empty() || location.chars().count() > 100 {
                return Err(Error::other(
                    "external event location must contain 1–100 characters and not be blank",
                ));
            }
            if end_time <= start_time {
                return Err(Error::other(
                    "external event end time must be after start time",
                ));
            }
            CreateScheduledEvent::new(ScheduledEventType::External, name, start_time)
                .location(location)
                .end_time(end_time)
        }
    };
    Ok(match description {
        Some(text) => builder.description(text),
        None => builder,
    })
}

pub(crate) fn event_edit_builder(
    name: &str,
    start_time: Timestamp,
    kind: ScheduledEventKind,
    description: Option<&str>,
    now: Timestamp,
) -> Result<serenity::builder::EditScheduledEvent<'static>> {
    use serenity::{
        builder::EditScheduledEvent,
        model::guild::{ScheduledEventPrivacyLevel, ScheduledEventType},
    };
    // Keep creation and editing on precisely the same local validation path.
    let _ = event_builder(name, start_time, kind.clone(), description, now)?;
    let builder = EditScheduledEvent::new()
        .name(name)
        .start_time(start_time)
        .privacy_level(ScheduledEventPrivacyLevel::GuildOnly);
    let builder = match kind {
        ScheduledEventKind::Voice { channel_id } => builder
            .kind(ScheduledEventType::Voice)
            .channel_id(channel_id),
        ScheduledEventKind::External { location, end_time } => builder
            .kind(ScheduledEventType::External)
            .location(location)
            .end_time(end_time),
    };
    Ok(match description {
        Some(text) => builder.description(text),
        None => builder,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ts(seconds: i64) -> Timestamp {
        Timestamp::from_unix_timestamp(seconds).unwrap()
    }

    #[test]
    fn voice_and_external_payloads() {
        let voice = event_builder(
            "Voice",
            ts(200),
            ScheduledEventKind::Voice {
                channel_id: ChannelId::new(12),
            },
            Some("Talk"),
            ts(100),
        )
        .unwrap();
        let value = serenity::json::to_value(voice).unwrap();
        assert_eq!(value["entity_type"], 2);
        assert_eq!(value["channel_id"], "12");
        assert_eq!(value["privacy_level"], 2);
        assert_eq!(value["description"], "Talk");
        assert!(value.get("entity_metadata").is_none());
        let external = event_builder(
            "Meet",
            ts(200),
            ScheduledEventKind::External {
                location: "Park".into(),
                end_time: ts(300),
            },
            None,
            ts(100),
        )
        .unwrap();
        let value = serenity::json::to_value(external).unwrap();
        assert_eq!(value["entity_type"], 3);
        assert_eq!(value["entity_metadata"]["location"], "Park");
        assert!(value.get("scheduled_end_time").is_some());
        assert!(value.get("channel_id").is_none());
    }

    #[test]
    fn invalid_times_and_fields_fail_before_http() {
        let voice = || ScheduledEventKind::Voice {
            channel_id: ChannelId::new(12),
        };
        for start in [ts(99), ts(100)] {
            assert!(event_builder("Event", start, voice(), None, ts(100)).is_err());
        }
        for name in ["".into(), "  ".into(), "a".repeat(101)] {
            assert!(event_builder(&name, ts(200), voice(), None, ts(100)).is_err());
        }
        assert!(
            event_builder("Event", ts(200), voice(), Some(&"a".repeat(1001)), ts(100)).is_err()
        );
        for (location, end_time) in [
            ("".into(), ts(300)),
            ("a".repeat(101), ts(300)),
            ("Park".into(), ts(200)),
            ("Park".into(), ts(199)),
        ] {
            assert!(event_builder(
                "Event",
                ts(200),
                ScheduledEventKind::External { location, end_time },
                None,
                ts(100)
            )
            .is_err());
        }
    }

    #[test]
    fn editing_voice_replaces_name_and_time_and_clears_external_metadata() {
        let value = serenity::json::to_value(
            event_edit_builder(
                "Renamed",
                ts(200),
                ScheduledEventKind::Voice {
                    channel_id: ChannelId::new(12),
                },
                Some("Updated description"),
                ts(100),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(value["name"], "Renamed");
        assert_eq!(value["scheduled_start_time"], ts(200).to_string());
        assert_eq!(value["entity_type"], 2);
        assert_eq!(value["channel_id"], "12");
        assert!(value["entity_metadata"].is_null());
        assert_eq!(value["description"], "Updated description");
    }

    #[test]
    fn editing_external_includes_venue_and_end_and_explicit_null_channel() {
        let value = serenity::json::to_value(
            event_edit_builder(
                "Meet",
                ts(200),
                ScheduledEventKind::External {
                    location: "Park".into(),
                    end_time: ts(300),
                },
                None,
                ts(100),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(value["entity_type"], 3);
        assert_eq!(value["channel_id"], serde_json::Value::Null);
        assert!(value.as_object().unwrap().contains_key("channel_id"));
        assert_eq!(value["entity_metadata"]["location"], "Park");
        assert_eq!(value["scheduled_end_time"], ts(300).to_string());
        assert!(value.get("description").is_none());
    }

    #[test]
    fn editing_rejects_past_start_times_and_creation_validation_errors() {
        let voice = || ScheduledEventKind::Voice {
            channel_id: ChannelId::new(12),
        };
        for start in [ts(99), ts(100)] {
            assert!(event_edit_builder("Event", start, voice(), None, ts(100)).is_err());
        }
        for name in ["".into(), "  ".into(), "x".repeat(101)] {
            assert!(event_edit_builder(&name, ts(200), voice(), None, ts(100)).is_err());
        }
        assert!(
            event_edit_builder("Event", ts(200), voice(), Some(&"x".repeat(1001)), ts(100))
                .is_err()
        );
        for (location, end_time) in [
            ("".into(), ts(300)),
            ("x".repeat(101), ts(300)),
            ("Park".into(), ts(200)),
        ] {
            assert!(event_edit_builder(
                "Event",
                ts(200),
                ScheduledEventKind::External { location, end_time },
                None,
                ts(100)
            )
            .is_err());
        }
    }
}
