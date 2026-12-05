//! Pure lookup, text and time helpers inspired by `discord.utils`.

use crate::{
    error::{Error, Result},
    model::Timestamp,
};
use std::time::Duration;

const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;
const LOW_BITS: u64 = (1 << 22) - 1;

/// Return the first item satisfying `predicate`, preserving iteration order.
pub fn find<I: IntoIterator>(items: I, predicate: impl FnMut(&I::Item) -> bool) -> Option<I::Item> {
    items.into_iter().find(predicate)
}

/// Return the first item whose selected attribute equals `expected`.
///
/// Rust uses typed accessors instead of string reflection. Select a tuple for
/// multiple attributes, or follow nested fields in the accessor.
///
/// ```
/// use discord::utils::get;
/// let items = [(1, "alpha"), (2, "beta")];
/// assert_eq!(get(&items, |item| item.1, "beta"), Some(&items[1]));
/// ```
pub fn get<'a, T: 'a, V: PartialEq>(
    items: impl IntoIterator<Item = &'a T>,
    attribute: impl Fn(&'a T) -> V,
    expected: V,
) -> Option<&'a T> {
    items.into_iter().find(|item| attribute(item) == expected)
}

/// Escape common Discord markdown syntax, including links and nested markup.
///
/// This conservative helper escapes punctuation even outside a formatting
/// construct, including punctuation in URLs. It has no Python `as_needed` or
/// `ignore_links` mode. It does not escape mentions; use [`escape_mentions`] too.
pub fn escape_markdown(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_~|>[]()#+-.!".contains(c) {
            output.push('\\');
        }
        output.push(c);
    }
    output
}

/// Neutralize everyone/here, user and role mentions by inserting U+200B after `@`.
///
/// Channel mentions are preserved. Mention-like suffixes are also escaped inside
/// other text (for example `a@here.example`). Numeric IDs of any length are
/// escaped; no claim is made that an ID exists on Discord.
/// This is text escaping; request-level allowed-mentions controls remain useful.
pub fn escape_mentions(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for (offset, c) in text.char_indices() {
        output.push(c);
        if c == '@' {
            let suffix = &text[offset + 1..];
            let numeric = suffix.strip_prefix(['!', '&']).unwrap_or(suffix);
            if suffix.starts_with("everyone")
                || suffix.starts_with("here")
                || numeric.as_bytes().first().is_some_and(u8::is_ascii_digit)
            {
                output.push('\u{200b}');
            }
        }
    }
    output
}

/// Decode a raw snowflake's creation time with millisecond precision.
/// ID zero denotes the Discord epoch, 2015-01-01 UTC (not the Unix epoch).
pub fn snowflake_time(id: u64) -> Timestamp {
    // INFALLIBLE: 42 timestamp bits plus the epoch fit Timestamp's 2015–2154 range.
    Timestamp::from_millis((id >> 22) as i64 + DISCORD_EPOCH_MS)
        .expect("snowflake timestamp always fits")
}

/// Produce a synthetic snowflake boundary for `time`, truncating submilliseconds.
///
/// `high` fills the low 22 worker/process/sequence bits; otherwise they are zero.
/// Rejects times before Discord's epoch or beyond its 42-bit timestamp range.
/// This is a query boundary, not a globally unique ID generator.
pub fn time_snowflake(time: Timestamp, high: bool) -> Result<u64> {
    let elapsed = time
        .timestamp_millis()
        .checked_sub(DISCORD_EPOCH_MS)
        .and_then(|value| u64::try_from(value).ok())
        .filter(|value| *value <= u64::MAX >> 22)
        .ok_or_else(|| Error::other("timestamp is outside the Discord snowflake range"))?;
    Ok((elapsed << 22) | if high { LOW_BITS } else { 0 })
}

