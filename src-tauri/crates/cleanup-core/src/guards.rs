//! Deterministic guarantees for the cleanup output.
//!
//! The cleanup model fixes punctuation, casing and fillers, but some of its
//! edits make a correct transcript worse: an explanatory colon becomes a
//! comma, a question mark disappears from a sentence that plainly asks
//! something, or a sentence boundary is removed and two sentences merge.
//! [`enforce_invariants`] compares the output with its input word by word and
//! restores only what the input already had; it never adds punctuation the
//! input lacked. [`unify_quotes`] renders paired straight quotes as
//! guillemets so one Russian text does not mix two quote styles.

/// Sentence-final punctuation in the input.
const TERMINALS: &str = ".!?";
/// Punctuation in the output gap that means the model handled the boundary
/// itself, including a deliberate dash join.
const BOUNDARY_PUNCT: &str = ".!?,;:—–-\n";

/// Words that turn a sentence into a question wherever they stand.
const QUESTION_PARTICLES: &[&str] = &["ли", "разве", "неужели", "или"];
/// Closing words of a tag question: "…, правильно?", "…, идёт?".
const TAG_WORDS: &[&str] = &[
    "правда",
    "правильно",
    "верно",
    "точно",
    "согласен",
    "согласны",
    "готов",
    "готовы",
    "понятно",
    "ясно",
    "ладно",
    "хорошо",
    "годится",
    "идёт",
    "идет",
    "договорились",
    "ок",
    "окей",
    "так",
    "да",
];
/// Question words that need a second-person verb or a dative pronoun right
/// after them ("куда посоветуешь", "что нам делать"), so statements such as
/// "как я говорил выше" are not mistaken for questions.
const QUESTION_WORDS: &[&str] = &[
    "что",
    "как",
    "какой",
    "какая",
    "какое",
    "какие",
    "каких",
    "каким",
    "кто",
    "где",
    "куда",
    "когда",
    "почему",
    "зачем",
    "откуда",
    "сколько",
    "скольких",
    "чей",
    "чего",
    "кому",
    "кем",
    "который",
    "которая",
    "которое",
    "которых",
    "которым",
    "насколько",
    "докуда",
];
const SECOND_PERSON_ENDINGS: &[&str] = &["ешь", "ёшь", "ишь", "ете", "ите", "йте", "йтесь"];
const DATIVE_PRONOUNS: &[&str] = &["нам", "мне", "вам"];
const EN_QUESTION_START: &[&str] = &[
    "do", "does", "did", "can", "could", "will", "would", "shall", "should", "is", "are", "was",
    "were", "have", "has", "had", "am", "may", "must",
];

/// Characters a straight opening quote may directly follow.
const OPENERS_BEFORE: &str = "([«„“—–:,;.!?…";
/// Fragments that mark a straight quote as code or data syntax rather than
/// quotation (function calls, JSON objects, arrays).
const SYNTAX_FRAGMENTS: &[&str] = &["(\"", "[\"", "{\"", "\":", "\"]"];
/// Content that makes a quoted span a path, an identifier or code: its
/// straight quotes are kept verbatim for copy-paste.
const TECHNICAL_CONTENT: &str = "\\/_{}|=;$#@<>~^";

/// Lowercase word with `ё` folded, used to match words across both texts.
fn word_core(word: &str) -> String {
    word.to_lowercase().replace('ё', "е")
}

fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start: Option<usize> = None;
    for (index, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if start.is_none() {
                start = Some(index);
            }
        } else if let Some(from) = start.take() {
            spans.push((from, index));
        }
    }
    if let Some(from) = start {
        spans.push((from, text.len()));
    }
    spans
}

fn first_letter(word: &str) -> Option<char> {
    word.chars().find(|ch| ch.is_alphabetic())
}

fn is_cyrillic_word(word: &str) -> bool {
    first_letter(word).is_some_and(|ch| ('\u{0400}'..='\u{04FF}').contains(&ch))
}

fn has_any(text: &str, set: &str) -> bool {
    text.chars().any(|ch| set.contains(ch))
}

/// The first letter in `gap` after `marker`, falling back to the next word
/// when the gap ends right after the marker. Deleted fillers between the
/// marker and the next kept word are skipped.
fn letter_after(gap: &str, marker: char, next_word: &str) -> Option<char> {
    gap.split_once(marker)
        .map_or("", |(_, rest)| rest)
        .chars()
        .find(|ch| ch.is_alphabetic())
        .or_else(|| first_letter(next_word))
}

fn first_byte_of(text: &str, set: &str) -> Option<usize> {
    text.char_indices()
        .find(|(_, ch)| set.contains(*ch))
        .map(|(index, _)| index)
}

fn last_byte_of(text: &str, set: &str) -> Option<usize> {
    text.char_indices()
        .rfind(|(_, ch)| set.contains(*ch))
        .map(|(index, _)| index)
}

/// Sentence number of every input word; a new sentence starts after a gap
/// that carries terminal punctuation.
fn sentence_ids(raw: &str, spans: &[(usize, usize)]) -> Vec<usize> {
    let mut ids = Vec::with_capacity(spans.len());
    let mut id = 0usize;
    for (position, &(_, end)) in spans.iter().enumerate() {
        ids.push(id);
        let next = spans.get(position + 1).map_or(raw.len(), |span| span.0);
        if has_any(&raw[end..next], TERMINALS) {
            id += 1;
        }
    }
    ids
}

/// For every input word, the index of the matching output word, or `None`
/// when the cleanup deleted or rewrote it. The cleanup never adds words, so
/// a mismatch normally means a run of deleted fillers. A candidate match is
/// scored by how many of the next words line up too, so a stretch with
/// several separate deletions ("вот так, ну, короче, побольше" -> "так
/// побольше") still aligns word for word.
fn align_words(raw: &[String], out: &[String]) -> Vec<Option<usize>> {
    const LOOKAHEAD: usize = 6;
    let agree = |left: &[String], a: usize, right: &[String], b: usize| {
        (0..3)
            .filter(|&offset| {
                left.get(a + offset).is_some() && left.get(a + offset) == right.get(b + offset)
            })
            .count()
    };
    let mut align = vec![None; raw.len()];
    let mut i = 0usize;
    let mut j = 0usize;
    while i < raw.len() && j < out.len() {
        if raw[i] == out[j] {
            align[i] = Some(j);
            i += 1;
            j += 1;
            continue;
        }
        // Input words deleted before the current output word.
        let deleted = (i + 1..=(i + LOOKAHEAD).min(raw.len() - 1))
            .filter(|&k| raw[k] == out[j])
            .max_by_key(|&k| agree(raw, k, out, j));
        // Output words the input does not have (a rewrite, never an addition).
        let inserted = (j + 1..=(j + LOOKAHEAD).min(out.len() - 1))
            .filter(|&q| out[q] == raw[i])
            .max_by_key(|&q| agree(out, q, raw, i));
        match (deleted, inserted) {
            (Some(k), Some(q)) => {
                if agree(raw, k, out, j) >= agree(out, q, raw, i) {
                    i = k;
                } else {
                    j = q;
                }
            }
            (Some(k), None) => i = k,
            (None, Some(q)) => j = q,
            // Same position, different surface: treat it as a rewrite.
            (None, None) => {
                i += 1;
                j += 1;
            }
        }
    }
    align
}

/// Whether the input sentence ending at `index` carries an explicit
/// interrogative marker. Only such sentences get their question mark back;
/// for the rest the model's judgement stands.
fn is_question_sentence(words: &[String], sentences: &[usize], index: usize) -> bool {
    let id = sentences[index];
    let sentence: Vec<&str> = words
        .iter()
        .zip(sentences)
        .take(index + 1)
        .filter(|(_, word_id)| **word_id == id)
        .map(|(word, _)| word.as_str())
        .collect();
    let last = sentence.last().copied().unwrap_or_default();
    let before_last = sentence.len().checked_sub(2).map_or("", |k| sentence[k]);
    // "…или нет?", "…правильно?" and "ли" wherever it stands.
    if [last, before_last]
        .iter()
        .any(|word| TAG_WORDS.contains(word))
        || sentence
            .iter()
            .any(|word| QUESTION_PARTICLES.contains(word))
    {
        return true;
    }
    for (position, word) in sentence.iter().enumerate() {
        if !QUESTION_WORDS.contains(word) {
            continue;
        }
        let following = &sentence[position + 1..(position + 3).min(sentence.len())];
        let addressed = following.iter().any(|next| DATIVE_PRONOUNS.contains(next));
        let second_person = following.iter().any(|next| {
            SECOND_PERSON_ENDINGS
                .iter()
                .any(|ending| next.ends_with(ending))
        });
        let short_opener = position == 0 && sentence.len() <= 7;
        if addressed || second_person || short_opener {
            return true;
        }
    }
    if sentence.last() == Some(&"right") || sentence.windows(2).any(|pair| pair == ["or", "not"]) {
        return true;
    }
    sentence.len() <= 10
        && sentence
            .first()
            .is_some_and(|word| EN_QUESTION_START.contains(word))
}

