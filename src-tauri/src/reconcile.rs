//! Reconciliation between ASR hypotheses and manual user edits (#568).
//!
//! The recognizer's raw hypothesis and the author's visible text are kept
//! separate. A manual edit pins the visible text; later hypotheses may only
//! contribute a suffix after that pinned prefix. When a full-context model
//! revises earlier words, we re-anchor at a unique matching suffix of spoken
//! words; an ambiguous revision switches to review instead of guessing.

const PUNCTUATION: &str = ".,!?;:…";

const DEFAULT_TAIL_WORDS: usize = 6;

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct Manuscript {
    raw: String,
    anchor: String,
    pinned: Option<String>,
    previous_suffix: String,
    review: bool,
    tail_words: usize,
}

impl Default for Manuscript {
    fn default() -> Self {
        Self {
            raw: String::new(),
            anchor: String::new(),
            pinned: None,
            previous_suffix: String::new(),
            review: false,
            tail_words: DEFAULT_TAIL_WORDS,
        }
    }
}

#[allow(dead_code)]
impl Manuscript {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Configure how many trailing spoken words anchor a revised hypothesis
    /// (`reconcile_tail_words`, default 6; 1..=12).
    pub(crate) fn with_tail_words(tail_words: usize) -> Self {
        Self {
            tail_words: tail_words.clamp(1, 12),
            ..Self::default()
        }
    }

    pub(crate) fn edited(&self) -> bool {
        self.pinned.is_some()
    }

    pub(crate) fn review(&self) -> bool {
        self.review
    }

    pub(crate) fn raw(&self) -> &str {
        &self.raw
    }

    pub(crate) fn edit(&mut self, text: &str) {
        self.anchor = self.raw.clone();
        self.pinned = Some(text.to_string());
        self.previous_suffix.clear();
        self.review = false;
    }

    pub(crate) fn accept(&mut self, next: &str) -> String {
        self.raw = next.to_string();
        let Some(pinned) = self.pinned.clone() else {
            return next.to_string();
        };
        self.review = false;
        let tail = if self.anchor.is_empty() {
            if next.is_empty() {
                String::new()
            } else {
                format!(" {next}")
            }
        } else if let Some(rest) = next.strip_prefix(&self.anchor) {
            rest.to_string()
        } else if let Some(rest) = self.remainder(&self.anchor, next) {
            rest
        } else {
            // Never guess which words to delete or send an ambiguous revision.
            self.review = true;
            return format!("{pinned}{}", self.previous_suffix);
        };
        let mut tail = tail;
        if pinned.is_empty()
            || pinned
                .chars()
                .last()
                .is_some_and(|ch| PUNCTUATION.contains(ch) || ch.is_whitespace())
        {
            tail = tail
                .trim_start_matches(|ch: char| PUNCTUATION.contains(ch))
                .to_string();
        }
        if pinned.is_empty() || pinned.chars().last().is_some_and(char::is_whitespace) {
            tail = tail.trim_start().to_string();
        }
        self.previous_suffix = tail.clone();
        format!("{pinned}{tail}")
    }

    fn remainder(&self, old: &str, new: &str) -> Option<String> {
        let before = word_spans(old);
        let after = word_spans(new);
        if before.is_empty() || after.is_empty() {
            return None;
        }
        let tail_words = self.tail_words;
        let count = before.len().min(tail_words);
        let suffix: Vec<String> = before[before.len() - count..]
            .iter()
            .map(|word| word.key.clone())
            .collect();
        let low = count.max(before.len().saturating_sub(tail_words));
        let high = after.len().min(before.len() + tail_words);
        if low > high {
            return None;
        }
        let hits: Vec<usize> = (low..=high)
            .filter(|&end| {
                after[end - count..end]
                    .iter()
                    .map(|word| word.key.as_str())
                    .eq(suffix.iter().map(String::as_str))
            })
            .collect();
        if hits.len() != 1 {
            return None;
        }
        let boundary = hits[0];
        let remaining = &new[after[boundary - 1].end..];
        if old
            .chars()
            .last()
            .is_some_and(|ch| PUNCTUATION.contains(ch))
        {
            Some(
                remaining
                    .trim_start_matches(|ch: char| PUNCTUATION.contains(ch))
                    .to_string(),
            )
        } else {
            Some(remaining.to_string())
        }
    }
}