/// Presentation styles for Discord's localized timestamp markup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimestampStyle {
    /// Hours and minutes (`t`).
    ShortTime,
    /// Hours, minutes and seconds (`T`).
    LongTime,
    /// Numeric date (`d`).
    ShortDate,
    /// Written date (`D`).
    LongDate,
    /// Written date and short time (`f`, the default).
    ShortDateTime,
    /// Weekday, written date and short time (`F`).
    LongDateTime,
    /// Relative time (`R`).
    Relative,
}

/// Format localized Discord timestamp markup; `None` selects short date/time.
/// Uses whole Unix seconds, flooring fractions before 1970 (`-1ms` becomes `-1s`).
pub fn format_dt(time: Timestamp, style: Option<TimestampStyle>) -> String {
    let style = match style.unwrap_or(TimestampStyle::ShortDateTime) {
        TimestampStyle::ShortTime => 't',
        TimestampStyle::LongTime => 'T',
        TimestampStyle::ShortDate => 'd',
        TimestampStyle::LongDate => 'D',
        TimestampStyle::ShortDateTime => 'f',
        TimestampStyle::LongDateTime => 'F',
        TimestampStyle::Relative => 'R',
    };
    format!("<t:{}:{style}>", time.unix_timestamp())
}

/// Return the current UTC timestamp.
pub fn utcnow() -> Timestamp {
    Timestamp::now()
}

/// Parse an RFC 3339 timestamp with an explicit UTC offset.
pub fn parse_time(text: &str) -> Result<Timestamp> {
    Timestamp::parse(text).map_err(|_| Error::other("expected an RFC 3339 timestamp with offset"))
}

fn delta(target: Timestamp, now: Timestamp) -> Duration {
    target
        .signed_duration_since(*now)
        .to_std()
        .unwrap_or(Duration::ZERO)
}

/// Return time remaining until `target`, saturating past timestamps to zero.
pub fn compute_timedelta(target: Timestamp) -> Duration {
    delta(target, utcnow())
}

