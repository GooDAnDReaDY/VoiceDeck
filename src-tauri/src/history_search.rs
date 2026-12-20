//! Ranked History search (#362): BM25 over normalized/stemmed text with
//! quoted-phrase matching, prefix and small-typo tolerance, phonetic fallback,
//! structured filters and deterministic tie-breaking.
use crate::history::HistoryEntry;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
const K1: f64 = 1.5;
const B: f64 = 0.75;

#[derive(Default, Debug, Clone)]
pub(crate) struct SearchQuery {
    pub terms: Vec<String>,
    pub phrases: Vec<Vec<String>>,
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub source: Option<String>,
    pub model: Option<String>,
    pub tag: Option<String>,
    pub favorite: Option<bool>,
    /// Some(true): raw_text only, Some(false): exclude raw_text.
    pub raw: Option<bool>,
}

#[derive(Clone)]
struct Token {
    stem: String,
    phone: Option<String>,
}

type Field = (Vec<String>, Vec<Token>, f64, usize);

#[derive(Clone)]
struct Doc {
    index: usize,
    fields: Arc<Vec<Field>>,
    len: f64,
}

fn is_cyrillic(c: char) -> bool {
    matches!(c as u32, 0x0400..=0x04FF)
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x2EFF
            | 0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}

fn tokenize_words(text: &str) -> Vec<String> {
    // CJK scripts do not put spaces between words; index each character as a
    // token so a short CJK query can still match inside a longer passage.
    let mut words = Vec::new();
    let mut current = String::new();
    let push_current = |current: &mut String, words: &mut Vec<String>| {
        if !current.is_empty() {
            words.push(std::mem::take(current));
        }
    };
    for ch in text.chars() {
        if ch.is_alphanumeric() && !is_cjk(ch) {
            current.extend(ch.to_lowercase());
        } else {
            push_current(&mut current, &mut words);
            if is_cjk(ch) {
                words.push(ch.to_lowercase().collect());
            }
        }
    }
    push_current(&mut current, &mut words);
    words
}

fn strip_suffix(word: &str, suffixes: &[&str], min_stem: usize) -> String {
    for suffix in suffixes {
        if let Some(stem) = word.strip_suffix(suffix) {
            if stem.chars().count() >= min_stem {
                return stem.to_string();
            }
        }
    }
    word.to_string()
}

fn stem(word: &str) -> String {
    if word.chars().all(|c| c.is_ascii_alphabetic()) {
        let mut w = word.to_string();
        if w.len() > 3 && w.ends_with("'s") {
            w.truncate(w.len() - 2);
        }
        return strip_suffix(
            &w,
            &[
                "ization", "ational", "fulness", "ness", "ments", "ment", "ing", "edly", "ions",
                "ion", "ies", "ied", "ed", "es", "ly", "s",
            ],
            3,
        );
    }
    if word.chars().any(is_cyrillic) {
        return strip_suffix(
            word,
            &[
                "иями",
                "ями",
                "ами",
                "ого",
                "его",
                "ому",
                "ему",
                "ыми",
                "ими",
                "аться",
                "яться",
                "иться",
                "еться",
                "ться",
                "тся",
                "ением",
                "ении",
                "ение",
                "ения",
                "ению",
                "остью",
                "ость",
                "ости",
                "ать",
                "ять",
                "ить",
                "еть",
                "уть",
                "ыть",
                "ая",
                "яя",
                "ое",
                "ее",
                "ые",
                "ие",
                "ый",
                "ий",
                "ой",
                "ей",
                "ом",
                "ем",
                "ам",
                "ям",
                "ах",
                "ях",
                "ов",
                "ев",
                "ия",
                "ии",
                "ию",
                "ью",
                "а",
                "я",
                "о",
                "е",
                "ы",
                "и",
                "у",
                "ю",
                "ь",
            ],
            3,
        );
    }
    word.to_string()
}

