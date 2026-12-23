//! Passive word learning: the rules that decide when a correction the user
//! keeps making should be applied automatically (#393).
//!
//! Mirrors Hex's `DictationFixes`: every seen pair counts, every time the user
//! keeps the heard words or fixes them differently the pair gains a
//! contradiction, and a fix is applied only when it was seen at least twice,
//! never contradicted, and is the only meaning for those heard words.

/// One learned pair with its evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    let meant_clean = meant.trim();
    if heard_key.is_empty() || meant_clean.is_empty() {
        return;
    }
    if words(&heard_key) > MAX_PAIR_WORDS || words(&meant_clean) > MAX_PAIR_WORDS {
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
/// seen at least twice, never contradicted, one unambiguous meaning.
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

#[cfg(test)]
mod tests {
    use super::{contradict, record, resolve, LearnedFix};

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
    fn a_case_only_change_is_not_a_correction() {
        let mut fixes = Vec::new();
        record(&mut fixes, "casinoz", "casinoz");
        assert!(fixes.is_empty(), "{fixes:?}");
        record(&mut fixes, "casinoz", "Casinoz");
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].meant, "Casinoz");
    }
}
