//! Passive word learning: the rules that decide when a correction the user
//! keeps making should be applied automatically (#393).
//!
//! Mirrors Hex's `DictationFixes`: every seen pair counts, every time the user
//! keeps the heard words or fixes them differently the pair gains a
//! contradiction, and a fix is applied only when it was seen at least twice,
//! never contradicted, and is the only meaning for those heard words.

/// One learned pair with its evidence.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LearnedFix {
    pub heard: String,
    pub meant: String,
    pub count: u32,
    pub contradictions: u32,
}

/// Pairs longer than this many words are not corrections but rewrites.
pub const MAX_PAIR_WORDS: usize = 3;
/// A pair must be seen this many times before it applies.
pub const MIN_COUNT: u32 = 2;
/// Upper bound on stored pairs; the weakest are evicted first.
pub const MAX_RECORDS: usize = 1000;

fn key(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            word.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '-')
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Fold one observed correction into the list. The latest spelling of the
/// meant side wins; contradictions are added separately.
pub fn record(fixes: &mut Vec<LearnedFix>, heard: &str, meant: &str) {
    let heard_key = key(heard);
    let meant_clean = meant
        .trim()
        .trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '-');
    if heard_key.is_empty() || meant_clean.is_empty() {
        return;
    }
    if words(&heard_key) > MAX_PAIR_WORDS || words(meant_clean) > MAX_PAIR_WORDS {
        return;
    }
    // A pure case change is not a correction unless the capital is the point.
    if heard_key == key(meant_clean) && !meant_clean.chars().any(char::is_uppercase) {
        return;
    }
    if let Some(existing) = fixes
        .iter_mut()
        .find(|fix| key(&fix.heard) == heard_key && key(&fix.meant) == key(meant_clean))
    {
        existing.meant = meant_clean.to_string();
        existing.count += 1;
    } else {
        fixes.push(LearnedFix {
            heard: heard_key,
            meant: meant_clean.to_string(),
            count: 1,
            contradictions: 0,
        });
    }
    if fixes.len() > MAX_RECORDS {
        let weakest = fixes
            .iter()
            .enumerate()
            .min_by_key(|(_, fix)| (fix.count, fix.contradictions))
            .map(|(index, _)| index);
        if let Some(index) = weakest {
            fixes.remove(index);
        }
    }
}

/// The user kept the heard words or fixed them another way: the pair that
/// would have applied gains a contradiction.
pub fn contradict(fixes: &mut [LearnedFix], heard: &str, kept_meant: &str) {
    let heard_key = key(heard);
    let kept_key = key(kept_meant);
    for fix in fixes.iter_mut() {
        if key(&fix.heard) == heard_key && key(&fix.meant) != kept_key {
            fix.contradictions += 1;
        }
    }
}

/// The rule to apply for this heard phrase, if the evidence is strong enough:
/// seen at least twice, never contradicted, one unambiguous meaning. The
/// runtime path uses the grouped [`resolved_rules`]; this is the reference
/// implementation the tests compare against.
#[cfg(test)]
pub fn resolve(fixes: &[LearnedFix], heard: &str) -> Option<String> {
    let heard_key = key(heard);
    if heard_key.is_empty() {
        return None;
    }
    let matching: Vec<&LearnedFix> = fixes
        .iter()
        .filter(|fix| key(&fix.heard) == heard_key)
        .collect();
    let first = matching.first()?;
    if first.count < MIN_COUNT || first.contradictions > 0 {
        return None;
    }
    let target = key(&first.meant);
    if matching.iter().any(|fix| key(&fix.meant) != target) {
        return None;
    }
    Some(first.meant.clone())
}

/// Longest text the comparison walks word by word; a longer rewrite is not a
/// correction the user made to our output.
const MAX_DIFF_WORDS: usize = 200;

