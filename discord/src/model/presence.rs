//! Framework presence types for startup and gateway updates.

use crate::error::{Error, Result};
use serenity::{gateway::ActivityData, model::user::OnlineStatus};

#[derive(Clone, Debug)]
/// Activity text displayed in the bot's gateway presence.
pub struct Activity(ActivityData);

impl Activity {
    /// Create a playing activity with the supplied game or activity name.
    pub fn playing(name: impl Into<String>) -> Self {
        Self(ActivityData::playing(name))
    }
    /// Create a listening activity with the supplied name.
    pub fn listening(name: impl Into<String>) -> Self {
        Self(ActivityData::listening(name))
    }
    /// Create a watching activity with the supplied name.
    pub fn watching(name: impl Into<String>) -> Self {
        Self(ActivityData::watching(name))
    }
    /// Create a competing activity with the supplied name.
    pub fn competing(name: impl Into<String>) -> Self {
        Self(ActivityData::competing(name))
    }
    /// Create a custom activity whose state displays the supplied text.
    pub fn custom(text: impl Into<String>) -> Self {
        Self(ActivityData::custom(text))
    }
    /// Accept HTTPS links on Twitch or YouTube, without credentials or custom ports.
    pub fn streaming(name: impl Into<String>, url: impl AsRef<str>) -> Result<Self> {
        let invalid = || Error::other("streaming requires a valid HTTPS Twitch or YouTube URL");
        let raw = url.as_ref();
        if raw.chars().any(char::is_whitespace) || raw.contains('\\') {
            return Err(invalid());
        }
        let url = url::Url::parse(raw).map_err(|_| invalid())?;
        if url.scheme() != "https"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || !matches!(
                url.host_str(),
                Some(
                    "twitch.tv" | "www.twitch.tv" | "youtube.com" | "www.youtube.com" | "youtu.be"
                )
            )
        {
            return Err(invalid());
        }
        ActivityData::streaming(name, url)
            .map(Self)
            .map_err(|_| invalid())
    }
    pub(crate) fn into_gateway(self) -> ActivityData {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
/// Online status sent in the bot's gateway presence.
pub enum Status {
    #[default]
    /// Show the bot as online; this is the default.
    Online,
    /// Show the bot as idle.
    Idle,
    /// Show the bot as busy with notifications muted.
    DoNotDisturb,
    /// Hide the bot's online presence without disconnecting.
    Invisible,
}

impl Status {
    pub(crate) fn into_gateway(self) -> OnlineStatus {
        match self {
            Self::Online => OnlineStatus::Online,
            Self::Idle => OnlineStatus::Idle,
            Self::DoNotDisturb => OnlineStatus::DoNotDisturb,
            Self::Invisible => OnlineStatus::Invisible,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serenity::model::gateway::ActivityType;

    #[test]
    fn activity_and_status_gateway_mapping() {
        for (activity, kind) in [
            (Activity::playing("demo"), ActivityType::Playing),
            (Activity::listening("demo"), ActivityType::Listening),
            (Activity::watching("demo"), ActivityType::Watching),
            (Activity::competing("demo"), ActivityType::Competing),
        ] {
            let data = activity.into_gateway();
            assert_eq!(data.kind, kind);
            assert_eq!(data.name, "demo");
            assert!(data.url.is_none());
        }
        let custom = Activity::custom("demo").into_gateway();
        assert_eq!(custom.kind, ActivityType::Custom);
        assert_eq!(custom.name, "~");
        assert_eq!(custom.state.as_deref(), Some("demo"));
        for (status, expected) in [
            (Status::Online, OnlineStatus::Online),
            (Status::Idle, OnlineStatus::Idle),
            (Status::DoNotDisturb, OnlineStatus::DoNotDisturb),
            (Status::Invisible, OnlineStatus::Invisible),
        ] {
            assert_eq!(status.into_gateway(), expected);
        }
    }

    #[test]
    fn streaming_uses_parsed_allowlisted_https_url() {
        for url in ["https://www.twitch.tv/demo", "https://youtu.be/demo"] {
            let data = Activity::streaming("demo", url).unwrap().into_gateway();
            assert_eq!(data.kind, ActivityType::Streaming);
            assert_eq!(data.name, "demo");
            assert_eq!(data.url.as_ref().map(url::Url::as_str), Some(url));
        }
        for url in [
            "twitch.tv/demo",
            "http://twitch.tv/demo",
            "https://twitch.tv.evil.test/demo",
            "https://twitch.tv@evil.test/",
            "https://twitch.tv:1234/demo",
            "https://evil.test@twitch.tv/demo",
        ] {
            assert!(Activity::streaming("demo", url).is_err(), "{url}");
        }
    }
}
