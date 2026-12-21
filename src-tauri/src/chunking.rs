//! Long-form chunk planning (#142).
//!
//! Chunks target 20 s but prefer a VAD silence near the boundary (falling
//! back to the quietest 100 ms window). A configurable overlap keeps words
//! that straddle a boundary, and `append_part` removes the duplicated text at
//! the start of the next chunk.

pub(crate) const SAMPLE_RATE: usize = 16_000;
const TARGET: usize = 20 * SAMPLE_RATE;
const BACK: usize = 2 * SAMPLE_RATE;
const FWD: usize = SAMPLE_RATE;
const MIN: usize = 5 * SAMPLE_RATE;
/// A trailing chunk shorter than this is extended backwards so its first
/// words keep their context; a 4–5 s tail that starts mid-phrase loses words
/// in the middle (observed on a real 81 s dictation).
const MIN_TAIL: usize = 8 * SAMPLE_RATE;

/// Plan contiguous/overlapping `(start, end)` sample ranges.
pub(crate) fn split_chunks(
    samples: &[f32],
    overlap_secs: u32,
    vad_segments: Option<&[(usize, usize)]>,
) -> Vec<(usize, usize)> {
    let len = samples.len();
    if len == 0 {
        return Vec::new();
    }
    if len <= TARGET + FWD {
        return vec![(0, len)];
    }
    let overlap = (overlap_secs.min(5) as usize) * SAMPLE_RATE;
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < len {
        let target = (start + TARGET).min(len);
        // The final chunk may start only `overlap` before the end when the
        // audio length lands just right. Extend it backwards to MIN_TAIL so
        // the tail keeps whole phrases; append_part removes the repeated
        // prefix afterwards.
        let chunk_start = if target == len && len - start < MIN_TAIL {
            start.min(len.saturating_sub(MIN_TAIL))
        } else {
            start
        };
        let end = if target < len {
            boundary(samples, chunk_start, target, vad_segments)
                .max(chunk_start + MIN)
                .min(len)
        } else {
            len
        };
        out.push((chunk_start, end));
        if end >= len {
            break;
        }
        // Keep progress even with the maximum overlap.
        start = end.saturating_sub(overlap).max(chunk_start + SAMPLE_RATE);
    }
    out
}

fn boundary(
    samples: &[f32],
    start: usize,
    target: usize,
    vad_segments: Option<&[(usize, usize)]>,
) -> usize {
    let lo = target.saturating_sub(BACK).max(start + MIN);
    let hi = (target + FWD).min(samples.len());
    if let Some(segments) = vad_segments {
        let mut prev_end = 0usize;
        let mut best: Option<(usize, usize)> = None; // (distance, boundary)
        for (seg_start, seg_end) in segments.iter().copied() {
            let gap_start = prev_end.min(samples.len());
            let gap_end = seg_start.min(samples.len());
            if gap_end > gap_start && gap_end > lo && gap_start < hi {
                let a = gap_start.max(lo);
                let b = gap_end.min(hi);
                if b > a {
                    let mid = (a + b) / 2;
                    let distance = mid.abs_diff(target);
                    if best.map(|(d, _)| distance < d).unwrap_or(true) {
                        best = Some((distance, mid));
                    }
                }
            }
            prev_end = prev_end.max(seg_end).min(samples.len());
            if prev_end >= hi {
                break;
            }
        }
        // Silence after the last speech segment.
        let a = prev_end.max(lo).min(samples.len());
        let b = hi.min(samples.len());
        if b > a {
            let mid = (a + b) / 2;
            let distance = mid.abs_diff(target);
            if best.map(|(d, _)| distance < d).unwrap_or(true) {
                best = Some((distance, mid));
            }
        }
        if let Some((_, boundary)) = best {
            return boundary;
        }
    }
    // Energy fallback: quietest 100 ms window in the search range.
    if hi <= lo {
        return target;
    }
    let mut best = target;
    let mut best_energy = f32::MAX;
    let mut cand = lo;
    while cand + 1_600 <= hi {
        let energy: f32 = samples[cand..cand + 1_600].iter().map(|v| v * v).sum();
        if energy < best_energy {
            best_energy = energy;
            best = cand;
        }
        cand += 1_600;
    }
    best
}

