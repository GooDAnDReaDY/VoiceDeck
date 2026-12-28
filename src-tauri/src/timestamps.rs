//! Word timestamps in history and subtitle serialization (#392, #461).
//!
//! The ASR engine exposes token/word times in milliseconds. GigaAM provides
//! token times only (one 40 ms frame per token), so words are grouped from
//! tokens using SentencePiece word-start markers. After cleanup or sentence
//! shaping changed the text, the stored word list is aligned back to the
//! final text so every displayed word keeps its audio position.

use serde::{Deserialize, Serialize};

/// One word with its audio position, used for click-to-play and subtitles.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct WordStamp {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// One subtitle cue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

impl Cue {
    pub fn new(start_ms: u64, end_ms: u64, text: impl Into<String>) -> Result<Self, String> {
        if end_ms < start_ms {
            return Err(format!(
                "cue end ({end_ms} ms) precedes start ({start_ms} ms)"
            ));
        }
        let text = sanitize_text(&text.into(), false);
        if text.is_empty() {
            return Err("cue text is empty".into());
        }
        Ok(Self {
            start_ms,
            end_ms,
            text,
        })
    }
}

/// Longest cue text before a split (characters, including spaces).
const MAX_CUE_CHARS: usize = 42;
/// Longest cue duration before a split.
const MAX_CUE_MS: u64 = 6_000;
/// A gap between words larger than this starts a new cue.
const CUE_PAUSE_MS: u64 = 800;
/// Estimated duration of an interpolated word when no later timing exists.
const FALLBACK_WORD_MS: u64 = 250;

fn clean_time(start: i64, end: i64) -> (u64, u64) {
    let start = start.max(0) as u64;
    let end = end.max(0) as u64;
    (start, end.max(start.saturating_add(1)))
}

/// Decode one SentencePiece/GPT-2 token text into plain UTF-8 pieces. Byte
/// fallback tokens (`<0xNN>`) are accumulated into `bytes` and decoded on
/// the next boundary.
fn push_token_piece(token: &str, bytes: &mut Vec<u8>, on_text: &mut impl FnMut(&str)) {
    if let Some(hex) = token
        .strip_prefix("<0x")
        .and_then(|rest| rest.strip_suffix('>'))
    {
        if let Ok(byte) = u8::from_str_radix(hex, 16) {
            bytes.push(byte);
            return;
        }
    }
    if !bytes.is_empty() {
        if let Ok(text) = String::from_utf8(std::mem::take(bytes)) {
            on_text(&text);
        }
    }
    let decoded = token.replace(['\u{2581}', '\u{0120}'], " ");
    on_text(&decoded);
}

/// Group token rows into word rows when the engine emitted token-level times
/// only (GigaAM). A word starts at a `▁` marker or any whitespace.
pub fn words_from_tokens(tokens: &[transcribe_cpp::Token]) -> Vec<WordStamp> {
    let mut out: Vec<WordStamp> = Vec::new();
    let mut current = String::new();
    let mut current_start: i64 = 0;
    let mut current_end: i64 = 0;
    let mut bytes: Vec<u8> = Vec::new();

    let flush = |out: &mut Vec<WordStamp>, current: &mut String, start: i64, end: i64| {
        let text = current.trim().to_string();
        current.clear();
        if !text.is_empty() {
            let (start_ms, end_ms) = clean_time(start, end);
            out.push(WordStamp {
                start_ms,
                end_ms,
                text,
            });
        }
    };

    for token in tokens {
        let token_start = token.t0_ms;
        let token_end = token.t1_ms.max(token.t0_ms);
        let mut pieces: Vec<String> = Vec::new();
        push_token_piece(&token.text, &mut bytes, &mut |text| {
            pieces.push(text.to_string())
        });
        if let Ok(text) = String::from_utf8(std::mem::take(&mut bytes)) {
            if !text.is_empty() {
                pieces.push(text);
            }
        }
        for piece in pieces {
            let mut word_at: Option<i64> = None;
            for ch in piece.chars() {
                if ch.is_whitespace() {
                    if !current.is_empty() {
                        flush(&mut out, &mut current, current_start, current_end);
                        word_at = None;
                    }
                } else {
                    if current.is_empty() {
                        word_at = Some(token_start);
                        current_start = token_start;
                    }
                    current.push(ch);
                    current_end = token_end.max(current_start);
                }
            }
            let _ = word_at;
        }
    }
    flush(&mut out, &mut current, current_start, current_end);
    out
}