/// One changed span: the words we inserted and the words that replaced them.
fn diff_spans(inserted: &str, field: &str) -> (Vec<(String, String)>, Vec<String>) {
    let left: Vec<&str> = inserted.split_whitespace().collect();
    let right: Vec<&str> = field.split_whitespace().collect();
    if left.len() > MAX_DIFF_WORDS || right.len() > MAX_DIFF_WORDS {
        return (Vec::new(), Vec::new());
    }
    let left_keys: Vec<String> = left.iter().map(|word| key(word)).collect();
    let right_keys: Vec<String> = right.iter().map(|word| key(word)).collect();
    // Classic LCS table; the texts are short and capped above.
    let mut table = vec![vec![0usize; right.len() + 1]; left.len() + 1];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            table[i][j] = if left_keys[i].is_empty() && left_keys[i] == right_keys[j] {
                // An empty key is punctuation only: treat as equal noise.
                1 + table[i + 1][j + 1]
            } else if left_keys[i] == right_keys[j] {
                1 + table[i + 1][j + 1]
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut changes: Vec<(String, String)> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let flush = |removed: &mut Vec<String>,
                 added: &mut Vec<String>,
                 changes: &mut Vec<(String, String)>| {
        if removed.is_empty() && added.is_empty() {
            return;
        }
        if !removed.is_empty()
            && !added.is_empty()
            && removed.len() <= MAX_PAIR_WORDS
            && added.len() <= MAX_PAIR_WORDS
        {
            changes.push((removed.join(" "), added.join(" ")));
        }
        removed.clear();
        added.clear();
    };
    let (mut i, mut j) = (0usize, 0usize);
    while i < left.len() && j < right.len() {
        if left_keys[i] == right_keys[j] {
            flush(&mut removed, &mut added, &mut changes);
            if !left_keys[i].is_empty() {
                kept.push(left[i].to_string());
            }
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            removed.push(left[i].to_string());
            i += 1;
        } else {
            added.push(right[j].to_string());
            j += 1;
        }
    }
    flush(&mut removed, &mut added, &mut changes);
    (changes, kept)
}

/// Learn from what the user changed after insertion: every replaced span
/// becomes evidence, and a candidate that the user left alone loses ground.
pub fn learn_from_edits(fixes: &mut Vec<LearnedFix>, inserted: &str, field: &str) {
    // An untouched insertion still matters: the words the user left alone are
    // evidence against the candidate pairs that would have changed them.
    let (changes, kept) = diff_spans(inserted, field);
    // A field that shares almost nothing with what we inserted is not the
    // field our text went into: the user cleared it, moved to another input
    // or the window now shows something else. Learning from that would poison
    // the dictionary.
    let inserted_words = inserted.split_whitespace().count();
    if inserted_words >= 2 && kept.len() * 2 < inserted_words {
        return;
    }
    if inserted_words == 1 && kept.is_empty() && field.split_whitespace().count() > 1 {
        return;
    }
    for (heard, meant) in changes {
        record(fixes, &heard, &meant);
    }
    let kept_keys: Vec<String> = kept.iter().map(|word| key(word)).collect();
    let candidates: Vec<String> = fixes
        .iter()
        .filter(|fix| fix.count < MIN_COUNT && kept_keys.contains(&key(&fix.heard)))
        .map(|fix| fix.heard.clone())
        .collect();
    for heard in candidates {
        contradict(fixes, &heard, &heard);
    }
}

/// Dictionary rules the evidence allows to apply, deduped by the heard side.
/// The rules use the same `искажение => Правильно` shape as the manual
/// dictionary, so one code path applies both.
pub fn resolved_rules(fixes: &[LearnedFix]) -> Vec<String> {
    struct Group {
        heard: String,
        meant: String,
        count: u32,
        contradictions: u32,
        ambiguous: bool,
    }
    let mut groups: Vec<Group> = Vec::new();
    for fix in fixes {
        let heard_key = key(&fix.heard);
        if heard_key.is_empty() {
            continue;
        }
        match groups.iter_mut().find(|group| group.heard == heard_key) {
            Some(group) => {
                group.count = group.count.max(fix.count);
                group.contradictions = group.contradictions.max(fix.contradictions);
                if key(&group.meant) != key(&fix.meant) {
                    group.ambiguous = true;
                }
            }
            None => groups.push(Group {
                heard: heard_key,
                meant: fix.meant.clone(),
                count: fix.count,
                contradictions: fix.contradictions,
                ambiguous: false,
            }),
        }
    }
    groups
        .into_iter()
        .filter(|group| group.count >= MIN_COUNT && group.contradictions == 0 && !group.ambiguous)
        .map(|group| format!("{} => {}", group.heard.trim(), group.meant.trim()))
        .collect()
}

/// What the Studio needs to show the passive-learning card.
#[derive(serde::Serialize)]
pub struct LearningStatus {
    pub enabled: bool,
    pub fixes: Vec<LearnedFix>,
}

/// Consent state and the pairs collected so far.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_learning_status(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<LearningStatus, String> {
    crate::require_studio(&window)?;
    let settings = crate::settings::load(&app);
    Ok(LearningStatus {
        enabled: settings.learn_from_corrections(),
        fixes: settings.learned_fixes.unwrap_or_default(),
    })
}

