//! Reusable text pagination backed by the normal view lifecycle.

use std::time::Duration;

use async_trait::async_trait;
use serenity::builder::{CreateActionRow, CreateButton};

use crate::error::{Error, Result};
use crate::ext::commands::Context;
use crate::model::UserId;

use super::InteractiveView;

/// Text pages with previous/next buttons and the same timeout cleanup as views.
///
/// Page limits count UTF-16 code units conservatively, without splitting a
/// Unicode scalar. Splitting prefers newlines and preserves all input text.
/// Empty input becomes a single zero-width-space page, which Discord can send.
///
/// ```
/// use discord::ui::Paginator;
/// let pages = Paginator::from_lines(["first", "second"], 10)?;
/// assert_eq!(pages.pages().len(), 2);
/// # Ok::<(), discord::error::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct Paginator {
    pages: Vec<String>,
    index: usize,
    timeout: Duration,
    expired: bool,
    owner: Option<UserId>,
}

impl Paginator {
    /// Split text lines into pages of at most `limit` units (1–2000).
    pub fn from_lines<I, S>(lines: I, limit: usize) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let lines: Vec<S> = lines.into_iter().collect();
        let text = lines
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>()
            .join("\n");
        Self::from_pages([text], limit)
    }

    /// Keep explicit page boundaries, splitting any oversized page further.
    pub fn from_pages<I, S>(pages: I, limit: usize) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if !(1..=2000).contains(&limit) {
            return Err(Error::other("paginator page limit must be from 1 to 2000"));
        }
        let mut output = Vec::new();
        for page in pages {
            let mut remaining = page.as_ref();
            if remaining.is_empty() {
                output.push("\u{200b}".to_owned());
            }
            while !remaining.is_empty() {
                let mut units = 0;
                let mut end = 0;
                let mut newline = None;
                for (index, ch) in remaining.char_indices() {
                    if units + ch.len_utf16() > limit {
                        break;
                    }
                    units += ch.len_utf16();
                    end = index + ch.len_utf8();
                    if ch == '\n' {
                        newline = Some(end);
                    }
                }
                if end == 0 {
                    return Err(Error::other(
                        "paginator limit cannot fit this Unicode character",
                    ));
                }
                if end < remaining.len() {
                    end = newline.unwrap_or(end);
                }
                output.push(remaining[..end].to_owned());
                remaining = &remaining[end..];
            }
        }
        if output.is_empty() {
            output.push("\u{200b}".to_owned());
        }
        Ok(Self {
            pages: output,
            index: 0,
            timeout: Duration::from_secs(180),
            expired: false,
            owner: None,
        })
    }

    /// All pages in their original order.
    pub fn pages(&self) -> &[String] {
        &self.pages
    }

    /// The currently selected page, ready to send as message content.
    pub fn current_page(&self) -> &str {
        &self.pages[self.index]
    }

    /// Zero-based selected page index.
    pub fn page_index(&self) -> usize {
        self.index
    }

    /// Set the lifetime measured from sending, defaulting to 180 seconds.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Restrict button navigation to one user. By default everyone may navigate.
    pub fn for_user(mut self, user: UserId) -> Self {
        self.owner = Some(user);
        self
    }

    /// Whether the view timeout handler has marked this paginator expired.
    /// A manually stopped handle is inspected with `ViewHandle::is_stopped`.
    pub fn is_expired(&self) -> bool {
        self.expired
    }

    /// Advance one page, staying at the end or at the current page after expiry.
    pub fn next_page(&mut self) {
        if !self.expired && self.index + 1 < self.pages.len() {
            self.index += 1;
        }
    }

    /// Go back one page, staying at the beginning or after expiry.
    pub fn previous_page(&mut self) {
        if !self.expired {
            self.index = self.index.saturating_sub(1);
        }
    }
}

#[async_trait]
impl InteractiveView for Paginator {
    fn name(&self) -> &'static str {
        "Paginator"
    }

    fn timeout(&self) -> Option<Duration> {
        Some(self.timeout)
    }

    fn components(&self) -> Vec<CreateActionRow> {
        if self.pages.len() < 2 || self.expired {
            return Vec::new();
        }
        vec![CreateActionRow::Buttons(vec![
            CreateButton::new("paginator:previous")
                .label("Previous")
                .disabled(self.index == 0),
            CreateButton::new("paginator:position")
                .label(format!("{} / {}", self.index + 1, self.pages.len()))
                .disabled(true),
            CreateButton::new("paginator:next")
                .label("Next")
                .disabled(self.index + 1 == self.pages.len()),
        ])]
    }

    async fn on_component(
        &mut self,
        ctx: Context,
        custom_id: &str,
        _values: Vec<String>,
    ) -> Result<()> {
        if self.owner.is_some_and(|owner| owner != ctx.author_id()) {
            return ctx
                .respond("Only the command author can navigate these pages.")
                .await;
        }
        match custom_id {
            "paginator:next" => self.next_page(),
            "paginator:previous" => self.previous_page(),
            _ => return Ok(()),
        }
        ctx.edit(self.current_page(), self).await
    }

    async fn on_timeout(&mut self, _ctx: Context) -> Result<()> {
        self.expired = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_limit_and_one_over_preserve_every_character() -> Result<()> {
        let exact = "a".repeat(2000);
        assert_eq!(
            Paginator::from_lines([&exact], 2000)?.pages(),
            std::slice::from_ref(&exact)
        );
        let over = format!("{exact}b");
        let pages = Paginator::from_lines([&over], 2000)?;
        assert_eq!(pages.pages(), &[exact, "b".into()]);
        assert_eq!(pages.pages().concat(), over);
        Ok(())
    }

    #[test]
    fn empty_input_is_sendable_and_invalid_limits_are_rejected() -> Result<()> {
        let empty = Paginator::from_lines(Vec::<String>::new(), 2000)?;
        assert_eq!(empty.current_page(), "\u{200b}");
        assert!(empty.components().is_empty());
        assert!(Paginator::from_lines(["x"], 0).is_err());
        assert!(Paginator::from_lines(["x"], 2001).is_err());
        assert!(Paginator::from_lines(["😀"], 1).is_err());
        Ok(())
    }

    #[test]
    fn unicode_newlines_and_explicit_pages_keep_their_order() -> Result<()> {
        let source = "one\ntwo\n😀😀😀";
        let pages = Paginator::from_lines([source], 6)?;
        assert_eq!(pages.pages().concat(), source);
        assert!(pages.pages().iter().all(|p| p.encode_utf16().count() <= 6));
        assert_eq!(
            Paginator::from_pages(["first", "second"], 10)?
                .pages()
                .len(),
            2
        );
        Ok(())
    }

    #[test]
    fn navigation_clamps_and_expired_state_cannot_move() -> Result<()> {
        let mut pages = Paginator::from_pages(["a", "b"], 2000)?;
        pages.previous_page();
        assert_eq!(pages.page_index(), 0);
        pages.next_page();
        pages.next_page();
        assert_eq!(pages.current_page(), "b");
        pages.expired = true;
        pages.previous_page();
        assert_eq!(pages.page_index(), 1);
        assert!(pages.components().is_empty());
        Ok(())
    }
}