enum Edit {
    Replace(usize, char),
    Insert(usize, char),
    InsertStr(usize, &'static str),
    Upper(usize),
}

fn edit_position(edit: &Edit) -> usize {
    match edit {
        Edit::Replace(pos, _)
        | Edit::Insert(pos, _)
        | Edit::InsertStr(pos, _)
        | Edit::Upper(pos) => *pos,
    }
}

/// A dash written as a separate sign in the input (" — ").
fn spaced_dash(gap: &str) -> bool {
    gap.contains(" — ") || gap.contains(" – ")
}

/// Words whose deletion may leave commas behind; a gap made only of these
/// is a filler chain, not a place for the model to invent a colon.
const CHAIN_FILLER_WORDS: &[&str] = &["ну", "типа", "короче", "вот", "как", "бы"];

fn filler_chain_gap(gap: &str) -> bool {
    for word in gap.split(|ch: char| !ch.is_alphabetic()) {
        if word.is_empty() {
            continue;
        }
        if !CHAIN_FILLER_WORDS.contains(&word.to_lowercase().as_str()) {
            return false;
        }
    }
    gap.contains(',')
}

/// Restore input punctuation that the cleanup model dropped or downgraded.
///
/// Guaranteed when the input already had it: an explanatory colon before a
/// lowercase word, the question mark of a sentence with an interrogative
/// marker, a sentence boundary before a capitalised word, and a spaced dash.
/// Everything else is left to the model. The function is idempotent.
pub fn enforce_invariants(raw: &str, cleaned: &str) -> String {
    let raw_spans = word_spans(raw);
    let out_spans = word_spans(cleaned);
    if raw_spans.is_empty() || out_spans.is_empty() {
        return cleaned.to_string();
    }
    let raw_words: Vec<String> = raw_spans
        .iter()
        .map(|&(start, end)| word_core(&raw[start..end]))
        .collect();
    let out_words: Vec<String> = out_spans
        .iter()
        .map(|&(start, end)| word_core(&cleaned[start..end]))
        .collect();
    let sentences = sentence_ids(raw, &raw_spans);
    let align = align_words(&raw_words, &out_words);
    let mut edits: Vec<Edit> = Vec::new();
    // A Russian sentence starts with a capital when the input did too; Latin
    // identifiers keep the case the cleanup gave them.
    let capitalize_next = |edits: &mut Vec<Edit>, j2: usize, next_word: &str| {
        let next_out = &cleaned[out_spans[j2].0..out_spans[j2].1];
        if is_cyrillic_word(next_word) && first_letter(next_out).is_some_and(char::is_lowercase) {
            edits.push(Edit::Upper(out_spans[j2].0));
        }
    };

    // A question the model joined to the next sentence with a comma stays
    // open until the joined sentence ends; that full stop becomes the mark.
    let mut open_question = false;
    for i in 0..raw_spans.len() {
        let Some(j) = align[i] else {
            continue;
        };
        let Some(i2) = (i + 1..raw_spans.len()).find(|&k| align[k].is_some()) else {
            continue;
        };
        let Some(j2) = align[i2] else {
            continue;
        };
        if j2 != j + 1 {
            continue;
        }
        let raw_gap = &raw[raw_spans[i].1..raw_spans[i2].0];
        let out_gap = &cleaned[out_spans[j].1..out_spans[j2].0];
        // Glued tokens (URLs, times, identifiers) are not word boundaries.
        if !raw_gap.chars().any(char::is_whitespace) {
            continue;
        }
        let anchor = out_spans[j].1;
        let next_word = &raw[raw_spans[i2].0..raw_spans[i2].1];

        if open_question {
            open_question = !has_any(out_gap, TERMINALS);
            if let Some(offset) = last_byte_of(out_gap, ".") {
                edits.push(Edit::Replace(anchor + offset, '?'));
            }
        }

        if raw_gap.contains(':')
            && !out_gap.contains(':')
            && letter_after(raw_gap, ':', next_word).is_some_and(char::is_lowercase)
        {
            match first_byte_of(out_gap, ",.?;!") {
                Some(offset) => edits.push(Edit::Replace(anchor + offset, ':')),
                None => edits.push(Edit::Insert(anchor, ':')),
            }
        }

        // The input carried commas around fillers at this boundary ("Так, ну,
        // короче, побольше"): the model's invented colon contradicts it, and
        // the comma is what was actually dictated.
        if out_gap.contains(':')
            && !raw_gap.contains(':')
            && raw_gap.contains(',')
            && filler_chain_gap(raw_gap)
        {
            if let Some(offset) = first_byte_of(out_gap, ":") {
                edits.push(Edit::Replace(anchor + offset, ','));
            }
        }

        // A statement the model turned into a question: the raw mark here
        // was a full stop and the raw sentence carries no interrogative
        // marker, so the model's "?" contradicts what was dictated.
        let raw_is_question =
            raw_gap.contains('?') || is_question_sentence(&raw_words, &sentences, i);
        if raw_gap.chars().any(|ch| TERMINALS.contains(ch))
            && !raw_gap.contains('?')
            && !raw_is_question
            && has_any(out_gap, "?")
        {
            if let Some(offset) = last_byte_of(out_gap, "?") {
                edits.push(Edit::Replace(anchor + offset, '.'));
            }
        }

        let mut inserted = false;
        if raw_gap.contains('?')
            && !out_gap.contains('?')
            && is_question_sentence(&raw_words, &sentences, i)
        {
            match last_byte_of(out_gap, ".") {
                Some(offset) => edits.push(Edit::Replace(anchor + offset, '?')),
                // A hard stop is undone, a missing mark restored.
                None if !has_any(out_gap, ",;:!…") => {
                    edits.push(Edit::Insert(anchor, '?'));
                    capitalize_next(&mut edits, j2, next_word);
                    inserted = true;
                }
                // A comma join is the model's own reading of one continuing
                // sentence; the question closes where that sentence ends.
                None => open_question = true,
            }
        }

        // Direct-speech typography: a spaced dash of the input survives
        // ("«Я приеду завтра», — и улыбнулся"). Two sentences are left alone.
        if spaced_dash(raw_gap) && !has_any(out_gap, "—–") && !has_any(out_gap, TERMINALS) {
            let punctuation = out_gap
                .char_indices()
                .find(|(_, ch)| ch.is_whitespace())
                .map_or(0, |(offset, _)| offset);
            edits.push(Edit::InsertStr(anchor + punctuation, " —"));
        }

        let terminal = raw_gap.chars().find(|ch| TERMINALS.contains(*ch));
        if !inserted
            && has_any(raw_gap, TERMINALS)
            && letter_after(raw_gap, terminal.unwrap_or('.'), next_word)
                .is_some_and(char::is_uppercase)
        {
            if !has_any(out_gap, BOUNDARY_PUNCT) {
                edits.push(Edit::Insert(anchor, terminal.unwrap_or('.')));
                capitalize_next(&mut edits, j2, next_word);
            } else if has_any(out_gap, TERMINALS) {
                // The boundary stayed but the sentence now starts lowercase
                // (a filler was removed at its start).
                capitalize_next(&mut edits, j2, next_word);
            }
        }
    }

    // The last word: the input ends a question that the output does not.
    if let Some(last_raw) = (0..raw_spans.len()).rev().find(|&k| align[k].is_some()) {
        let last_out = align[last_raw].unwrap_or_default();
        let raw_tail = &raw[raw_spans[last_raw].1..];
        let out_tail = &cleaned[out_spans[last_out].1..];
        let tail_is_question =
            raw_tail.contains('?') || is_question_sentence(&raw_words, &sentences, last_raw);
        if !tail_is_question
            && raw_tail.chars().any(|ch| TERMINALS.contains(ch))
            && !raw_tail.contains('?')
            && has_any(out_tail, "?")
        {
            let base = out_spans[last_out].1;
            let trimmed = out_tail.trim_end();
            if let Some(offset) = last_byte_of(trimmed, "?") {
                edits.push(Edit::Replace(base + offset, '.'));
            }
        }
        if (raw_tail.contains('?') || open_question)
            && !out_tail.contains('?')
            && !out_tail.contains('!')
            && !out_tail.contains('…')
            && (open_question || is_question_sentence(&raw_words, &sentences, last_raw))
        {
            let base = out_spans[last_out].1;
            let trimmed = out_tail.trim_end();
            match last_byte_of(trimmed, ".") {
                Some(offset) => edits.push(Edit::Replace(base + offset, '?')),
                None if !has_any(trimmed, ",;:") => {
                    edits.push(Edit::Insert(base + trimmed.len(), '?'))
                }
                None => {}
            }
        }
    }

    if edits.is_empty() {
        return cleaned.to_string();
    }
    edits.sort_by_key(|edit| std::cmp::Reverse(edit_position(edit)));
    let mut out = cleaned.to_string();
    for edit in edits {
        match edit {
            Edit::Replace(pos, ch) => out.replace_range(pos..pos + 1, &ch.to_string()),
            Edit::Insert(pos, ch) => out.insert(pos, ch),
            Edit::InsertStr(pos, text) => out.insert_str(pos, text),
            Edit::Upper(pos) => {
                let ch = out[pos..].chars().next().unwrap_or_default();
                let upper: String = ch.to_uppercase().collect();
                out.replace_range(pos..pos + ch.len_utf8(), &upper);
            }
        }
    }
    out
}

/// Drop the comma a model slips into a compound conjunction. "то есть" is
/// never split; "так что" keeps its comma only when "так" belongs to the
/// previous words ("сделай так, что запомнится"), not after a boundary.
/// The function is idempotent.
/// Shape the model output for the user's preferences: paragraph and list
/// breaks can be switched off independently (#393 settings).
/// A bullet whose whole line is a bare count ("• пять", "• 5") means the
/// model mistook a number run for a list. Strip the marker and keep the
/// numbers in the flowing text; real list items stay bullets.
pub fn drop_bullets_on_number_lines(text: &str) -> String {
    fn numeric_line(content: &str) -> bool {
        let mut any = false;
        for token in content.split_whitespace() {
            let core = token.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '-');
            if core.is_empty() {
                continue;
            }
            any = true;
            for part in core.split('-') {
                if part.is_empty() {
                    continue;
                }
                if part.chars().all(|ch| ch.is_ascii_digit()) {
                    continue;
                }
                let lower: String = part.chars().flat_map(char::to_lowercase).collect();
                if !matches!(
                    lower.as_str(),
                    "ноль"
                        | "нуль"
                        | "один"
                        | "одна"
                        | "два"
                        | "две"
                        | "три"
                        | "четыре"
                        | "пять"
                        | "шесть"
                        | "семь"
                        | "восемь"
                        | "девять"
                        | "десять"
                ) {
                    return false;
                }
            }
        }
        any
    }
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("• ") {
            if numeric_line(rest) {
                let content = rest.trim();
                if let Some(previous) = lines.last_mut() {
                    if !previous.is_empty() {
                        previous.push(' ');
                    }
                    previous.push_str(content);
                } else {
                    lines.push(content.to_string());
                }
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines.join("\n")
}

pub fn shape_output(text: &str, keep_paragraphs: bool, keep_bullets: bool) -> String {
    if keep_paragraphs && keep_bullets {
        return text.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let is_bullet = line.trim_start().starts_with('•');
        if keep_bullets && is_bullet {
            lines.push(line.to_string());
            continue;
        }
        let mut flat = line.trim_start_matches('•').trim_start().to_string();
        if !keep_bullets && is_bullet {
            // A dropped bullet ends with a period unless it already has one.
            if !flat.ends_with(['.', '!', '?', ';', ':']) {
                flat.push('.');
            }
        }
        if flat.is_empty() {
            continue;
        }
        if keep_paragraphs {
            lines.push(flat);
        } else if let Some(last) = lines.last_mut() {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(&flat);
        } else {
            lines.push(flat);
        }
    }
    lines.join("\n")
}

pub fn fix_conjunction_commas(text: &str) -> String {
    // (first word, second word, needs a sentence boundary before the pair)
    const PAIRS: [(&str, &str, bool); 4] = [
        ("то", "есть", false),
        ("То", "есть", false),
        ("так", "что", true),
        ("Так", "что", true),
    ];
    let mut out = text.to_string();
    for (first, second, needs_boundary) in PAIRS {
        let needle = format!("{first}, {second}");
        let mut start = 0usize;
        while let Some(offset) = out[start..].find(&needle) {
            let at = start + offset;
            let head = &out[..at];
            let word_before = head
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '-');
            let after_boundary = head
                .trim_end()
                .chars()
                .next_back()
                .is_none_or(|ch| ".!?;:—".contains(ch));
            let word_after = out[at + needle.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
            let comma = at + first.len();
            if !word_before && !word_after && (after_boundary || !needs_boundary) {
                out.replace_range(comma..comma + 1, "");
                start = comma;
            } else {
                start = comma + 1;
            }
        }
    }
    out
}

/// Whether the text is Russian or mixed Russian/English. Pure English keeps
/// its straight quotes.
pub fn is_russian(text: &str) -> bool {
    let mut cyrillic = 0usize;
    let mut alphabetic = 0usize;
    for ch in text.chars().filter(|ch| ch.is_alphabetic()) {
        alphabetic += 1;
        if ('\u{0400}'..='\u{04FF}').contains(&ch) {
            cyrillic += 1;
        }
    }
    cyrillic > 0 && cyrillic * 5 >= alphabetic
}

/// Capitalise what English always capitalises: the pronoun "I" and weekdays and
/// months. The case head learns sentence starts and names from data; these few
/// forms are rules of the language, so a rule keeps them right without
/// retraining. Only lowercase tokens are touched, so acronyms and already
/// correct capitals stay as they are. "May", "March" and "August" are left out:
/// the modal verb and the common adjective outweigh the rare month use.
pub fn english_caps(text: &str) -> String {
    const NAMES: &[&str] = &[
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "january",
        "february",
        "april",
        "june",
        "july",
        "september",
        "october",
        "november",
        "december",
        "jan",
        "feb",
        "mar",
        "apr",
        "jun",
        "jul",
        "aug",
        "sep",
        "sept",
        "oct",
        "nov",
        "dec",
    ];
    let mut out = String::with_capacity(text.len() + 4);
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.is_empty() {
            return;
        }
        let lower = word.to_lowercase();
        let pronoun = lower == "i" || lower.starts_with("i'") || lower.starts_with("i’");
        if pronoun || NAMES.contains(&lower.as_str()) {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                out.push(first.to_uppercase().next().unwrap_or(first));
                out.push_str(chars.as_str());
            }
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for ch in text.chars() {
        if ch.is_alphabetic() || ch == '\'' || ch == '’' {
            word.push(ch);
        } else {
            flush(&mut word, &mut out);
            out.push(ch);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// Render paired straight quotes in the text's own style: guillemets in
/// Russian, curly double quotes in Latin text. Code spans, paths, identifiers
/// and data syntax (JSON, shell) keep their straight quotes, as does text
/// whose quotes are unbalanced. The function is idempotent.
pub fn unify_quotes(text: &str) -> String {
    if !text.contains('"') {
        return text.to_string();
    }
    if !is_russian(text) {
        return unify_straight_quotes(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    for (index, segment) in text.split('`').enumerate() {
        if index > 0 {
            out.push('`');
        }
        if index % 2 == 0 {
            let converted = unify_segment(segment);
            out.push_str(&converted);
        } else {
            out.push_str(segment);
        }
    }
    out
}

/// Latin text takes curly double quotes: paired straight quotes alternate
/// between the opening and the closing mark. Unbalanced input keeps its
/// straight quotes so a stray character is never invented. Code spans keep
/// theirs, exactly as the Russian path does.
fn unify_straight_quotes(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for (index, segment) in text.split('`').enumerate() {
        if index > 0 {
            out.push('`');
        }
        if index % 2 == 1 || !segment.matches('"').count().is_multiple_of(2) {
            out.push_str(segment);
            continue;
        }
        let mut open = true;
        for ch in segment.chars() {
            if ch == '"' {
                out.push(if open { '“' } else { '”' });
                open = !open;
            } else {
                out.push(ch);
            }
        }
    }
    out
}

fn unify_segment(segment: &str) -> String {
    if !segment.matches('"').count().is_multiple_of(2)
        || SYNTAX_FRAGMENTS
            .iter()
            .any(|fragment| segment.contains(fragment))
    {
        return segment.to_string();
    }
    let chars: Vec<char> = segment.chars().collect();
    let quotes: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter(|(_, &ch)| ch == '"')
        .map(|(index, _)| index)
        .collect();
    let mut convert = vec![false; quotes.len()];
    for (pair, group) in quotes.chunks(2).enumerate() {
        let (open, close) = (group[0], group[1]);
        let before = open.checked_sub(1).map(|k| chars[k]);
        let after = chars.get(close + 1).copied();
        let content = &chars[open + 1..close];
        let opens_cleanly = before
            .is_none_or(|ch| ch.is_whitespace() || OPENERS_BEFORE.contains(ch))
            && content.iter().any(|ch| !ch.is_whitespace());
        let closes_cleanly = content.last().is_some_and(|ch| !ch.is_whitespace())
            && after.is_none_or(|ch| ch.is_whitespace() || !ch.is_alphanumeric());
        let technical = content.iter().any(|ch| TECHNICAL_CONTENT.contains(*ch));
        if opens_cleanly && closes_cleanly && !technical {
            convert[pair * 2] = true;
            convert[pair * 2 + 1] = true;
        }
    }
    if !convert.iter().any(|flag| *flag) {
        return segment.to_string();
    }
    let mut out = String::with_capacity(segment.len() + 8);
    let mut quote = 0usize;
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '"' && quotes.get(quote) == Some(&index) {
            out.push(if convert[quote] && quote.is_multiple_of(2) {
                '«'
            } else if convert[quote] {
                '»'
            } else {
                '"'
            });
            quote += 1;
        } else {
            out.push(ch);
        }
    }
    out
}

/// A word written in all capitals: an acronym like «ПК», «РФ» or «API».
fn is_all_caps_word(word: &str) -> bool {
    let mut letters = 0usize;
    for ch in word.chars().filter(|ch| ch.is_alphabetic()) {
        letters += 1;
        if !ch.is_uppercase() {
            return false;
        }
    }
    letters >= 2
}

/// A word with an inner capital, like «GitHub» or «VoiceDeck».
fn has_inner_capital(word: &str) -> bool {
    let mut letters = word.chars().filter(|ch| ch.is_alphabetic());
    letters.next();
    letters.any(char::is_uppercase)
}

/// Restore a capital the ASR had on a mid-sentence word, usually a name or a
/// place, that the cleanup model lowercased. Sentence-initial words stay with
/// the model so its boundary decisions remain authoritative. Latin names and
/// acronyms keep the exact spelling the ASR produced («ПК», «1С», «GitHub»,
/// «iPhone»), but a canonical brand spelling written by the model («iPhone»,
/// «macOS», «GitHub») is never re-cased from an ASR variant like «Iphone».
/// Ordinary words that can arrive in uppercase from ASR (emphasis or noise)
/// but are not acronyms or brand names; restoring their caps would misread
/// the speaker's normal sentence.
fn is_common_all_caps_word(word: &str) -> bool {
    matches!(
        word.to_lowercase().as_str(),
        "не" | "ни"
            | "все"
            | "всё"
            | "вы"
            | "мы"
            | "он"
            | "она"
            | "оно"
            | "они"
            | "я"
            | "да"
            | "нет"
            | "на"
            | "за"
            | "по"
            | "то"
            | "это"
            | "как"
            | "что"
            | "для"
            | "или"
            | "the"
            | "and"
            | "not"
            | "for"
            | "all"
            | "yes"
            | "no"
    )
}

pub fn restore_mid_sentence_caps(raw: &str, cleaned: &str) -> String {
    let raw_spans = word_spans(raw);
    let out_spans = word_spans(cleaned);
    if raw_spans.is_empty() || out_spans.is_empty() {
        return cleaned.to_string();
    }
    let raw_words: Vec<String> = raw_spans
        .iter()
        .map(|&(start, end)| word_core(&raw[start..end]))
        .collect();
    let out_words: Vec<String> = out_spans
        .iter()
        .map(|&(start, end)| word_core(&cleaned[start..end]))
        .collect();
    let sentences = sentence_ids(raw, &raw_spans);
    let align = align_words(&raw_words, &out_words);
    // Every edit is a byte range of the original `cleaned`, applied from the
    // end so earlier offsets stay valid whatever the replacement length is.
    let mut actions: Vec<(usize, usize, String)> = Vec::new();
    for index in 1..raw_spans.len() {
        let Some(out_index) = align[index] else {
            continue;
        };
        if sentences[index] != sentences[index - 1] {
            continue;
        }
        let raw_word = &raw[raw_spans[index].0..raw_spans[index].1];
        let out_word = &cleaned[out_spans[out_index].0..out_spans[out_index].1];
        let Some(raw_first) = first_letter(raw_word) else {
            continue;
        };
        let Some(out_first) = first_letter(out_word) else {
            continue;
        };
        let core = word_core(out_word);
        // The model wrote a canonical brand or city spelling already.
        if crate::decoder::canonical_surface(&core) == Some(out_word) {
            continue;
        }
        let same_word = core == word_core(raw_word);
        // An acronym or a mixed-case name (including lower-camel «iPhone»)
        // has no single-letter rule: when the model only changed its case,
        // the ASR spelling comes back whole.
        let all_caps_acronym = is_all_caps_word(raw_word)
            && !is_common_all_caps_word(raw_word)
            && raw_word.chars().filter(|ch| ch.is_alphabetic()).count() <= 4;
        let exact_shape =
            all_caps_acronym || (has_inner_capital(raw_word) && !is_all_caps_word(raw_word));
        // An ordinary word shouted in caps by ASR keeps the model's casing;
        // only acronyms and mixed-case names may bring caps back.
        if is_all_caps_word(raw_word) && !all_caps_acronym {
            continue;
        }
        if same_word && exact_shape && out_word != raw_word {
            actions.push((
                out_spans[out_index].0,
                out_spans[out_index].1,
                raw_word.to_string(),
            ));
            continue;
        }
        if raw_first.is_uppercase() && out_first.is_lowercase() {
            // Capitalise the first letter, not a leading digit («1с» → «1С»).
            let Some((offset, ch)) = out_word.char_indices().find(|(_, ch)| ch.is_alphabetic())
            else {
                continue;
            };
            let start = out_spans[out_index].0 + offset;
            actions.push((start, start + ch.len_utf8(), ch.to_uppercase().collect()));
        }
    }
    actions.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut out = cleaned.to_string();
    for (start, end, replacement) in actions {
        out.replace_range(start..end, &replacement);
    }
    out
}

/// Words whose removal flips the meaning of a sentence.
const PROTECTED_NEGATIONS: &[&str] = &["не", "ни"];

/// Words with the comma that stood before them, so a repair marker
/// («в три, нет, в четыре») can be told from a real «нет».
/// Tokens with punctuation before them: `(word, comma_before, new_sentence)`.
fn words_with_comma_before(text: &str) -> Vec<(String, bool, bool)> {
    let spans = word_spans(text);
    let mut out = Vec::with_capacity(spans.len());
    let mut previous_end = 0usize;
    for &(start, end) in &spans {
        let gap = &text[previous_end..start];
        let new_sentence =
            gap.contains('.') || gap.contains('!') || gap.contains('?') || gap.contains('\n');
        out.push((
            word_core(&text[start..end]),
            gap.contains(','),
            new_sentence,
        ));
        previous_end = end;
    }
    out
}

/// Collapse a word or phrase said twice in a row: the next token run that
/// equals the tail of the output is dropped (up to eight words).
fn without_adjacent_repeats(tokens: Vec<(String, bool, bool)>) -> Vec<(String, bool, bool)> {
    let mut out: Vec<(String, bool, bool)> = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let max_size = 8usize.min(out.len()).min(tokens.len() - index);
        let mut matched = 0usize;
        for size in (1..=max_size).rev() {
            if out[out.len() - size..]
                .iter()
                .zip(&tokens[index..index + size])
                .all(|(kept, next)| kept.0 == next.0)
            {
                matched = size;
                break;
            }
        }
        if matched > 0 {
            index += matched;
            continue;
        }
        out.push(tokens[index].clone());
        index += 1;
    }
    out
}

/// Openers and fillers that may stand before a comma, so "Ну, то есть…" or
/// "Ну, нет, я не буду" is not mistaken for the repair pattern.
const REPAIR_OPENERS: &[&str] = &[
    "ну",
    "вот",
    "короче",
    "слушай",
    "смотри",
    "значит",
    "так",
    "да",
    "просто",
    "типа",
];

/// True when word `index` starts the repair pattern «X, нет, Y» or
/// «X, то есть Y»: a comma before it that follows a real content word.
fn starts_repair(tokens: &[(String, bool, bool)], index: usize) -> bool {
    tokens[index].1 && index > 0 && !REPAIR_OPENERS.contains(&tokens[index - 1].0.as_str())
}

/// A repair block whose false start contains a negation may itself be dropped
/// («Он не пришёл, то есть пришёл.» → «Он пришёл.»): the correction repeats a
/// content word from the false start, which is how the decoder recognises a
/// repair. Marks the false-start tokens whose protected words are not required.
/// Only the sentence containing the marker is excluded, so an earlier
/// sentence's negation keeps its protection.
fn repair_false_start(tokens: &[(String, bool, bool)]) -> Vec<bool> {
    let mut excluded = vec![false; tokens.len()];
    for index in 0..tokens.len() {
        let marker_len = if tokens[index].0 == "нет" {
            1
        } else if tokens[index].0 == "то"
            && tokens.get(index + 1).is_some_and(|next| next.0 == "есть")
        {
            2
        } else {
            continue;
        };
        if !starts_repair(tokens, index) || index + marker_len >= tokens.len() {
            continue;
        }
        let repeats_prefix = tokens[index + marker_len..].iter().any(|(word, _, _)| {
            word.chars().count() >= 3
                && tokens[..index]
                    .iter()
                    .any(|(prefix_word, _, _)| prefix_word == word)
        });
        if repeats_prefix {
            for slot in (0..index).rev() {
                excluded[slot] = true;
                if tokens[slot].2 {
                    break;
                }
            }
        }
    }
    excluded
}

/// Whether `cleaned` keeps every meaning-critical word of `raw`: the
/// negations «не»/«ни», a real «нет» (not the repair marker in «X, нет, Y»)
/// and the connective «то есть» (not the repair construction «X, то есть Y»).
/// Repeated sentences and immediate repeats are collapsed first, so a doubled
/// phrase is not mistaken for a lost negation.
pub fn preserves_meaning(raw: &str, cleaned: &str) -> bool {
    let expected =
        without_adjacent_repeats(words_with_comma_before(&collapse_repeated_sentences(raw)));
    let got = without_adjacent_repeats(words_with_comma_before(&collapse_repeated_sentences(
        cleaned,
    )));
    let excluded = repair_false_start(&expected);
    let count_negations = |tokens: &[(String, bool, bool)], skip: &[bool]| -> usize {
        tokens
            .iter()
            .enumerate()
            .filter(|(index, (word, _, _))| {
                PROTECTED_NEGATIONS.contains(&word.as_str())
                    && !skip.get(*index).copied().unwrap_or(false)
            })
            .count()
    };
    let count_real_net = |tokens: &[(String, bool, bool)], skip: &[bool]| -> usize {
        tokens
            .iter()
            .enumerate()
            .filter(|(index, (word, _, _))| {
                // «X, нет» at the very end is a question tag, not a repair:
                // a repair needs a correction word after the marker.
                word == "нет"
                    && !skip.get(*index).copied().unwrap_or(false)
                    && !(starts_repair(tokens, *index) && *index + 1 < tokens.len())
            })
            .count()
    };
    let count_to_est = |tokens: &[(String, bool, bool)], skip: &[bool]| -> usize {
        (0..tokens.len().saturating_sub(1))
            .filter(|&index| {
                tokens[index].0 == "то"
                    && tokens[index + 1].0 == "есть"
                    && !skip.get(index).copied().unwrap_or(false)
                    && !starts_repair(tokens, index)
            })
            .count()
    };
    count_negations(&got, &[]) >= count_negations(&expected, &excluded)
        && count_real_net(&got, &[]) >= count_real_net(&expected, &excluded)
        && count_to_est(&got, &[]) >= count_to_est(&expected, &excluded)
}

fn sentence_key(sentence: &str) -> Vec<String> {
    sentence
        .split(|ch: char| !ch.is_alphanumeric() && ch != '-')
        .filter(|word| !word.is_empty() && word.len() > 1)
        .map(|word| word.to_lowercase())
        .collect()
}

/// Split text into sentences, treating `.`, `!` and `?` as boundaries only
/// when whitespace follows and the sentence already has a word of two or more
/// letters, so "т.д." and numbers stay intact.
fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut sentences: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut last_word_len = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        current.push(ch);
        let boundary = matches!(ch, '.' | '!' | '?')
            && last_word_len >= 2
            && chars
                .get(index + 1)
                .map(|next| next.is_whitespace())
                .unwrap_or(true);
        if boundary {
            sentences.push(current.trim().to_string());
            current.clear();
        }
        if ch.is_alphanumeric() {
            last_word_len += 1;
        } else {
            last_word_len = 0;
        }
        index += 1;
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_string());
    }
    sentences
}

/// Drop a sentence that repeats the previous one word for word. The dictation
/// often doubles a phrase; only exact repeats of three or more words are
/// removed, and the first copy keeps its own punctuation.
pub fn collapse_repeated_sentences(text: &str) -> String {
    // Paragraph and list breaks belong to the line head: keep them.
    text.split('\n')
        .map(collapse_repeated_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn collapse_repeated_line(text: &str) -> String {
    let sentences = split_sentences(text);
    let mut kept: Vec<String> = Vec::new();
    let mut previous: Vec<String> = Vec::new();
    for sentence in sentences {
        let key = sentence_key(&sentence);
        let repeat = key.len() >= 3 && key == previous;
        if !repeat {
            kept.push(sentence);
            previous = key;
        }
    }
    let joined = kept.join(" ");
    collapse_dash_doubled(&joined).unwrap_or(joined)
}

/// Collapse text whose two halves repeat each other and are joined by spaced
/// dashes, which is how the model renders a phrase dictated twice.
fn collapse_dash_doubled(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.split(" — ").collect();
    if parts.len() < 4 || !parts.len().is_multiple_of(2) {
        return None;
    }
    let half = parts.len() / 2;
    let left: Vec<Vec<String>> = parts[..half]
        .iter()
        .map(|part| sentence_key(part))
        .collect();
    let right: Vec<Vec<String>> = parts[half..]
        .iter()
        .map(|part| sentence_key(part))
        .collect();
    if left != right {
        return None;
    }
    let terminal = text
        .chars()
        .rev()
        .find(|ch| matches!(ch, '.' | '!' | '?'))
        .unwrap_or('.');
    let mut out = parts[..half].join(" — ");
    out.push(terminal);
    Some(out)
}

/// A second colon within a few words means the decoder split one
/// construction twice ("важный момент: еще: вам нужно"); keep the first.
pub fn drop_double_colons(text: &str) -> String {
    text.split('\n')
        .map(drop_double_colons_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn drop_double_colons_line(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut colon_word: Option<usize> = None;
    for (word_index, token) in text.split_whitespace().enumerate() {
        let mut token = token.to_string();
        // Times and ratios ("12:30") carry a colon that is part of the token.
        let carries_colon = token.contains(':') && !token.chars().any(|ch| ch.is_ascii_digit());
        if carries_colon {
            let duplicate = colon_word.is_some_and(|seen| word_index - seen <= 4);
            if duplicate {
                token = token.replace(':', "");
            } else {
                colon_word = Some(word_index);
            }
        }
        if !token.is_empty() {
            out.push(token);
        }
    }
    out.join(" ")
}

/// Head words that legitimately take a colon. A one- or two-word head outside
/// this list is a decoder slip ("Контур: все с контуром работаем"), so the
/// colon becomes a comma.
const COLON_CUE_HEADS: &[&str] = &[
    "итог",
    "вывод",
    "причина",
    "проблема",
    "вопрос",
    "ответ",
    "правило",
    "план",
    "задача",
    "идея",
    "важно",
    "внимание",
    "запомни",
    "запомните",
    "главное",
    "суть",
    "смысл",
    "пример",
    "вариант",
    "плюс",
    "минус",
    "еще раз",
    "ещё раз",
    "давайте так",
    "честно скажу",
    "если честно",
    "важный момент",
    "причина простая",
    "важно не забыть",
    "нужно",
    "осталось",
    "уточни",
    "проверь",
    "сказал",
    "сказала",
    "спросил",
    "спросила",
    "ответил",
    "ответила",
    "написал",
    "написала",
    "крикнул",
    "крикнула",
    "повторил",
    "повторила",
];
/// Nouns that count things in front of an enumeration ("три вещи: ...").
const COLON_COUNT_HEADS: &[&str] = &[
    "вещи",
    "вещей",
    "пункта",
    "пунктов",
    "параметра",
    "параметров",
    "документа",
    "документов",
    "правила",
    "правил",
    "шага",
    "шагов",
];

/// Keep a colon only after a recognizable cue head, a counting noun or an
/// opening quote clause; otherwise turn it into a comma. A head of three words
/// or more is a full clause and keeps its colon.
pub fn restrict_colons(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut head_start = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch == ':' && !colon_inside_digits(&chars, index) {
            let mut look = index + 1;
            while look < chars.len() && matches!(chars[look], ' ' | '\n') {
                look += 1;
            }
            let next_is_quote = look < chars.len() && chars[look] == '«';
            // A colon that opens a bullet list keeps its place whatever the
            // head words are.
            let next_is_bullet = look < chars.len() && chars[look] == '•';
            let head: String = chars[head_start..index].iter().collect();
            if next_is_quote || next_is_bullet || colon_head_is_allowed(&head) {
                out.push(':');
            } else {
                out.push(',');
            }
            index += 1;
            continue;
        }
        if matches!(ch, '.' | '!' | '?' | ';' | '«') {
            head_start = index + 1;
        }
        out.push(ch);
        index += 1;
    }
    out
}

fn colon_inside_digits(chars: &[char], index: usize) -> bool {
    let before = index
        .checked_sub(1)
        .and_then(|position| chars.get(position))
        .is_some_and(|ch| ch.is_ascii_digit());
    let after = chars.get(index + 1).is_some_and(|ch| ch.is_ascii_digit());
    before && after
}

fn colon_head_is_allowed(head: &str) -> bool {
    let words: Vec<String> = head
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '-')
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect();
    let Some(last) = words.last() else {
        return false;
    };
    if COLON_CUE_HEADS.contains(&last.as_str()) || COLON_COUNT_HEADS.contains(&last.as_str()) {
        return true;
    }
    if words.len() == 2 {
        let joined = format!("{} {}", words[0], words[1]);
        return COLON_CUE_HEADS.contains(&joined.as_str());
    }
    words.len() > 2
}

/// A comma never stands before a terminal mark: the decoder can produce
/// "да,." or "готово, ?" when two heads disagree.
pub fn drop_comma_before_terminal(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == ',' {
            let mut look = index + 1;
            while look < chars.len() && chars[look] == ' ' {
                look += 1;
            }
            if look < chars.len() && matches!(chars[look], '.' | '?' | '!' | ';' | ':') {
                // Skip the comma and the spaces in front of the mark.
                index = look;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

#[cfg(test)]
mod number_bullet_tests {
    use super::drop_bullets_on_number_lines;

    #[test]
    fn bullets_on_a_bare_count_disappear() {
        let text = "Два три четыре\n• пять\n• пять-четыре три два один.";
        assert_eq!(
            drop_bullets_on_number_lines(text),
            "Два три четыре пять пять-четыре три два один."
        );
    }

    #[test]
    fn real_list_items_keep_their_bullets() {
        let text = "Купи продукты:\n• хлеб\n• молоко";
        assert_eq!(drop_bullets_on_number_lines(text), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restored(raw: &str, cleaned: &str) -> String {
        enforce_invariants(raw, cleaned)
    }

    #[test]
    fn explanatory_colon_is_not_downgraded() {
        assert_eq!(
            restored(
                "Такой вопрос: а может ли один чат передавать задачи?",
                "Такой вопрос, а может ли один чат передавать задачи?"
            ),
            "Такой вопрос: а может ли один чат передавать задачи?"
        );
        assert_eq!(
            restored(
                "Смотри, и логика такая: если релиз скачан, то он качается.",
                "Смотри, и логика такая если релиз скачан, то он качается."
            ),
            "Смотри, и логика такая: если релиз скачан, то он качается."
        );
    }

    #[test]
    fn colon_before_direct_speech_is_left_to_the_model() {
        assert_eq!(
            restored("Он сказал: Я приеду завтра.", "Он сказал, Я приеду завтра."),
            "Он сказал, Я приеду завтра."
        );
    }

    #[test]
    fn glued_tokens_are_not_word_boundaries() {
        assert_eq!(
            restored("Встреча в 12:30 завтра.", "Встреча в 12:30 завтра."),
            "Встреча в 12:30 завтра."
        );
        assert_eq!(
            restored("Сайт example.com открыт.", "Сайт example,com открыт."),
            "Сайт example,com открыт."
        );
    }

    #[test]
    fn question_mark_survives_when_the_sentence_asks() {
        // "или" marks an alternative question.
        assert_eq!(
            restored(
                "Может ли автоматизация кидать задачи или нет? И потом проверим.",
                "Может ли автоматизация кидать задачи или нет. И потом проверим."
            ),
            "Может ли автоматизация кидать задачи или нет? И потом проверим."
        );
        // A question word with a second-person verb.
        assert_eq!(
            restored(
                "То куда посоветуешь, чтобы не было дождей? Потом поедем.",
                "То куда посоветуешь, чтобы не было дождей. Потом поедем."
            ),
            "То куда посоветуешь, чтобы не было дождей? Потом поедем."
        );
        // A question word with a dative pronoun.
        assert_eq!(
            restored(
                "Что нам делать дальше? Скажи.",
                "Что нам делать дальше. Скажи."
            ),
            "Что нам делать дальше? Скажи."
        );
        // A short question that opens with a question word.
        assert_eq!(
            restored("Куда поехать? Реши сам.", "Куда поехать. Реши сам."),
            "Куда поехать? Реши сам."
        );
        assert_eq!(
            restored("Do you like it? Tell me.", "Do you like it. Tell me."),
            "Do you like it? Tell me."
        );
    }

    #[test]
    fn question_particle_anywhere_keeps_the_mark() {
        assert_eq!(
            restored(
                "Можно ли сопоставить то, что есть на диске? Этот геймс большой.",
                "Можно ли сопоставить то, что есть на диске. этот геймс большой."
            ),
            "Можно ли сопоставить то, что есть на диске? Этот геймс большой."
        );
        // No mark at all: the question mark is put back and the next
        // sentence capitalised.
        assert_eq!(
            restored(
                "Можно ли сопоставить то, что есть на диске? Этот геймс большой.",
                "Можно ли сопоставить то, что есть на диске Этот геймс большой."
            ),
            "Можно ли сопоставить то, что есть на диске? Этот геймс большой."
        );
        // A comma join is the model's reading of one continuing question: it
        // ends with the question mark, not with a full stop.
        assert_eq!(
            restored(
                "Можно ли сопоставить то, что есть на диске? Этот геймс большой.",
                "Можно ли сопоставить то, что есть на диске, этот геймс большой."
            ),
            "Можно ли сопоставить то, что есть на диске, этот геймс большой?"
        );
    }

    #[test]
    fn tag_question_keeps_its_mark_at_the_end() {
        assert_eq!(
            restored(
                "Присылать он будет в этот чат, правильно?",
                "Присылать он будет в этот чат, правильно."
            ),
            "Присылать он будет в этот чат, правильно?"
        );
        assert_eq!(
            restored(
                "Присылать он будет в этот чат, правильно?",
                "Присылать он будет в этот чат, правильно"
            ),
            "Присылать он будет в этот чат, правильно?"
        );
        assert_eq!(
            restored(
                "Присылать он будет в этот чат, правильно? Потом проверим.",
                "Присылать он будет в этот чат, правильно Потом проверим."
            ),
            "Присылать он будет в этот чат, правильно? Потом проверим."
        );
    }

    #[test]
    fn statement_keeps_the_models_decision() {
        assert_eq!(
            restored("Ну, я пошёл работать?", "Ну, я пошёл работать."),
            "Ну, я пошёл работать."
        );
        // Question words inside a statement do not make it a question.
        assert_eq!(
            restored(
                "Как я говорил выше, что будем отслеживать статистику, чтобы видеть, что, куда, как?",
                "Как я говорил выше, что будем отслеживать статистику, чтобы видеть, что, куда, как."
            ),
            "Как я говорил выше, что будем отслеживать статистику, чтобы видеть, что, куда, как."
        );
        assert_eq!(
            restored("What I need is a break?", "What I need is a break."),
            "What I need is a break."
        );
    }

    #[test]
    fn question_mark_already_present_or_replaced_by_exclamation_is_untouched() {
        assert_eq!(restored("Ну ты что?", "Ну ты что!"), "Ну ты что!");
        assert_eq!(restored("Ну ты что?", "Ну ты что?"), "Ну ты что?");
    }

    #[test]
    fn dropped_sentence_boundary_is_restored() {
        assert_eq!(
            restored(
                "Лучше один раз увидеть, чем сто раз услышать. Запиши, что пароль от Wi-Fi мята.",
                "Лучше один раз увидеть, чем сто раз услышать Запиши, что пароль от Wi-Fi мята."
            ),
            "Лучше один раз увидеть, чем сто раз услышать. Запиши, что пароль от Wi-Fi мята."
        );
    }

    #[test]
    fn sentence_boundary_survives_a_deleted_filler() {
        assert_eq!(
            restored(
                "Он сказал, что придёт. Ну и потом проверим.",
                "Он сказал, что придёт и потом проверим."
            ),
            "Он сказал, что придёт. И потом проверим."
        );
    }

    #[test]
    fn sentence_start_is_capitalized_after_a_removed_filler() {
        assert_eq!(
            restored("Ну. Короче, давай дальше.", "Ну. давай дальше."),
            "Ну. Давай дальше."
        );
        // Latin identifiers keep the case the cleanup gave them.
        assert_eq!(
            restored(
                "Готово. Cleanup int 8 проверь.",
                "Готово. cleanup int 8 проверь."
            ),
            "Готово. cleanup int 8 проверь."
        );
    }

    #[test]
    fn deliberate_joins_are_kept() {
        // A comma join is the model's own decision.
        assert_eq!(
            restored("Ну. Давай дальше.", "Ну, давай дальше."),
            "Ну, давай дальше."
        );
        // A dash join too.
        assert_eq!(
            restored("Москва. Столица.", "Москва — столица."),
            "Москва — столица."
        );
    }

    #[test]
    fn deleted_leading_filler_keeps_words_aligned() {
        let cleaned = "Я вижу это так всё-таки, что он не автоматически чистит.";
        assert_eq!(
            restored(
                "Ну, я вижу это так всё-таки, что он не автоматически чистит.",
                cleaned
            ),
            cleaned
        );
    }

    #[test]
    fn several_separate_deletions_stay_aligned() {
        // Three fillers vanish at different places before the guarded gap.
        assert_eq!(
            restored(
                "Вот так, ну, короче, побольше инфы. А, ну и оценка Steam: где она?",
                "Так побольше инфы. А и оценка Steam, где она?"
            ),
            "Так побольше инфы. А и оценка Steam: где она?"
        );
        // Rewritten words (a changed surface) do not derail the alignment.
        assert_eq!(
            restored(
                "Он щас придёт. Потом проверим: как вышло.",
                "Он сейчас придёт Потом проверим, как вышло."
            ),
            "Он сейчас придёт. Потом проверим: как вышло."
        );
    }

    #[test]
    fn a_colon_never_replaces_commas_around_deleted_fillers() {
        let once = restored(
            "Вот так, ну, короче, побольше инфы, потому что сейчас это не очень.",
            "Так: побольше инфы, потому что сейчас это не очень.",
        );
        assert_eq!(once, "Так, побольше инфы, потому что сейчас это не очень.");
        assert_eq!(restored(&once, &once), once);
        // A colon the input itself dictated stays.
        assert_eq!(
            restored(
                "Такой вопрос: как ещё подключить трекеры?",
                "Такой вопрос: как ещё подключить трекеры?"
            ),
            "Такой вопрос: как ещё подключить трекеры?"
        );
    }

    #[test]
    fn spaced_dash_from_the_input_is_kept() {
        // The model dropped the dash of direct speech.
        assert_eq!(
            restored(
                "Он сказал: \"Я приеду завтра\", — и улыбнулся.",
                "Он сказал: «Я приеду завтра», и улыбнулся."
            ),
            "Он сказал: «Я приеду завтра», — и улыбнулся."
        );
        // Kept by the model, or read as two sentences: nothing is added.
        assert_eq!(
            restored("Москва — столица.", "Москва — столица."),
            "Москва — столица."
        );
        assert_eq!(
            restored("Сказал — и ушёл.", "Сказал. И ушёл."),
            "Сказал. И ушёл."
        );
    }

    #[test]
    fn a_statement_is_never_turned_into_a_question() {
        // Real dictation: the model upgraded a full stop to "?" on a plain
        // statement after deleting the filler "вот".
        let once = restored(
            "И постер у тебя не тот стоит, то есть явно что-то не то ты выцепил в качестве постера вот. Ну, пока такие идеи.",
            "И постер у тебя не тот стоит, то есть явно что-то не то ты выцепил в качестве постера? пока такие идеи.",
        );
        assert_eq!(
            once,
            "И постер у тебя не тот стоит, то есть явно что-то не то ты выцепил в качестве постера. Пока такие идеи."
        );
        assert_eq!(restored(&once, &once), once);
        // A real question keeps its mark even when ASR wrote a full stop.
        assert_eq!(
            restored("Ты правильно понял.", "Ты правильно понял?"),
            "Ты правильно понял?"
        );
        assert_eq!(
            restored("Куда ты поставил постер.", "Куда ты поставил постер?"),
            "Куда ты поставил постер?"
        );
    }

    #[test]
    fn joined_question_closes_with_a_question_mark() {
        // The model joined the question to the next clause with a comma and
        // ended the whole sentence with a full stop.
        assert_eq!(
            restored(
                "Можно ли сопоставить то, что есть на диске? Вот этот геймс с раздачами и найти версии.",
                "Можно ли сопоставить то, что есть на диске, вот этот геймс с раздачами и найти версии."
            ),
            "Можно ли сопоставить то, что есть на диске, вот этот геймс с раздачами и найти версии?"
        );
        // A statement joined the same way keeps its full stop.
        assert_eq!(
            restored(
                "Надо проверить диск. Вот этот геймс.",
                "Надо проверить диск, вот этот геймс."
            ),
            "Надо проверить диск, вот этот геймс."
        );
    }

    #[test]
    fn conjunctions_are_not_split_by_a_comma() {
        assert_eq!(
            fix_conjunction_commas("Так, что давай дальше."),
            "Так что давай дальше."
        );
        assert_eq!(fix_conjunction_commas("то, есть завтра"), "то есть завтра");
        // "Так" of the previous clause keeps its comma.
        assert_eq!(
            fix_conjunction_commas("Сделай так, что запомнится."),
            "Сделай так, что запомнится."
        );
        assert_eq!(fix_conjunction_commas("Без изменений."), "Без изменений.");
    }

    #[test]
    fn a_second_colon_within_four_words_is_dropped() {
        assert_eq!(
            drop_double_colons("Тут важный момент: еще: вам нужно будет"),
            "Тут важный момент: еще вам нужно будет"
        );
        assert_eq!(
            drop_double_colons("Контуры: там логистика, маркировка"),
            "Контуры: там логистика, маркировка"
        );
        // A time keeps its colon, and far-apart colons both stay.
        assert_eq!(
            drop_double_colons("Встреча в 12:30, потом итог: всё готово"),
            "Встреча в 12:30, потом итог: всё готово"
        );
    }

    #[test]
    fn a_comma_before_a_terminal_mark_is_dropped() {
        assert_eq!(drop_comma_before_terminal("Да,."), "Да.");
        assert_eq!(drop_comma_before_terminal("Готово, ?"), "Готово?");
        assert_eq!(drop_comma_before_terminal("Так, дальше."), "Так, дальше.");
    }

    #[test]
    fn paragraphs_and_bullets_follow_the_user_settings() {
        let text = "Список покупок:
• хлеб
• молоко
Второй абзац.";
        // Everything on: untouched.
        assert_eq!(shape_output(text, true, true), text);
        // Paragraphs off: one running line.
        assert_eq!(
            shape_output(text, false, true),
            "Список покупок:
• хлеб
• молоко Второй абзац."
        );
        // Bullets off: items become sentences, the paragraph break stays.
        assert_eq!(
            shape_output(text, true, false),
            "Список покупок:
хлеб.
молоко.
Второй абзац."
        );
        // Both off.
        assert_eq!(
            shape_output(text, false, false),
            "Список покупок: хлеб. молоко. Второй абзац."
        );
    }

    #[test]
    fn paragraph_and_list_breaks_survive_the_guards() {
        let list = "Список покупок:\n• хлеб\n• молоко\n• сыр.";
        assert_eq!(collapse_repeated_sentences(list), list);
        assert_eq!(drop_double_colons(list), list);
        assert_eq!(restrict_colons(list), list);
        let paragraphs = "Первый абзац закончился.\nВторой начался.";
        assert_eq!(collapse_repeated_sentences(paragraphs), paragraphs);
    }

    #[test]
    fn a_colon_after_a_bare_noun_becomes_a_comma() {
        assert_eq!(
            restrict_colons("Контур: все с контуром работаем."),
            "Контур, все с контуром работаем."
        );
        assert_eq!(
            restrict_colons("Склад: где-то что-то получает."),
            "Склад, где-то что-то получает."
        );
        // Cue heads, counting nouns, a quote and a full clause keep the colon.
        assert_eq!(
            restrict_colons("Итог: мы закрыли квартал."),
            "Итог: мы закрыли квартал."
        );
        assert_eq!(
            restrict_colons("Нужно сделать три вещи: проверить и отправить."),
            "Нужно сделать три вещи: проверить и отправить."
        );
        assert_eq!(
            restrict_colons("Он сказал: «Подумаю»."),
            "Он сказал: «Подумаю»."
        );
        assert_eq!(
            restrict_colons("Сегодня передам коллеге: ответят по срокам."),
            "Сегодня передам коллеге: ответят по срокам."
        );
        // A time keeps its colon.
        assert_eq!(
            restrict_colons("Встреча в 12:30, потом созвон."),
            "Встреча в 12:30, потом созвон."
        );
    }

    #[test]
    fn unchanged_output_is_returned_verbatim() {
        let text = "Так, теперь вопрос такой: как ещё подключить несколько трекеров сюда? В частности скину ссылки.";
        assert_eq!(restored(text, text), text);
        assert_eq!(restored("", ""), "");
        assert_eq!(restored("Привет", "Привет"), "Привет");
        assert_eq!(restored("Привет", "!!!"), "!!!");
    }

    #[test]
    fn guards_are_idempotent() {
        let raw = "Такой вопрос: а может ли один чат передавать задачи или нет? И потом. Запиши.";
        let once = restored(
            raw,
            "Такой вопрос, а может ли один чат передавать задачи или нет. И потом Запиши.",
        );
        assert_eq!(
            once,
            "Такой вопрос: а может ли один чат передавать задачи или нет? И потом. Запиши."
        );
        assert_eq!(restored(&once, &once), once);
        assert_eq!(restored(raw, &once), once);
    }

    #[test]
    fn straight_quotes_become_guillemets_in_russian_text() {
        assert_eq!(
            unify_quotes("Компания «Яндекс» представила проект \"Северный поток\"."),
            "Компания «Яндекс» представила проект «Северный поток»."
        );
        assert_eq!(
            unify_quotes("Он сказал: \"Я приеду завтра\", и улыбнулся."),
            "Он сказал: «Я приеду завтра», и улыбнулся."
        );
        assert_eq!(
            unify_quotes("Компания \"Аэрофлот\" представила \"новый продукт\""),
            "Компания «Аэрофлот» представила «новый продукт»"
        );
        assert_eq!(
            unify_quotes("Проект «Северный поток» готов."),
            "Проект «Северный поток» готов."
        );
    }

    #[test]
    fn technical_and_unbalanced_quotes_are_kept() {
        let json = "{\"name\": \"значение\"}";
        assert_eq!(unify_quotes(json), json);
        let path = "Открой \"C:\\Users\\user\" и посмотри.";
        assert_eq!(unify_quotes(path), path);
        let identifier = "Проверь файл \"cleanup_int8\" завтра.";
        assert_eq!(unify_quotes(identifier), identifier);
        let inches = "Купил телевизор 55\" и монитор 27\".";
        assert_eq!(unify_quotes(inches), inches);
        assert_eq!(unify_quotes("Он сказал \"привет"), "Он сказал \"привет");
        let code = "Запусти `print(\"x\")` сейчас.";
        assert_eq!(unify_quotes(code), code);
    }

    #[test]
    fn english_caps_fix_pronoun_and_days() {
        assert_eq!(
            english_caps("and i work at acme on monday"),
            "and I work at acme on Monday"
        );
        assert_eq!(
            english_caps("i'm sure the meeting is in september"),
            "I'm sure the meeting is in September"
        );
        assert_eq!(english_caps("the API is fine"), "the API is fine");
        assert_eq!(english_caps("i've sent it"), "I've sent it");
        assert_eq!(english_caps("we may go on friday"), "we may go on Friday");
    }

    #[test]
    fn english_text_takes_curly_double_quotes() {
        assert_eq!(
            unify_quotes("He said \"hello\" to me."),
            "He said “hello” to me."
        );
        assert_eq!(
            unify_quotes("The film \"Number One\" is out."),
            "The film “Number One” is out."
        );
        let code = "Run `print(\"x\")` now.";
        assert_eq!(unify_quotes(code), code);
        let stray = "He said \"hello";
        assert_eq!(unify_quotes(stray), stray);
        assert!(!is_russian("He said hello to me."));
        assert!(is_russian("Открой файл cleanup int 8"));
    }

    #[test]
    fn keeps_proper_noun_caps_from_asr() {
        assert_eq!(
            restore_mid_sentence_caps("Ехал Грек через реку", "Ехал грек через реку"),
            "Ехал Грек через реку"
        );
        assert_eq!(
            restore_mid_sentence_caps("ехал грек через реку", "Ехал грек через реку"),
            "Ехал грек через реку"
        );
    }

    #[test]
    fn restores_latin_names_and_acronyms_from_asr() {
        assert_eq!(
            restore_mid_sentence_caps(
                "Я же сказал, посмотри, как это сделано в Rusty Filez.",
                "Я же сказал, посмотри, как это сделано в rusty filez."
            ),
            "Я же сказал, посмотри, как это сделано в Rusty Filez."
        );
        assert_eq!(
            restore_mid_sentence_caps(
                "У меня ПК зависает после перезапуска.",
                "У меня пк зависает после перезапуска."
            ),
            "У меня ПК зависает после перезапуска."
        );
        assert_eq!(
            restore_mid_sentence_caps(
                "У меня ПК зависает после перезапуска.",
                "У меня Пк зависает после перезапуска."
            ),
            "У меня ПК зависает после перезапуска."
        );
        assert_eq!(
            restore_mid_sentence_caps(
                "Обнови GitHub Actions и проверь API.",
                "Обнови github actions и проверь api."
            ),
            "Обнови GitHub Actions и проверь API."
        );
        // Sentence starts stay with the model's boundary decision.
        assert_eq!(
            restore_mid_sentence_caps(
                "Привет. Rusty Filez обновляется.",
                "Привет. rusty filez обновляется."
            ),
            "Привет. rusty Filez обновляется."
        );
    }

    #[test]
    fn keeps_canonical_brand_spellings_from_the_model() {
        // ASR variants must not re-case a brand the model wrote correctly.
        assert_eq!(
            restore_mid_sentence_caps("У меня Iphone новый.", "У меня iPhone новый."),
            "У меня iPhone новый."
        );
        assert_eq!(
            restore_mid_sentence_caps("У меня IPHONE новый.", "У меня iPhone новый."),
            "У меня iPhone новый."
        );
        assert_eq!(
            restore_mid_sentence_caps("Открой Macos и Vllm.", "Открой macOS и vLLM."),
            "Открой macOS и vLLM."
        );
        assert_eq!(
            restore_mid_sentence_caps("Обнови Github.", "Обнови GitHub."),
            "Обнови GitHub."
        );
    }

    #[test]
    fn does_not_restore_ordinary_all_caps_words() {
        assert_eq!(
            restore_mid_sentence_caps("Я НЕ знаю, что сказать.", "Я не знаю, что сказать."),
            "Я не знаю, что сказать."
        );
        assert_eq!(
            restore_mid_sentence_caps("Это ВСЕ, что было.", "Это все, что было."),
            "Это все, что было."
        );
        // Short acronyms and digit-prefixed names still come back.
        assert_eq!(
            restore_mid_sentence_caps("Открой API и 1С.", "Открой api и 1с."),
            "Открой API и 1С."
        );
    }

    #[test]
    fn restores_lower_camel_and_digit_prefixed_names() {
        assert_eq!(
            restore_mid_sentence_caps("Купил iPhone новый.", "Купил iphone новый."),
            "Купил iPhone новый."
        );
        assert_eq!(
            restore_mid_sentence_caps("Зайди на eBay сегодня.", "Зайди на ebay сегодня."),
            "Зайди на eBay сегодня."
        );
        assert_eq!(
            restore_mid_sentence_caps("Проверь 1С и 3D.", "Проверь 1с и 3d."),
            "Проверь 1С и 3D."
        );
    }

    #[test]
    fn meaning_guard_catches_dropped_negation() {
        assert!(!preserves_meaning(
            "Не понял, у нас нет релиза.",
            "Понял у нас нет релиза."
        ));
        assert!(!preserves_meaning("Ну, нет, я не буду.", "Ну, я не буду."));
        assert!(!preserves_meaning(
            "Я не знаю, что происходит.",
            "Я знаю, что происходит."
        ));
        assert!(!preserves_meaning(
            "Ни одного письма не пришло.",
            "Одного письма не пришло."
        ));
        assert!(!preserves_meaning(
            "Нет, это не работает.",
            "Это не работает."
        ));
        assert!(preserves_meaning(
            "Не понял, у нас нет релиза.",
            "Не понял, у нас нет релиза."
        ));
        assert!(preserves_meaning(
            "Нет, это не работает.",
            "Нет, это не работает."
        ));
        // «X, нет?» at the end is a question tag, not a repair marker.
        assert!(!preserves_meaning("Ты придёшь, нет?", "Ты придёшь?"));
        assert!(preserves_meaning("Ты придёшь, нет?", "Ты придёшь, нет?"));
    }

    #[test]
    fn meaning_guard_allows_repairs_and_repeats() {
        // Self-correction: the marker «нет» after a comma is deleted on purpose.
        assert!(preserves_meaning(
            "Созвон в три, нет, в четыре.",
            "Созвон в четыре."
        ));
        assert!(preserves_meaning(
            "Проверь договор, то есть таблицу.",
            "Проверь таблицу."
        ));
        // A doubled sentence collapses to one copy with its negation intact.
        assert!(preserves_meaning(
            "Проверь, не закрыт ли парк. Проверь, не закрыт ли парк.",
            "Проверь, не закрыт ли парк."
        ));
        // Adjacent word repeats collapse first.
        assert!(preserves_meaning(
            "Проверь проверь, не закрыт ли парк.",
            "Проверь, не закрыт ли парк."
        ));
        // A doubled phrase without punctuation collapses before counting.
        assert!(preserves_meaning(
            "проверь не закрыт ли парк проверь не закрыт ли парк",
            "Проверь, не закрыт ли парк."
        ));
        // A repair block that repeats a content word may drop a negated
        // false start; without the repetition the negation stays protected.
        assert!(preserves_meaning(
            "Он не пришёл, то есть пришёл.",
            "Он пришёл."
        ));
        // A repair in the next sentence must not unprotect an earlier one.
        assert!(!preserves_meaning(
            "Он не пришёл. Позвони, то есть позвони маме.",
            "Он пришёл. Позвони маме."
        ));
        assert!(preserves_meaning("Не надо, то есть надо.", "Надо."));
        assert!(!preserves_meaning(
            "Он не пришёл, то есть ушёл.",
            "Он ушёл."
        ));
    }

    #[test]
    fn meaning_guard_keeps_to_est_connective() {
        assert!(!preserves_meaning(
            "Ну то есть на рабочем столе появляется уведомление.",
            "Есть на рабочем столе появляется уведомление."
        ));
        assert!(!preserves_meaning(
            "Ну, то есть на рабочем столе появляется уведомление.",
            "Есть на рабочем столе появляется уведомление."
        ));
        assert!(preserves_meaning(
            "Ну то есть на рабочем столе появляется уведомление.",
            "То есть на рабочем столе появляется уведомление."
        ));
    }

    #[test]
    fn collapses_exact_repeated_sentences() {
        assert_eq!(
            collapse_repeated_sentences(
                "Это не отчёт — это черновик. Это не отчёт — это черновик."
            ),
            "Это не отчёт — это черновик."
        );
        assert_eq!(
            collapse_repeated_sentences("Купи хлеб. Купи молоко."),
            "Купи хлеб. Купи молоко."
        );
        assert_eq!(
            collapse_repeated_sentences(
                "Это не отчёт — это черновик — это не отчёт — это черновик."
            ),
            "Это не отчёт — это черновик."
        );
        assert_eq!(
            collapse_repeated_sentences("и т.д. и т.п."),
            "и т.д. и т.п."
        );
    }
}