fn normalized(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// Append a chunk transcript, dropping the word prefix that repeats the end
/// of the previous chunk (audio overlap). Without overlap the parts are simply
/// joined.
pub(crate) fn append_part(acc: &mut String, part: &str, dedup_overlap: bool) {
    let part = part.trim();
    if part.is_empty() {
        return;
    }
    if acc.is_empty() {
        acc.push_str(part);
        return;
    }
    if !dedup_overlap {
        acc.push(' ');
        acc.push_str(part);
        return;
    }
    let prev: Vec<&str> = acc.split_whitespace().collect();
    let next: Vec<&str> = part.split_whitespace().collect();
    let max = prev.len().min(next.len()).min(12);
    let mut overlap = 0usize;
    for n in (1..=max).rev() {
        // Overlapping audio repeats the seam word itself, so a single shared
        // word is the echo, not a deliberate repetition.
        if (0..n).all(|i| normalized(prev[prev.len() - n + i]) == normalized(next[i])) {
            overlap = n;
            break;
        }
    }
    if overlap > 0 && overlap >= next.len() {
        return;
    }
    if overlap > 0 {
        let mut rest = overlap;
        // The engine prompt can echo the accepted tail plus one extra word
        // ("…прочую херню" + "прочую херню. Херню и третье"): after removing
        // the true overlap that word still repeats the last accepted one.
        if rest < next.len() && normalized(next[rest]) == normalized(prev[prev.len() - 1]) {
            rest += 1;
        }
        // The seam token of the next chunk owns the sentence punctuation that
        // the accepted text has not seen yet ("херню." after a mid-sentence
        // boundary): keep it before joining the rest.
        let seam_punct = (0..rest)
            .rev()
            .map(|index| trailing_punct(next[index]))
            .find(|punct| !punct.is_empty())
            .unwrap_or("");
        let ends_with_sentence_punct = acc
            .trim_end()
            .chars()
            .last()
            .is_some_and(|ch| matches!(ch, '.' | '!' | '?' | '…'));
        if !seam_punct.is_empty() && !ends_with_sentence_punct {
            acc.push_str(seam_punct);
        }
        if rest < next.len() {
            acc.push(' ');
            acc.push_str(&next[rest..].join(" "));
        }
    } else {
        acc.push(' ');
        acc.push_str(part);
    }
}

/// Trailing punctuation of a word token ("херню." -> ".").
fn trailing_punct(word: &str) -> &str {
    let start = word
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_alphanumeric())
        .map(|(index, ch)| index + ch.len_utf8())
        .unwrap_or(0);
    &word[start..]
}