fn phone_digit(c: char) -> u8 {
    let c = c.to_ascii_lowercase();
    match c {
        'b' | 'f' | 'p' | 'v' => 1,
        'c' | 'g' | 'j' | 'k' | 'q' | 's' | 'x' | 'z' => 2,
        'd' | 't' => 3,
        'l' => 4,
        'm' | 'n' => 5,
        'r' => 6,
        'б' | 'п' | 'ф' | 'в' => 1,
        'г' | 'к' | 'х' | 'ж' | 'ш' | 'щ' | 'з' | 'с' | 'ц' | 'ч' => 2,
        'д' | 'т' => 3,
        'л' => 4,
        'м' | 'н' => 5,
        'р' => 6,
        _ => 0,
    }
}

fn phonetic_key(word: &str) -> Option<String> {
    let mut letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 4 {
        return None;
    }
    if !letters
        .iter()
        .all(|c| c.is_ascii_alphabetic() || is_cyrillic(*c))
    {
        return None;
    }
    let first = letters.remove(0);
    let mut out = first.to_string();
    let mut prev = phone_digit(first);
    for c in letters {
        let digit = phone_digit(c);
        if (1..=6).contains(&digit) {
            if digit != prev {
                out.push(char::from(b'0' + digit));
            }
            prev = digit;
        } else {
            prev = 0;
        }
        if out.chars().count() >= 4 {
            break;
        }
    }
    while out.chars().count() < 4 {
        out.push('0');
    }
    Some(out)
}

fn make_token(word: &str) -> Token {
    Token {
        stem: stem(word),
        phone: phonetic_key(word),
    }
}

fn fields_for(entry: &HistoryEntry, raw: Option<bool>) -> Vec<Field> {
    let mut fields: Vec<Field> = Vec::new();
    let include_raw = raw != Some(false);
    let include_text = raw != Some(true);
    let mut add = |text: &str, weight: f64| {
        if text.trim().is_empty() {
            return;
        }
        let raw_tokens = tokenize_words(text);
        let tokens: Vec<Token> = raw_tokens.iter().map(|word| make_token(word)).collect();
        let len = raw_tokens.len();
        fields.push((raw_tokens, tokens, weight, len));
    };
    if include_text {
        add(&entry.text, 1.0);
        if let Some(translation) = entry.translation.as_deref() {
            add(translation, 0.8);
        }
        for variant in &entry.variants {
            if !variant.is_active {
                add(&variant.text, 0.45);
            }
        }
    }
    if include_raw {
        if let Some(raw_text) = entry.raw_text.as_deref() {
            add(raw_text, 0.7);
        }
    }
    if raw != Some(true) {
        add(&entry.model, 0.45);
        if !entry.tags.is_empty() {
            add(&entry.tags.join(" "), 0.5);
        }
        if let Some(name) = entry.original_filename.as_deref() {
            add(name, 0.35);
        }
    }
    fields
}

type FieldsCacheKey = (String, u64, u8);