/// Passive learning is off by default: it reads the field the text was
/// pasted into, so the user has to switch it on deliberately.
#[tauri::command(rename_all = "snake_case")]
pub async fn set_learning_consent(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |settings| {
        settings.learn_from_corrections = Some(enabled);
    })?;
    if !enabled {
        // Switching the feature off drops whatever was waiting to be read.
        crate::corrections::forget();
    }
    use tauri::Emitter;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Forget every learned pair. Manual and voice rules are untouched.
#[tauri::command(rename_all = "snake_case")]
pub async fn clear_learned_fixes(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |settings| {
        settings.learned_fixes = None;
    })?;
    use tauri::Emitter;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{contradict, learn_from_edits, record, resolve, resolved_rules, LearnedFix};

    fn fix(heard: &str, meant: &str, count: u32, contradictions: u32) -> LearnedFix {
        LearnedFix {
            heard: heard.into(),
            meant: meant.into(),
            count,
            contradictions,
        }
    }

    #[test]
    fn a_pair_applies_only_after_being_seen_twice() {
        let mut fixes = Vec::new();
        record(&mut fixes, "казиноз", "Casinoz");
        assert_eq!(resolve(&fixes, "Казиноз"), None);
        record(&mut fixes, "Казиноз", "Casinoz");
        assert_eq!(resolve(&fixes, "казиноз").as_deref(), Some("Casinoz"));
    }

    #[test]
    fn a_contradiction_blocks_the_pair() {
        let mut fixes = vec![fix("казиноз", "Casinoz", 3, 0)];
        contradict(&mut fixes, "казиноз", "казино");
        assert_eq!(resolve(&fixes, "казиноз"), None);
    }

    #[test]
    fn an_ambiguous_heard_side_is_not_applied() {
        let fixes = vec![fix("мкд", "МКД", 2, 0), fix("мкд", "МКД-дом", 2, 0)];
        assert_eq!(resolve(&fixes, "мкд"), None);
    }

    #[test]
    fn a_corrected_word_becomes_a_pair_after_two_edits() {
        let mut fixes = Vec::new();
        learn_from_edits(&mut fixes, "купи казиноз сегодня", "купи Casinoz сегодня");
        assert_eq!(fixes.len(), 1, "{fixes:?}");
        assert_eq!(fixes[0].count, 1);
        assert_eq!(resolve(&fixes, "казиноз"), None);
        learn_from_edits(&mut fixes, "купи казиноз сегодня", "купи Casinoz сегодня");
        assert_eq!(resolve(&fixes, "казиноз").as_deref(), Some("Casinoz"));
    }

    #[test]
    fn an_untouched_insertion_learns_nothing() {
        let mut fixes = Vec::new();
        learn_from_edits(&mut fixes, "купи молоко.", "купи молоко.");
        assert!(fixes.is_empty(), "{fixes:?}");
    }

    #[test]
    fn grouped_rules_match_the_reference_resolution() {
        let cases: Vec<Vec<LearnedFix>> = vec![
            vec![fix("казиноз", "Casinoz", 2, 0)],
            vec![fix("казиноз", "Casinoz", 1, 0)],
            vec![
                fix("казиноз", "Casinoz", 2, 0),
                fix("казиноз", "Casinoz", 1, 0),
            ],
            vec![fix("мкд", "МКД", 2, 0), fix("мкд", "МКД-дом", 2, 0)],
            vec![fix("эмка", "МКА", 3, 1)],
            vec![fix("а", "A", 2, 0), fix("б", "B", 2, 0)],
        ];
        for case in cases {
            let mut expected: Vec<String> = Vec::new();
            for fix in &case {
                if expected.iter().any(|rule| rule.starts_with(&fix.heard)) {
                    continue;
                }
                if let Some(meant) = resolve(&case, &fix.heard) {
                    expected.push(format!("{} => {meant}", fix.heard.trim()));
                }
            }
            assert_eq!(resolved_rules(&case), expected, "{case:?}");
        }
    }

    #[test]
    fn the_correction_loses_the_sentence_punctuation() {
        let mut fixes = Vec::new();
        record(&mut fixes, "казиноз", "Casinoz.");
        record(&mut fixes, "казиноз", "Casinoz!");
        assert_eq!(fixes.len(), 1, "{fixes:?}");
        assert_eq!(fixes[0].meant, "Casinoz", "{fixes:?}");
        assert_eq!(resolve(&fixes, "казиноз").as_deref(), Some("Casinoz"));
    }

    #[test]
    fn a_field_with_other_text_is_not_a_correction() {
        let mut fixes = Vec::new();
        learn_from_edits(
            &mut fixes,
            "сегодня мы обсудим бюджет проекта",
            "совсем другой текст без совпадений",
        );
        assert!(fixes.is_empty(), "{fixes:?}");
    }

    #[test]
    fn a_long_rewrite_is_not_a_pair() {
        let mut fixes = Vec::new();
        learn_from_edits(
            &mut fixes,
            "первое второе третье четвёртое",
            "совсем другой текст здесь целиком",
        );
        assert!(fixes.is_empty(), "{fixes:?}");
    }

    #[test]
    fn keeping_a_candidate_word_counts_against_it() {
        let mut fixes = vec![fix("казиноз", "Casinoz", 1, 0)];
        learn_from_edits(&mut fixes, "купи казиноз", "купи казиноз");
        assert_eq!(fixes[0].contradictions, 1, "{fixes:?}");
        assert_eq!(resolve(&fixes, "казиноз"), None);
    }

    #[test]
    fn only_resolved_pairs_become_rules() {
        let fixes = vec![
            fix("казиноз", "Casinoz", 2, 0),
            fix("казиноз", "Casinoz", 1, 0),
            fix("мкд", "МКД", 1, 0),
            fix("эмка", "МКА", 2, 1),
        ];
        let rules = resolved_rules(&fixes);
        assert_eq!(rules, vec!["казиноз => Casinoz"], "{rules:?}");
    }

    #[test]
    fn an_ambiguous_heard_side_yields_no_rule() {
        let fixes = vec![fix("мкд", "МКД", 2, 0), fix("мкд", "МКД-дом", 2, 0)];
        assert!(resolved_rules(&fixes).is_empty());
    }

    #[test]
    fn a_case_only_change_is_not_a_correction() {
        let mut fixes = Vec::new();
        record(&mut fixes, "casinoz", "casinoz");
        assert!(fixes.is_empty(), "{fixes:?}");
        record(&mut fixes, "casinoz", "Casinoz");
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].meant, "Casinoz");
    }
}