/// Previous transcript tail used as a conditioning prompt across chunks.
pub(crate) fn context_tail(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut start = trimmed.len().saturating_sub(max_chars);
    while start < trimmed.len() && !trimmed.is_char_boundary(start) {
        start += 1;
    }
    trimmed[start..].trim_start().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_audio_is_one_chunk() {
        let samples = vec![0.1f32; 10 * SAMPLE_RATE];
        assert_eq!(split_chunks(&samples, 1, None), vec![(0, samples.len())]);
    }

    #[test]
    fn vad_gap_becomes_the_boundary() {
        // 30 s of audio with a speech gap around 20 s.
        let len = 30 * SAMPLE_RATE;
        let samples = vec![0.05f32; len];
        let segments = vec![(0, 19 * SAMPLE_RATE), (22 * SAMPLE_RATE, 30 * SAMPLE_RATE)];
        let chunks = split_chunks(&samples, 0, Some(&segments));
        assert!(chunks.len() >= 2);
        let (_, end) = chunks[0];
        assert!(
            (19 * SAMPLE_RATE..22 * SAMPLE_RATE).contains(&end),
            "boundary {end} must fall in the VAD gap"
        );
    }

    #[test]
    #[test]
    fn a_short_tail_is_extended_to_keep_whole_phrases() {
        // 80.89 s is the real dictation where the 4.6 s tail lost words.
        let total = 80 * SAMPLE_RATE + 14_240;
        let samples = vec![0.1f32; total];
        let chunks = split_chunks(&samples, 1, None);
        let last = *chunks.last().expect("chunks");
        assert!(
            last.1 - last.0 >= MIN_TAIL,
            "tail {} samples is shorter than MIN_TAIL",
            last.1 - last.0
        );
        assert_eq!(last.1, total);
    }

    #[test]
    fn a_short_tail_of_a_short_audio_is_kept_whole() {
        let total = 6 * SAMPLE_RATE;
        let samples = vec![0.1f32; total];
        let chunks = split_chunks(&samples, 2, None);
        assert_eq!(chunks, vec![(0, total)]);
    }

    #[test]
    fn overlap_moves_the_next_start_backwards() {
        let samples = vec![0.05f32; 60 * SAMPLE_RATE];
        let no_overlap = split_chunks(&samples, 0, None);
        let with_overlap = split_chunks(&samples, 2, None);
        assert!(
            with_overlap[1].0 < no_overlap[1].0,
            "overlap should rewind the second start"
        );
        assert!(with_overlap[1].0 < with_overlap[0].1);
    }

    #[test]
    fn overlap_text_deduplicates_the_repeated_prefix() {
        let mut acc = String::from("привет мир как дела");
        append_part(&mut acc, "как дела сегодня хорошо", true);
        assert_eq!(acc, "привет мир как дела сегодня хорошо");
        append_part(&mut acc, "совсем другое", true);
        assert_eq!(acc, "привет мир как дела сегодня хорошо совсем другое");
    }

    #[test]
    fn a_single_shared_word_at_the_seam_is_not_duplicated() {
        let mut acc = String::from("привет мир как дела");
        append_part(&mut acc, "дела сегодня хорошо", true);
        assert_eq!(acc, "привет мир как дела сегодня хорошо");
    }

    #[test]
    fn the_prompt_echo_word_after_the_overlap_is_dropped() {
        // Real 60 s dictation: the model repeated the prompt tail and then the
        // last accepted word again, leaving "херню. Херню и третье".
        let mut acc = String::from("модель полировки убирает мусор и прочую херню");
        append_part(&mut acc, "прочую херню. Херню и третье если нужно", true);
        assert_eq!(
            acc,
            "модель полировки убирает мусор и прочую херню. и третье если нужно"
        );
    }

    #[test]
    fn no_dedup_without_overlap() {
        let mut acc = String::from("hello world");
        append_part(&mut acc, "world again", false);
        assert_eq!(acc, "hello world world again");
    }

    #[test]
    fn overlap_seam_has_no_duplicated_trigrams() {
        let mut acc = String::from("one two three four five");
        append_part(&mut acc, "three four five six seven", true);
        assert_eq!(acc, "one two three four five six seven");
        let words: Vec<String> = acc.split_whitespace().map(normalized).collect();
        let mut trigrams = std::collections::HashSet::new();
        for window in words.windows(3) {
            assert!(
                trigrams.insert(window.to_vec()),
                "duplicate trigram: {window:?}"
            );
        }
    }

    #[test]
    fn cut_word_at_the_seam_is_never_concatenated() {
        let mut acc = String::from("начало транс");
        append_part(&mut acc, "крипция конец", true);
        assert_eq!(acc, "начало транс крипция конец");
        assert!(!acc.contains("транскрипция"));
    }

    #[test]
    fn empty_and_zero_overlap_windows_are_safe() {
        let mut acc = String::from("kept text");
        append_part(&mut acc, "", true);
        append_part(&mut acc, "   ", true);
        assert_eq!(acc, "kept text");
        append_part(&mut acc, "next", true);
        assert_eq!(acc, "kept text next");
        let mut empty = String::new();
        append_part(&mut empty, "", true);
        append_part(&mut empty, "first window", true);
        assert_eq!(empty, "first window");
    }

    #[test]
    fn stitching_is_idempotent_for_a_window_wholly_inside_the_overlap() {
        let mut acc = String::from("alpha beta gamma delta");
        append_part(&mut acc, "gamma delta", true);
        assert_eq!(acc, "alpha beta gamma delta");
        let again = acc.clone();
        append_part(&mut acc, "gamma delta", true);
        assert_eq!(acc, again);
    }
}
