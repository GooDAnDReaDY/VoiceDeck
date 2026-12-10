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
        let end = if target < len {
            boundary(samples, start, target, vad_segments)
                .max(start + MIN)
                .min(len)
        } else {
            len
        };
        out.push((start, end));
        if end >= len {
            break;
        }
        // Keep progress even with the maximum overlap.
        start = end.saturating_sub(overlap).max(start + SAMPLE_RATE);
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
        if (0..n).all(|i| normalized(prev[prev.len() - n + i]) == normalized(next[i])) {
            overlap = n;
            break;
        }
    }
    if overlap > 0 && overlap >= next.len() {
        return;
    }
    if overlap > 0 {
        acc.push(' ');
        acc.push_str(&next[overlap..].join(" "));
    } else {
        acc.push(' ');
        acc.push_str(part);
    }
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
    fn no_dedup_without_overlap() {
        let mut acc = String::from("hello world");
        append_part(&mut acc, "world again", false);
        assert_eq!(acc, "hello world world again");
    }
}