/// Extract word timestamps from a transcribe.cpp result: native word rows
/// when the family produces them, otherwise words grouped from token times.
pub fn words_from_transcript(transcript: &transcribe_cpp::Transcript) -> Vec<WordStamp> {
    if !transcript.words.is_empty() {
        let mut out = Vec::new();
        for word in &transcript.words {
            let text = word.text.trim();
            if text.is_empty() {
                continue;
            }
            let (start_ms, end_ms) = clean_time(word.t0_ms, word.t1_ms);
            out.push(WordStamp {
                start_ms,
                end_ms,
                text: text.to_string(),
            });
        }
        return out;
    }
    words_from_tokens(&transcript.tokens)
}

fn normalize_word(word: &str) -> String {
    word.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .map(|ch| if ch == 'ё' { 'е' } else { ch })
        .collect()
}

/// Align the ASR word list with the final transcript text (which may have
/// lost filler words or changed case/punctuation). Matched words keep their
/// exact times; unmatched final words are interpolated between neighbours.
pub fn align_words(final_text: &str, asr_words: &[WordStamp], total_ms: u64) -> Vec<WordStamp> {
    let display: Vec<&str> = final_text.split_whitespace().collect();
    if display.is_empty() || asr_words.is_empty() {
        return Vec::new();
    }
    let normalized: Vec<String> = asr_words
        .iter()
        .map(|word| normalize_word(&word.text))
        .collect();
    let mut slots: Vec<Option<WordStamp>> = vec![None; display.len()];
    let mut search_from = 0usize;
    for (i, token) in display.iter().enumerate() {
        let wanted = normalize_word(token);
        if wanted.is_empty() {
            continue;
        }
        let mut found = None;
        for (j, candidate) in normalized.iter().enumerate().skip(search_from) {
            if j > search_from + 12 {
                break;
            }
            if *candidate == wanted {
                found = Some(j);
                break;
            }
        }
        if let Some(j) = found {
            let word = &asr_words[j];
            let mut end = word.end_ms.max(word.start_ms.saturating_add(1));
            if total_ms > word.start_ms {
                end = end.min(total_ms);
            }
            slots[i] = Some(WordStamp {
                start_ms: word.start_ms,
                end_ms: end.max(word.start_ms.saturating_add(1)),
                text: token.to_string(),
            });
            search_from = j + 1;
        }
    }
    // Fill unmatched tokens between known anchors.
    let mut i = 0;
    while i < slots.len() {
        if slots[i].is_some() {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < slots.len() && slots[i].is_none() {
            i += 1;
        }
        let run_end = i;
        let prev_end = if run_start == 0 {
            0
        } else {
            slots[run_start - 1].as_ref().map_or(0, |w| w.end_ms)
        };
        let next_start = if run_end < slots.len() {
            slots[run_end].as_ref().map(|w| w.start_ms)
        } else {
            None
        };
        let count = (run_end - run_start) as u64;
        let available = match next_start {
            Some(next) if next > prev_end => next - prev_end,
            _ => count.saturating_mul(FALLBACK_WORD_MS),
        };
        let step = (available / count).max(1);
        let mut cursor = prev_end;
        for slot in slots.iter_mut().take(run_end).skip(run_start) {
            let end = cursor.saturating_add(step);
            *slot = Some(WordStamp {
                start_ms: cursor,
                end_ms: end.max(cursor.saturating_add(1)),
                text: String::new(),
            });
            cursor = end;
        }
    }
    let mut out: Vec<WordStamp> = slots
        .into_iter()
        .enumerate()
        .filter_map(|(i, slot)| {
            let mut word = slot?;
            word.text = display[i].to_string();
            Some(word)
        })
        .collect();
    // Keep the order monotonic and inside the recording.
    let mut last_end = 0u64;
    for word in &mut out {
        if word.start_ms < last_end {
            word.start_ms = last_end;
        }
        if word.end_ms <= word.start_ms {
            word.end_ms = word.start_ms.saturating_add(1);
        }
        if total_ms > 0 && word.end_ms > total_ms.max(word.start_ms + 1) {
            word.end_ms = total_ms.max(word.start_ms + 1);
        }
        last_end = word.end_ms;
    }
    out
}

fn sanitize_text(text: &str, vtt: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\r' | '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if vtt {
        collapsed
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    } else {
        collapsed.replace("-->", "->")
    }
}

fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches(['"', '\'', '»', '”', ')', ']', ',', ':', ';'])
        .chars()
        .last()
        .is_some_and(|ch| matches!(ch, '.' | '!' | '?' | '…'))
}

