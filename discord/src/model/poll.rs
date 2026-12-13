//! Read-only poll snapshots, preserving Discord's unknown-result state.

use serenity::model::channel::{Poll, PollMediaEmoji};

use crate::error::{Error, Result};
use crate::model::{AnswerId, Message, Timestamp};

/// One answer with its observed vote count. Missing overall results stay unknown.
#[derive(Clone, Debug)]
pub struct PollAnswerResult {
    /// Discord's answer identifier; do not infer it from the answer's position.
    pub id: AnswerId,
    /// Answer text, if Discord supplied it.
    pub text: Option<String>,
    /// Answer emoji, if supplied (including emoji-only answers).
    pub emoji: Option<PollMediaEmoji>,
    /// Observed votes, or None when the poll's results are unavailable.
    pub votes: Option<u64>,
    /// Discord's `me_voted` flag, if results are available (bots cannot cast votes).
    pub me_voted: Option<bool>,
}

/// A read-only snapshot from the poll on a fetched message.
/// Counts can be approximate until `is_finalized == Some(true)`; missing results
/// are unknown, while an omitted answer count in present results means zero.
#[derive(Clone, Debug)]
pub struct PollSnapshot {
    /// Question text, when present.
    pub question: Option<String>,
    /// Answers in their original display order, matched to counts by ID.
    pub answers: Vec<PollAnswerResult>,
    /// Whether the final tally is accurate; None means results are unavailable.
    pub is_finalized: Option<bool>,
    /// Expiry reported by Discord. Expiry alone does not imply a finalized tally.
    pub expires_at: Option<Timestamp>,
    /// Whether users can choose multiple answers.
    pub allow_multiselect: bool,
}

impl PollSnapshot {
    /// Project a typed Discord poll without inventing missing counts or media.
    pub fn from_poll(poll: &Poll) -> Self {
        Self {
            question: poll.question.text.clone(),
            answers: poll
                .answers
                .iter()
                .map(|answer| {
                    let count = poll.results.as_ref().and_then(|results| {
                        results
                            .answer_counts
                            .iter()
                            .find(|count| count.id == answer.answer_id)
                    });
                    PollAnswerResult {
                        id: answer.answer_id,
                        text: answer.poll_media.text.clone(),
                        emoji: answer.poll_media.emoji.clone(),
                        votes: poll
                            .results
                            .as_ref()
                            .map(|_| count.map_or(0, |count| count.count)),
                        me_voted: poll
                            .results
                            .as_ref()
                            .map(|_| count.is_some_and(|count| count.me_voted)),
                    }
                })
                .collect(),
            is_finalized: poll.results.as_ref().map(|results| results.is_finalized),
            expires_at: poll.expiry,
            allow_multiselect: poll.allow_multiselect,
        }
    }

    /// Read the poll carried by a message. Missing poll data is an error, since
    /// MESSAGE_CONTENT access may be required to receive another author's poll.
    pub fn from_message(message: &Message) -> Result<Self> {
        message.poll.as_deref().map(Self::from_poll).ok_or_else(|| {
            Error::other(
                "message has no available poll; check message ID and MESSAGE_CONTENT access",
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Poll {
        serde_json::from_str(include_str!("../../tests/fixtures/poll-results.json")).unwrap()
    }

    #[test]
    fn fixture_matches_counts_by_id_and_fills_only_known_zeroes() {
        let snapshot = PollSnapshot::from_poll(&fixture());
        assert_eq!(snapshot.question.as_deref(), Some("Lunch?"));
        assert_eq!(snapshot.is_finalized, Some(true));
        assert_eq!(
            snapshot
                .answers
                .iter()
                .map(|answer| answer.id.get())
                .collect::<Vec<_>>(),
            [4, 9, 15]
        );
        assert_eq!(
            snapshot
                .answers
                .iter()
                .map(|answer| answer.votes)
                .collect::<Vec<_>>(),
            [Some(7), Some(0), Some(2)]
        );
        assert_eq!(snapshot.answers[0].me_voted, Some(false));
        assert_eq!(snapshot.answers[2].me_voted, Some(true));
        assert!(snapshot.answers[2].text.is_none());
        assert!(snapshot.answers[2].emoji.is_some());
    }

    #[test]
    fn missing_results_are_unknown_and_ongoing_counts_not_final() {
        let mut poll = fixture();
        poll.results.as_mut().unwrap().is_finalized = false;
        assert_eq!(PollSnapshot::from_poll(&poll).is_finalized, Some(false));
        poll.results = None;
        let snapshot = PollSnapshot::from_poll(&poll);
        assert_eq!(snapshot.is_finalized, None);
        assert!(snapshot
            .answers
            .iter()
            .all(|answer| answer.votes.is_none() && answer.me_voted.is_none()));
    }

    #[test]
    fn message_without_poll_errors_instead_of_fabricating_empty_results() {
        let mut message = Message::default();
        assert!(PollSnapshot::from_message(&message).is_err());
        message.poll = Some(Box::new(fixture()));
        assert_eq!(
            PollSnapshot::from_message(&message).unwrap().answers.len(),
            3
        );
    }
}