struct WordSpan {
    key: String,
    end: usize,
}

fn word_spans(text: &str) -> Vec<WordSpan> {
    let mut result = Vec::new();
    let mut start = None;
    for (index, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if start.is_none() {
                start = Some(index);
            }
        } else if let Some(begin) = start.take() {
            result.push(WordSpan {
                key: text[begin..index].to_lowercase(),
                end: index,
            });
        }
    }
    if let Some(begin) = start {
        result.push(WordSpan {
            key: text[begin..].to_lowercase(),
            end: text.len(),
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::Manuscript;

    #[test]
    fn manual_punctuation_and_continuation_are_preserved() {
        let mut doc = Manuscript::new();
        assert_eq!(doc.accept("Что дальше"), "Что дальше");
        doc.edit("Что дальше?");
        assert_eq!(doc.accept("Что дальше. Я думаю"), "Что дальше? Я думаю");
        doc.edit("Что дальше? Думаю");
        assert_eq!(
            doc.accept("Что дальше. Я думаю о музыке"),
            "Что дальше? Думаю о музыке"
        );
        assert!(doc.edited() && !doc.review());
    }

    #[test]
    fn deletion_and_revised_hypothesis_do_not_overwrite_pinned_text() {
        let mut doc = Manuscript::new();
        let _ = doc.accept("Это старый текст");
        doc.edit("Это новый текст!");
        assert_eq!(
            doc.accept("Это старый текст, и дальше"),
            "Это новый текст! и дальше"
        );
        assert!(!doc.review());
    }

    #[test]
    fn ambiguous_revision_switches_to_review_and_keeps_text() {
        let mut doc = Manuscript::new();
        let _ = doc.accept("Это старый текст");
        doc.edit("Это новый текст!");
        let result = doc.accept("совсем другая фраза");
        assert_eq!(result, "Это новый текст!");
        assert!(doc.review());
    }

    #[test]
    fn empty_edit_keeps_new_text_after_the_old_prefix() {
        let mut doc = Manuscript::new();
        let _ = doc.accept("Что дальше. Я думаю о музыке.");
        doc.edit("");
        assert_eq!(
            doc.accept("Что дальше. Я думаю о музыке. Новый текст"),
            "Новый текст"
        );
        assert!(!doc.review());
    }

    #[test]
    fn configurable_tail_words_anchor_revisions() {
        let mut doc = Manuscript::with_tail_words(2);
        assert_eq!(doc.tail_words, 2);
        assert_eq!(Manuscript::with_tail_words(99).tail_words, 12);
        assert_eq!(Manuscript::with_tail_words(0).tail_words, 1);
        assert_eq!(doc.accept("один два три четыре"), "один два три четыре");
        doc.edit("один! два три четыре");
        assert_eq!(
            doc.accept("один, два, три, четыре пять"),
            "один! два три четыре пять"
        );
        assert!(!doc.review());
    }

    #[test]
    fn two_edits_in_different_places_survive_new_hypotheses() {
        let mut doc = Manuscript::new();
        assert_eq!(doc.accept("один два три четыре"), "один два три четыре");
        doc.edit("один! два три четыре");
        assert_eq!(
            doc.accept("один два три четыре пять"),
            "один! два три четыре пять"
        );
        doc.edit("один! два три четыре пять?");
        assert_eq!(
            doc.accept("один два три четыре пять шесть"),
            "один! два три четыре пять? шесть"
        );
        assert!(doc.edited() && !doc.review());
    }
}