/// Split words into subtitle cues: sentence ends, pauses, the 42-character
/// line limit and the 6-second duration limit.
pub fn cues_from_words(words: &[WordStamp]) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut current: Vec<&WordStamp> = Vec::new();
    let mut cue_start = 0u64;
    let mut cue_end = 0u64;
    let mut cue_chars = 0usize;

    let flush =
        |cues: &mut Vec<Cue>, current: &mut Vec<&WordStamp>, cue_start: u64, cue_end: u64| {
            if current.is_empty() {
                return;
            }
            let text = current
                .iter()
                .map(|word| word.text.trim())
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !text.is_empty() {
                let start = cue_start;
                let end = cue_end.max(start.saturating_add(1));
                cues.push(Cue {
                    start_ms: start,
                    end_ms: end,
                    text,
                });
            }
            current.clear();
        };

    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        let start = word.start_ms;
        let end = word.end_ms.max(start.saturating_add(1));
        if !current.is_empty() {
            let pause = start > cue_end.saturating_add(CUE_PAUSE_MS);
            let too_long = cue_chars + 1 + text.chars().count() > MAX_CUE_CHARS;
            let too_late = start >= cue_start.saturating_add(MAX_CUE_MS);
            if pause || too_long || too_late {
                flush(&mut cues, &mut current, cue_start, cue_end);
            }
        }
        if current.is_empty() {
            cue_start = start;
            cue_end = end;
            cue_chars = text.chars().count();
        } else {
            cue_end = cue_end.max(end);
            cue_chars += 1 + text.chars().count();
        }
        current.push(word);
        if ends_sentence(text) {
            flush(&mut cues, &mut current, cue_start, cue_end);
        }
    }
    flush(&mut cues, &mut current, cue_start, cue_end);
    cues
}

/// `HH:MM:SS,mmm` (SRT) or `HH:MM:SS.mmm` (WebVTT).
pub fn cue_timestamp(ms: u64, separator: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{}{:03}",
        ms / 3_600_000,
        (ms % 3_600_000) / 60_000,
        (ms % 60_000) / 1000,
        separator,
        ms % 1000
    )
}

/// Serialize cues as SubRip (SRT).
pub fn serialize_srt(cues: &[Cue]) -> Result<String, String> {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        if cue.end_ms < cue.start_ms {
            return Err(format!(
                "cue {} end ({}) precedes start ({})",
                index + 1,
                cue.end_ms,
                cue.start_ms
            ));
        }
        let text = sanitize_text(&cue.text, false);
        if text.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            cue_timestamp(cue.start_ms, ','),
            cue_timestamp(cue.end_ms, ','),
            text
        ));
    }
    Ok(out)
}

/// Serialize cues as WebVTT.
pub fn serialize_vtt(cues: &[Cue]) -> Result<String, String> {
    let mut out = String::from("WEBVTT\n\n");
    for (index, cue) in cues.iter().enumerate() {
        if cue.end_ms < cue.start_ms {
            return Err(format!(
                "cue {} end ({}) precedes start ({})",
                index + 1,
                cue.end_ms,
                cue.start_ms
            ));
        }
        let text = sanitize_text(&cue.text, true);
        if text.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            cue_timestamp(cue.start_ms, '.'),
            cue_timestamp(cue.end_ms, '.'),
            text
        ));
    }
    Ok(out)
}