/// Sleep until a UTC timestamp; a past timestamp completes immediately.
/// The delay is computed once, so system-clock changes do not alter this sleep.
pub async fn sleep_until(target: Timestamp) {
    tokio::time::sleep(compute_timedelta(target)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_first_match_empty_and_no_match() {
        let items = [1, 3, 3, 5];
        assert_eq!(find(&items, |n| **n > 2), Some(&items[1]));
        assert_eq!(find(&items, |n| **n > 5), None);
        assert_eq!(find(Vec::<u8>::new(), |_| true), None);
        assert_eq!(get(&items, |n| *n, 3), Some(&items[1]));
        assert_eq!(get(&items, |n| *n, 9), None);
        assert_eq!(get(&[] as &[i32], |n| *n, 1), None);
    }

    #[test]
    fn lookup_nested_and_multiple_attributes() {
        let items = [("a", (1, true)), ("a", (2, false)), ("b", (2, true))];
        assert_eq!(get(&items, |v| (v.0, v.1 .0), ("a", 2)), Some(&items[1]));
        assert_eq!(get(&items, |v| v.1 .1, true), Some(&items[0]));
    }

    #[test]
    fn markdown_empty_unicode_and_plain_text() {
        assert_eq!(escape_markdown(""), "");
        assert_eq!(escape_markdown("xin chào 日本語"), "xin chào 日本語");
        assert_eq!(escape_markdown("a\\b"), "a\\\\b");
    }

    #[test]
    fn markdown_nested_links_quotes_and_code() {
        assert_eq!(
            escape_markdown("**a _b_** ||c||"),
            "\\*\\*a \\_b\\_\\*\\* \\|\\|c\\|\\|"
        );
        assert_eq!(
            escape_markdown("[x](a.b)\n> `z`"),
            "\\[x\\]\\(a\\.b\\)\n\\> \\`z\\`"
        );
        assert_eq!(
            escape_markdown("# title\n- list\n1. item"),
            "\\# title\n\\- list\n1\\. item"
        );
    }

    #[test]
    fn mentions_empty_plain_channel_and_unicode() {
        for text in ["", "a@b.test", "<#123>", "chào 日本語", "@!abc"] {
            assert_eq!(escape_mentions(text), text);
        }
    }

    #[test]
    fn mentions_all_forms_and_repeated_escaping() {
        let escaped = escape_mentions("@everyone @here <@123> <@!456> <@&789>");
        assert_eq!(
            escaped,
            "@\u{200b}everyone @\u{200b}here <@\u{200b}123> <@\u{200b}!456> <@\u{200b}&789>"
        );
        assert_eq!(escape_mentions(&escaped), escaped);
        assert_eq!(
            escape_mentions("a@here.example a@123.com"),
            "a@\u{200b}here.example a@\u{200b}123.com"
        );
    }

    #[test]
    fn snowflake_zero_and_maximum_roundtrip() {
        assert_eq!(snowflake_time(0).timestamp_millis(), DISCORD_EPOCH_MS);
        assert_eq!(time_snowflake(snowflake_time(0), false).unwrap(), 0);
        assert_eq!(time_snowflake(snowflake_time(0), true).unwrap(), LOW_BITS);
        assert_eq!(
            time_snowflake(snowflake_time(u64::MAX), true).unwrap(),
            u64::MAX
        );
    }

    #[test]
    fn snowflake_precision_boundaries_and_invalid_dates() {
        let time = parse_time("2015-01-01T00:00:00.123999Z").unwrap();
        let low = time_snowflake(time, false).unwrap();
        assert_eq!(low, 123 << 22);
        assert_eq!(
            snowflake_time(low).timestamp_millis(),
            DISCORD_EPOCH_MS + 123
        );
        assert!(time_snowflake(Timestamp::from_millis(0).unwrap(), false).is_err());
        assert!(
            time_snowflake(Timestamp::from_millis(DISCORD_EPOCH_MS - 1).unwrap(), false).is_err()
        );
        assert!(time_snowflake(
            Timestamp::from_millis(DISCORD_EPOCH_MS + (1i64 << 42)).unwrap(),
            false
        )
        .is_err());
    }

    #[test]
    fn timestamp_markup_all_styles_and_default() {
        let time = Timestamp::from_millis(0).unwrap();
        for (style, code) in [
            (TimestampStyle::ShortTime, 't'),
            (TimestampStyle::LongTime, 'T'),
            (TimestampStyle::ShortDate, 'd'),
            (TimestampStyle::LongDate, 'D'),
            (TimestampStyle::ShortDateTime, 'f'),
            (TimestampStyle::LongDateTime, 'F'),
            (TimestampStyle::Relative, 'R'),
        ] {
            assert_eq!(format_dt(time, Some(style)), format!("<t:0:{code}>"));
        }
        assert_eq!(format_dt(time, None), "<t:0:f>");
        assert_eq!(
            format_dt(Timestamp::from_millis(-1).unwrap(), None),
            "<t:-1:f>"
        );
    }

    #[test]
    fn parse_offsets_fractional_and_invalid_times() {
        assert_eq!(
            parse_time("2015-01-01T07:00:00.123+07:00").unwrap(),
            snowflake_time(123 << 22)
        );
        for value in ["", "nope", "2026-99-01T00:00:00Z", "2026-01-01T00:00:00"] {
            assert!(parse_time(value).is_err());
        }
    }

    #[test]
    fn remaining_time_preserves_precision_and_saturates() {
        let now = Timestamp::from_millis(1000).unwrap();
        assert_eq!(
            delta(Timestamp::from_millis(1234).unwrap(), now),
            Duration::from_millis(234)
        );
        assert_eq!(delta(now, now), Duration::ZERO);
        assert_eq!(
            delta(Timestamp::from_millis(999).unwrap(), now),
            Duration::ZERO
        );
    }

    #[tokio::test]
    async fn past_sleep_returns_without_waiting_for_future_date() {
        tokio::time::timeout(
            Duration::from_secs(1),
            sleep_until(Timestamp::from_millis(0).unwrap()),
        )
        .await
        .unwrap();
        assert_eq!(
            compute_timedelta(Timestamp::from_millis(0).unwrap()),
            Duration::ZERO
        );
    }
}