fn fields_cache() -> &'static Mutex<HashMap<FieldsCacheKey, Arc<Vec<Field>>>> {
    static CACHE: OnceLock<Mutex<HashMap<FieldsCacheKey, Arc<Vec<Field>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn fields_fingerprint(entry: &HistoryEntry, raw: Option<bool>) -> FieldsCacheKey {
    let mut hasher = DefaultHasher::new();
    entry.id.hash(&mut hasher);
    entry.text.hash(&mut hasher);
    entry.translation.hash(&mut hasher);
    entry.raw_text.hash(&mut hasher);
    entry.model.hash(&mut hasher);
    entry.tags.hash(&mut hasher);
    entry.original_filename.hash(&mut hasher);
    for variant in &entry.variants {
        variant.id.hash(&mut hasher);
        variant.text.hash(&mut hasher);
        variant.is_active.hash(&mut hasher);
    }
    (
        entry.id.clone(),
        hasher.finish(),
        match raw {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
    )
}

/// Tokenization/stemming is the expensive part of a query and repeats for the
/// same history entries while the user types. Cache prepared fields by entry
/// content hash with a bounded size.
fn cached_fields(entry: &HistoryEntry, raw: Option<bool>) -> Arc<Vec<Field>> {
    let key = fields_fingerprint(entry, raw);
    if let Ok(cache) = fields_cache().lock() {
        if let Some(found) = cache.get(&key) {
            return Arc::clone(found);
        }
    }
    let fields = Arc::new(fields_for(entry, raw));
    if let Ok(mut cache) = fields_cache().lock() {
        if cache.len() >= 12_000 {
            cache.clear();
        }
        cache.insert(key, Arc::clone(&fields));
    }
    fields
}

fn parse_ymd(value: &str) -> Option<(i64, u32, u32)> {
    let mut parts = value.split('-');
    let ys = parts.next()?;
    let ms = parts.next()?;
    let ds = parts.next()?;
    if ys.len() != 4 || ms.len() != 2 || ds.len() != 2 {
        return None;
    }
    let y: i64 = ys.parse().ok()?;
    let m: u32 = ms.parse().ok()?;
    let d: u32 = ds.parse().ok()?;
    if parts.next().is_some() || !(1970..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max_day = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=max_day).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_date_start(value: &str) -> Option<u64> {
    let (y, m, d) = parse_ymd(value)?;
    Some(days_from_civil(y, m, d).max(0) as u64 * 86_400)
}

fn parse_date_end(value: &str) -> Option<u64> {
    parse_date_start(value).map(|start| start.saturating_add(86_399))
}

fn parse_true_false(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_query(query: &str) -> SearchQuery {
    let mut out = SearchQuery::default();
    let mut token = String::new();
    let mut in_quote = false;
    let flush = |token: &mut String, quoted: bool, out: &mut SearchQuery| {
        let raw = token.trim().to_string();
        token.clear();
        if raw.is_empty() {
            return;
        }
        if quoted {
            let words = tokenize_words(&raw);
            if !words.is_empty() {
                out.phrases.push(words);
            }
            return;
        }
        let lower = raw.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("fromts:") {
            if let Ok(ts) = value.parse::<u64>() {
                out.from = Some(ts);
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("tots:") {
            if let Ok(ts) = value.parse::<u64>() {
                out.to = Some(ts);
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("from:") {
            if let Some(ts) = parse_date_start(value) {
                out.from = Some(ts);
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("to:") {
            if let Some(ts) = parse_date_end(value) {
                out.to = Some(ts);
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("source:") {
            if matches!(value, "mic" | "system" | "file" | "meeting" | "api") {
                out.source = Some(value.to_string());
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("tag:") {
            if !value.is_empty() {
                out.tag = Some(value.to_string());
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("model:") {
            let value = value.trim();
            if !value.is_empty() {
                out.model = Some(value.to_string());
                return;
            }
        }
        if let Some(value) = lower
            .strip_prefix("fav:")
            .or_else(|| lower.strip_prefix("favorite:"))
        {
            if let Some(flag) = parse_true_false(value) {
                out.favorite = Some(flag);
                return;
            }
        }
        if let Some(value) = lower.strip_prefix("raw:") {
            if let Some(flag) = parse_true_false(value) {
                out.raw = Some(flag);
                return;
            }
        }
        if lower == "raw" {
            out.raw = Some(true);
            return;
        }
        let words = tokenize_words(&raw);
        for word in words {
            out.terms.push(stem(&word));
        }
    };
    for ch in query.chars() {
        if in_quote {
            if ch == '"' {
                flush(&mut token, true, &mut out);
                in_quote = false;
            } else {
                token.push(ch);
            }
        } else if ch == '"' {
            flush(&mut token, false, &mut out);
            in_quote = true;
        } else if ch.is_whitespace() {
            flush(&mut token, false, &mut out);
        } else {
            token.push(ch);
        }
    }
    if in_quote {
        flush(&mut token, true, &mut out);
    } else {
        flush(&mut token, false, &mut out);
    }
    let mut seen = HashSet::new();
    out.terms.retain(|term| seen.insert(term.clone()));
    out
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

fn within_typos(query: &str, candidate: &str) -> bool {
    let qlen = char_len(query);
    let threshold = if qlen >= 9 {
        2
    } else if qlen >= 5 {
        1
    } else {
        0
    };
    if threshold == 0 {
        return false;
    }
    let a: Vec<char> = query.chars().collect();
    let b: Vec<char> = candidate.chars().collect();
    if a.len().abs_diff(b.len()) > threshold {
        return false;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > threshold {
            return false;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()] <= threshold
}

fn token_match(term: &str, term_phone: Option<&str>, raw: &str, token: &Token) -> f64 {
    if token.stem == term || raw == term {
        return 1.0;
    }
    if char_len(term) >= 3 && token.stem.starts_with(term) {
        return 0.7;
    }
    if within_typos(term, &token.stem) || within_typos(term, raw) {
        return 0.4;
    }
    if char_len(term) >= 4 {
        if let (Some(tp), Some(doc_phone)) = (term_phone, token.phone.as_deref()) {
            if tp == doc_phone {
                return 0.25;
            }
        }
    }
    0.0
}

fn contains_phrase(fields: &[Field], phrase: &[String]) -> bool {
    if phrase.is_empty() {
        return true;
    }
    fields.iter().any(|(raw, _, _, _)| {
        raw.windows(phrase.len())
            .any(|window| window.iter().zip(phrase).all(|(a, b)| a == b))
    })
}

fn matches_filters(entry: &HistoryEntry, query: &SearchQuery) -> bool {
    if let Some(from) = query.from {
        let ts = entry.created_at.parse::<u64>().unwrap_or(0);
        if ts < from {
            return false;
        }
    }
    if let Some(to) = query.to {
        let ts = entry.created_at.parse::<u64>().unwrap_or(0);
        if ts == 0 || ts > to {
            return false;
        }
    }
    if let Some(source) = query.source.as_deref() {
        if entry.source.to_ascii_lowercase() != source {
            return false;
        }
    }
    if let Some(model) = query.model.as_deref() {
        if !entry.model.to_ascii_lowercase().contains(model) {
            return false;
        }
    }
    if let Some(tag) = query.tag.as_deref() {
        if !entry
            .tags
            .iter()
            .any(|existing| existing.to_ascii_lowercase() == tag)
        {
            return false;
        }
    }
    if let Some(favorite) = query.favorite {
        if entry.favorite != favorite {
            return false;
        }
    }
    if query.raw == Some(true) && entry.raw_text.as_deref().unwrap_or("").trim().is_empty() {
        return false;
    }
    true
}

/// Rank entries against `query`. Every non-filter term and every quoted phrase
/// is required; ranking is BM25 with deterministic newest-first ties.
pub(crate) fn search_ranked(
    entries: &[HistoryEntry],
    query: &str,
    limit: usize,
) -> Vec<HistoryEntry> {
    let parsed = parse_query(query);
    let has_terms = !parsed.terms.is_empty();
    let has_phrases = !parsed.phrases.is_empty();
    let mut docs: Vec<Doc> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if !matches_filters(entry, &parsed) {
            continue;
        }
        let fields = cached_fields(entry, parsed.raw);
        if fields.is_empty() && (has_terms || has_phrases || parsed.raw == Some(true)) {
            continue;
        }
        if has_phrases && !parsed.phrases.iter().all(|p| contains_phrase(&fields, p)) {
            continue;
        }
        let len = fields.iter().map(|field| field.3).sum::<usize>().max(1) as f64;
        docs.push(Doc { index, fields, len });
    }
    if !has_terms {
        let mut rows: Vec<(usize, u64, &str)> = docs
            .iter()
            .map(|doc| {
                let entry = &entries[doc.index];
                (
                    doc.index,
                    entry.created_at.parse::<u64>().unwrap_or(0),
                    entry.id.as_str(),
                )
            })
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(a.2)));
        return rows
            .into_iter()
            .take(limit.min(500))
            .map(|(index, _, _)| entries[index].clone())
            .collect();
    }
    if docs.is_empty() {
        return Vec::new();
    }
    let term_phones: Vec<Option<String>> =
        parsed.terms.iter().map(|term| phonetic_key(term)).collect();
    let mut tfs: Vec<Vec<f64>> = Vec::with_capacity(docs.len());
    let mut df = vec![0usize; parsed.terms.len()];
    for doc in &docs {
        let mut doc_tfs = vec![0.0f64; parsed.terms.len()];
        for (ti, term) in parsed.terms.iter().enumerate() {
            let phone = term_phones[ti].as_deref();
            let mut total = 0.0;
            for (raw_tokens, tokens, weight, _) in doc.fields.iter() {
                for (raw, token) in raw_tokens.iter().zip(tokens) {
                    let matched = token_match(term, phone, raw, token);
                    if matched > 0.0 {
                        total += matched * weight;
                    }
                }
            }
            doc_tfs[ti] = total;
            if total > 0.0 {
                df[ti] += 1;
            }
        }
        tfs.push(doc_tfs);
    }
    let n = docs.len() as f64;
    let avgdl = (docs.iter().map(|doc| doc.len).sum::<f64>() / n).max(1.0);
    let mut scored: Vec<(usize, f64, u64, String)> = Vec::new();
    for (doc_pos, doc) in docs.iter().enumerate() {
        let tfs_for_doc = &tfs[doc_pos];
        if tfs_for_doc.iter().any(|tf| *tf <= 0.0) {
            continue;
        }
        let mut score = 0.0;
        for (ti, tf) in tfs_for_doc.iter().enumerate() {
            let dfi = df[ti] as f64;
            let idf = ((n - dfi + 0.5) / (dfi + 0.5) + 1.0).ln();
            let norm = tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * doc.len / avgdl));
            score += idf * norm;
        }
        let entry = &entries[doc.index];
        scored.push((
            doc.index,
            score,
            entry.created_at.parse::<u64>().unwrap_or(0),
            entry.id.clone(),
        ));
    }
    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.cmp(&a.3))
    });
    scored
        .into_iter()
        .take(limit.min(500))
        .map(|(index, _, _, _)| entries[index].clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[allow(clippy::too_many_arguments)]
    fn entry(
        id: &str,
        created: u64,
        text: &str,
        raw: Option<&str>,
        translation: Option<&str>,
        source: &str,
        model: &str,
        tags: &[&str],
        favorite: bool,
    ) -> HistoryEntry {
        serde_json::from_value(json!({
            "id": id,
            "created_at": created.to_string(),
            "duration_ms": 1000,
            "source": source,
            "model": model,
            "text": text,
            "translation": translation,
            "audio_file": format!("{id}.wav"),
            "favorite": favorite,
            "tags": tags,
            "raw_text": raw
        }))
        .expect("history entry")
    }

    #[test]
    fn bm25_prefers_relevant_documents_and_tolerates_typos() {
        let entries = vec![
            entry(
                "a",
                10,
                "kubernetes cluster deployment guide",
                None,
                None,
                "mic",
                "m1",
                &[],
                false,
            ),
            entry(
                "b",
                20,
                "cooking recipe for soup",
                None,
                None,
                "mic",
                "m1",
                &[],
                false,
            ),
            entry(
                "c",
                30,
                "kubernetis cluster deployment notes",
                None,
                None,
                "mic",
                "m1",
                &[],
                false,
            ),
        ];
        let rows = search_ranked(&entries, "kubernetes", 10);
        assert_eq!(rows[0].id, "a");
        assert!(rows.iter().any(|row| row.id == "c"));
        assert!(!rows.iter().any(|row| row.id == "b"));
        let typo = search_ranked(&entries, "kubernetis", 10);
        assert!(typo.iter().any(|row| row.id == "a"));
        assert!(typo.iter().any(|row| row.id == "c"));
    }

    #[test]
    fn inactive_variants_are_searchable() {
        let mut entry = entry(
            "v1",
            10,
            "active transcript words",
            None,
            None,
            "mic",
            "m",
            &[],
            false,
        );
        entry.variants = vec![
            crate::history::TranscriptVariant {
                id: "a".into(),
                model: "m".into(),
                model_id: None,
                language: None,
                workflow_id: None,
                text: "active transcript words".into(),
                raw_text: None,
                rtf: None,
                infer_ms: None,
                created_at: "10".into(),
                is_active: true,
            },
            crate::history::TranscriptVariant {
                id: "b".into(),
                model: "m2".into(),
                model_id: None,
                language: None,
                workflow_id: None,
                text: "unique variant phrase".into(),
                raw_text: None,
                rtf: None,
                infer_ms: None,
                created_at: "11".into(),
                is_active: false,
            },
        ];
        let rows = search_ranked(&[entry], "unique variant", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "v1");
    }

    #[test]
    fn quoted_phrase_requires_adjacent_words() {
        let entries = vec![
            entry(
                "a",
                10,
                "machine learning model",
                None,
                None,
                "mic",
                "m",
                &[],
                false,
            ),
            entry(
                "b",
                20,
                "machine with learning model",
                None,
                None,
                "mic",
                "m",
                &[],
                false,
            ),
        ];
        let rows = search_ranked(&entries, "\"machine learning\"", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "a");
    }

    #[test]
    fn structured_filters_and_raw_final_selection_work() {
        let entries = vec![
            entry(
                "a",
                100,
                "cleaned text",
                Some("raw words"),
                None,
                "mic",
                "whisper-large",
                &["office"],
                true,
            ),
            entry(
                "b",
                200,
                "other note",
                None,
                Some("translated"),
                "system",
                "gigaam",
                &[],
                false,
            ),
        ];
        assert_eq!(search_ranked(&entries, "source:system", 10)[0].id, "b");
        assert_eq!(
            search_ranked(&entries, "tag:office fav:true", 10)[0].id,
            "a"
        );
        assert_eq!(search_ranked(&entries, "model:giga", 10)[0].id, "b");
        assert_eq!(
            search_ranked(&entries, "from:1970-01-01 to:1970-01-01 raw:true", 10).len(),
            1
        );
        assert!(!search_ranked(&entries, "raw:true other", 10)
            .iter()
            .any(|e| e.id == "b"));
        assert!(!search_ranked(&entries, "raw:false words", 10)
            .iter()
            .any(|e| e.id == "a"));
        assert_eq!(
            search_ranked(&entries, "translated source:system", 10)[0].id,
            "b"
        );
    }

    #[test]
    fn stems_prefix_and_phonetic_fallback_match() {
        assert_eq!(stem("deployments"), stem("deployment"));
        assert_eq!(stem("доставками"), stem("доставка"));
        let entries = vec![
            entry(
                "a",
                10,
                "deployment pipeline",
                None,
                None,
                "mic",
                "m",
                &[],
                false,
            ),
            entry(
                "b",
                20,
                "robert signed the paper",
                None,
                None,
                "mic",
                "m",
                &[],
                false,
            ),
        ];
        assert_eq!(search_ranked(&entries, "deploy", 10)[0].id, "a");
        assert_eq!(phonetic_key("robert"), phonetic_key("rupert"));
        assert_eq!(search_ranked(&entries, "rupert", 10)[0].id, "b");
    }

    #[test]
    fn empty_query_returns_newest_first_and_is_deterministic() {
        let entries = vec![
            entry("a", 10, "first", None, None, "mic", "m", &[], false),
            entry("b", 30, "third", None, None, "mic", "m", &[], false),
            entry("c", 20, "second", None, None, "mic", "m", &[], false),
        ];
        let ids: Vec<_> = search_ranked(&entries, "", 10)
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
        let first = search_ranked(&entries, "third", 10);
        let second = search_ranked(&entries, "third", 10);
        assert_eq!(
            first.iter().map(|e| &e.id).collect::<Vec<_>>(),
            second.iter().map(|e| &e.id).collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use serde_json::json;

    fn entry(
        id: &str,
        created: u64,
        text: &str,
        raw: Option<&str>,
        source: &str,
        model: &str,
        tags: &[&str],
        favorite: bool,
    ) -> HistoryEntry {
        serde_json::from_value(json!({
            "id": id,
            "created_at": created.to_string(),
            "duration_ms": 1000,
            "source": source,
            "model": model,
            "text": text,
            "raw_text": raw,
            "audio_file": format!("{id}.wav"),
            "favorite": favorite,
            "tags": tags
        }))
        .expect("history entry")
    }

    fn ids(rows: Vec<HistoryEntry>) -> Vec<String> {
        rows.into_iter().map(|row| row.id).collect()
    }

    #[test]
    fn query_parser_handles_filters_phrases_and_invalid_dates() {
        let q = parse_query("from:2024-02-29 to:2024-03-01");
        assert_eq!(q.from, Some(days_from_civil(2024, 2, 29) as u64 * 86_400));
        assert_eq!(
            q.to,
            Some(days_from_civil(2024, 3, 1) as u64 * 86_400 + 86_399)
        );
        assert!(parse_ymd("2024-02-29").is_some());
        assert!(parse_ymd("2023-02-29").is_none());
        assert!(parse_ymd("2024-04-31").is_none());
        assert!(parse_ymd("2024-13-01").is_none());
        assert!(parse_ymd("2024-01-00").is_none());
        assert!(parse_ymd("2024-01-01-extra").is_none());
        assert!(parse_ymd("1969-12-31").is_none());
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        for invalid in ["from:2023-02-29", "to:2024-04-31", "from:2024-1-1"] {
            let q = parse_query(invalid);
            assert!(q.from.is_none(), "{invalid}");
            assert!(q.to.is_none(), "{invalid}");
        }
        let q = parse_query(
            "fromts:100 tots:200 source:api tag:Work model:Whisper fav:yes raw:on \"Exact Phrase\" deploy deploy",
        );
        assert_eq!(q.from, Some(100));
        assert_eq!(q.to, Some(200));
        assert_eq!(q.source.as_deref(), Some("api"));
        assert_eq!(q.tag.as_deref(), Some("work"));
        assert_eq!(q.model.as_deref(), Some("whisper"));
        assert_eq!(q.favorite, Some(true));
        assert_eq!(q.raw, Some(true));
        assert_eq!(
            q.phrases,
            vec![vec!["exact".to_string(), "phrase".to_string()]]
        );
        assert_eq!(q.terms, vec![stem("deploy")]);
        let q = parse_query("favorite:no raw:false raw");
        assert_eq!(q.favorite, Some(false));
        assert_eq!(q.raw, Some(true));
        let q = parse_query("\"unterminated phrase");
        assert_eq!(q.phrases.len(), 1);
        assert!(q.terms.is_empty());
    }

    #[test]
    fn cjk_and_punctuation_text_is_searchable() {
        let entries = vec![
            entry("zh", 10, "机器学习模型部署", None, "mic", "m", &[], false),
            entry(
                "ru",
                20,
                "Привет, мир! hello_world",
                None,
                "mic",
                "m",
                &[],
                false,
            ),
        ];
        assert_eq!(ids(search_ranked(&entries, "机器", 10)), vec!["zh"]);
        assert_eq!(ids(search_ranked(&entries, "学习模型", 10)), vec!["zh"]);
        assert_eq!(
            ids(search_ranked(&entries, "\"机器 学习\"", 10)),
            vec!["zh"]
        );
        assert_eq!(ids(search_ranked(&entries, "hello world", 10)), vec!["ru"]);
        assert_eq!(ids(search_ranked(&entries, "мир", 10)), vec!["ru"]);
        assert!(!search_ranked(&entries, "机器 部署 模型", 10).is_empty());
    }

    #[test]
    fn filters_are_inclusive_case_insensitive_and_raw_isolated() {
        let entries = vec![
            entry(
                "a",
                100,
                "visible text",
                Some("hidden raw"),
                "api",
                "Whisper-Large",
                &["Work"],
                false,
            ),
            entry("b", 200, "alpha beta", None, "mic", "gigaam", &[], true),
            entry(
                "c",
                300,
                "gamma delta",
                Some("secret raw"),
                "file",
                "gigaam",
                &[],
                false,
            ),
        ];
        assert_eq!(
            ids(search_ranked(&entries, "fromts:200 tots:200", 10)),
            vec!["b"]
        );
        assert_eq!(ids(search_ranked(&entries, "tots:150", 10)), vec!["a"]);
        assert_eq!(
            ids(search_ranked(&entries, "fromts:150 source:mic", 10)),
            vec!["b"]
        );
        assert_eq!(
            ids(search_ranked(&entries, "tag:work model:whisper", 10)),
            vec!["a"]
        );
        assert_eq!(ids(search_ranked(&entries, "fav:true", 10)), vec!["b"]);
        assert_eq!(ids(search_ranked(&entries, "raw:true", 10)), vec!["c", "a"]);
        assert_eq!(
            ids(search_ranked(&entries, "hidden raw:true", 10)),
            vec!["a"]
        );
        assert!(search_ranked(&entries, "visible raw:true", 10).is_empty());
        assert!(search_ranked(&entries, "hidden raw:false", 10).is_empty());
        assert_eq!(
            ids(search_ranked(&entries, "visible raw:false", 10)),
            vec!["a"]
        );
        assert!(search_ranked(&entries, "fromts:10 tots:500 source:unknown", 10).is_empty());
    }

    #[test]
    fn typo_prefix_and_phonetic_thresholds_are_bounded() {
        assert_eq!(phonetic_key("abc"), None);
        assert!(phonetic_key("robert").is_some());
        assert!(phonetic_key("роберт").is_some());
        assert!(!within_typos("cat", "cut"));
        assert!(within_typos("hello", "hallo"));
        assert!(!within_typos("hello", "hxxlo"));
        assert!(within_typos("abcdefghi", "abcdexxhi"));
        assert!(!within_typos("abcdefghi", "abcdefxyz"));
        let entries = vec![
            entry("short", 10, "cat cut", None, "mic", "m", &[], false),
            entry(
                "long",
                20,
                "deployment pipeline",
                None,
                "mic",
                "m",
                &[],
                false,
            ),
        ];
        assert_eq!(ids(search_ranked(&entries, "cat", 10)), vec!["short"]);
        assert!(search_ranked(&entries, "ca", 10).is_empty());
        assert_eq!(ids(search_ranked(&entries, "deploy", 10)), vec!["long"]);
        assert_eq!(ids(search_ranked(&entries, "deplyment", 10)), vec!["long"]);
    }

    #[test]
    fn cache_refreshes_after_edits_and_limits_hold() {
        let mut entries = vec![
            entry("a", 10, "alpha text", None, "mic", "m", &[], false),
            entry("b", 20, "beta text", None, "mic", "m", &[], false),
            entry("c", 30, "gamma text", None, "mic", "m", &[], false),
        ];
        assert_eq!(ids(search_ranked(&entries, "alpha", 10)), vec!["a"]);
        entries[0].text = "omega text".into();
        assert!(search_ranked(&entries, "alpha", 10).is_empty());
        assert_eq!(ids(search_ranked(&entries, "omega", 10)), vec!["a"]);
        assert_eq!(ids(search_ranked(&entries, "", 2)), vec!["c", "b"]);
        assert!(search_ranked(&entries, "", 0).is_empty());
        assert!(search_ranked(&entries, "nonexistent", 10).is_empty());
    }
}