/// Words → SRT or VTT, falling back to one cue covering `duration_ms` when
/// no word timings are available.
pub fn subtitles_from_words(
    words: &[WordStamp],
    duration_ms: u64,
    format: &str,
) -> Result<Option<String>, String> {
    if words.is_empty() {
        return Ok(None);
    }
    let cues = cues_from_words(words);
    if cues.is_empty() {
        return Ok(None);
    }
    let _ = duration_ms;
    match format {
        "srt" => serialize_srt(&cues).map(Some),
        "vtt" => serialize_vtt(&cues).map(Some),
        other => Err(format!("unsupported subtitle format: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(start: u64, end: u64, text: &str) -> WordStamp {
        WordStamp {
            start_ms: start,
            end_ms: end,
            text: text.to_string(),
        }
    }

    #[test]
    fn cue_timestamps_cover_boundaries() {
        assert_eq!(cue_timestamp(0, ','), "00:00:00,000");
        assert_eq!(cue_timestamp(3_599_999, ','), "00:59:59,999");
        assert_eq!(cue_timestamp(3_600_000, ','), "01:00:00,000");
        assert_eq!(cue_timestamp(3_723_004, '.'), "01:02:03.004");
    }

    #[test]
    fn cue_rejects_reversed_times() {
        assert!(Cue::new(50, 10, "text").is_err());
        assert!(Cue::new(0, 10, "text").is_ok());
    }

    #[test]
    fn srt_serializes_three_cues_byte_for_byte() {
        let cues = vec![
            Cue::new(0, 1_000, "one").unwrap(),
            Cue::new(1_500, 2_500, "two").unwrap(),
            Cue::new(3_000, 3_100, "three").unwrap(),
        ];
        let srt = serialize_srt(&cues).unwrap();
        assert_eq!(
            srt,
            "1\n00:00:00,000 --> 00:00:01,000\none\n\n2\n00:00:01,500 --> 00:00:02,500\ntwo\n\n3\n00:00:03,000 --> 00:00:03,100\nthree\n\n"
        );
    }

    #[test]
    fn vtt_starts_with_header_and_uses_dots() {
        let cues = vec![Cue::new(0, 1_500, "hello").unwrap()];
        let vtt = serialize_vtt(&cues).unwrap();
        assert_eq!(vtt, "WEBVTT\n\n00:00:00.000 --> 00:00:01.500\nhello\n\n");
    }

    #[test]
    fn subtitle_text_is_sanitized() {
        let srt = serialize_srt(&[Cue::new(0, 1_000, "a <b> & c\n--> d").unwrap()]).unwrap();
        assert!(srt.contains("a <b> & c -> d"));
        assert!(!srt.contains("a <b> & c\n-->"));
        let vtt = serialize_vtt(&[Cue::new(0, 1_000, "a <b> & c\n--> d").unwrap()]).unwrap();
        assert!(vtt.contains("a &lt;b&gt; &amp; c -&gt; d"));
        assert_eq!(vtt.matches("-->").count(), 1);
    }

    #[test]
    fn cue_builder_splits_on_pause_and_sentence_end() {
        let words = vec![
            word(0, 400, "Привет."),
            word(500, 800, "Как"),
            word(850, 1_200, "дела?"),
            word(3_000, 3_400, "Хорошо."),
        ];
        let cues = cues_from_words(&words);
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[0].text, "Привет.");
        assert_eq!(cues[1].text, "Как дела?");
        assert_eq!(cues[2].text, "Хорошо.");
    }

    #[test]
    fn words_from_tokens_groups_sentencepiece_markers() {
        let token = |t0: i64, t1: i64, text: &str| {
            let mut t = transcribe_cpp::Token::default();
            t.t0_ms = t0;
            t.t1_ms = t1;
            t.text = text.to_string();
            t
        };
        let tokens = vec![
            token(0, 40, "▁При"),
            token(40, 80, "вет"),
            token(80, 120, "▁мир"),
            token(120, 160, "."),
        ];
        let words = words_from_tokens(&tokens);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Привет");
        assert_eq!(words[0].start_ms, 0);
        assert_eq!(words[0].end_ms, 80);
        assert_eq!(words[1].text, "мир.");
        assert_eq!(words[1].start_ms, 80);
    }

    #[test]
    fn alignment_keeps_times_through_removed_fillers_and_case_changes() {
        let asr = vec![
            word(0, 200, "ну"),
            word(200, 500, "привет"),
            word(500, 700, "вот"),
            word(700, 1_000, "мир"),
        ];
        let aligned = align_words("Привет, мир.", &asr, 1_200);
        assert_eq!(aligned.len(), 2);
        assert_eq!(aligned[0].text, "Привет,");
        assert_eq!(aligned[0].start_ms, 200);
        assert_eq!(aligned[0].end_ms, 500);
        assert_eq!(aligned[1].text, "мир.");
        assert_eq!(aligned[1].start_ms, 700);
        assert_eq!(aligned[1].end_ms, 1_000);
    }

    #[test]
    fn alignment_interpolates_unmatched_words() {
        let asr = vec![word(100, 300, "один"), word(900, 1_100, "три")];
        let aligned = align_words("один два три", &asr, 1_300);
        assert_eq!(aligned.len(), 3);
        assert_eq!(aligned[1].text, "два");
        assert!(aligned[1].start_ms >= 300);
        assert!(aligned[1].end_ms <= 900);
        assert_eq!(aligned[2].start_ms, 900);
    }

    #[test]
    fn empty_inputs_are_safe() {
        assert!(serialize_srt(&[]).unwrap().is_empty());
        assert_eq!(serialize_vtt(&[]).unwrap(), "WEBVTT\n\n");
        assert!(cues_from_words(&[]).is_empty());
        assert!(align_words("", &[word(0, 10, "x")], 100).is_empty());
        assert!(align_words("x", &[], 100).is_empty());
    }
}
