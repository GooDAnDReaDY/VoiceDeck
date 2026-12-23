//! Word wizard: turn the takes of the "learn a word by voice" flow into
//! dictionary rules (#393).
//!
//! The wizard records five takes around one word: the word alone twice and
//! three carrier phrases. Each take is recognised by the normal ASR path; the
//! words the recogniser produced instead of the target are the variants the
//! user may confirm as `искажение => Правильное` rules.

/// One recorded take: what the user was asked to say and what the recogniser
/// heard.
pub struct Take {
    pub expected: String,
    pub recognized: String,
}

/// Normalise a phrase for comparison: lowercase, letters and digits only
/// (hyphens kept), single spaces.
pub fn normalize_phrase(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for raw in text.split_whitespace() {
        let word: String = raw
            .chars()
            .filter(|ch| ch.is_alphanumeric() || *ch == '-')
            .flat_map(char::to_lowercase)
            .collect();
        let word = word.trim_matches('-').to_string();
        if !word.is_empty() {
            words.push(word);
        }
    }
    words.join(" ")
}

/// Words the recogniser produced that were not in the expected phrase.
fn stray_words(expected: &str, recognized: &str) -> Vec<String> {
    let mut pool: Vec<String> = expected.split_whitespace().map(str::to_string).collect();
    let mut stray = Vec::new();
    for word in recognized.split_whitespace() {
        if let Some(index) = pool.iter().position(|known| known == word) {
            pool.remove(index);
        } else {
            stray.push(word.to_string());
        }
    }
    stray
}

/// Build the rules the user can confirm. A take that recognised the target
/// adds nothing; the strays of the other takes become one rule each, deduped
/// case-insensitively, in the order they were heard.
pub fn suggest_rules(target: &str, takes: &[Take]) -> Vec<String> {
    let target_clean = target.trim();
    let target_norm = normalize_phrase(target_clean);
    if target_norm.is_empty() {
        return Vec::new();
    }
    let mut rules: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for take in takes {
        let expected_norm = normalize_phrase(&take.expected);
        let recognized_norm = normalize_phrase(&take.recognized);
        if recognized_norm.is_empty() {
            continue;
        }
        // The whole take matched the target: the word was recognised correctly.
        if recognized_norm == expected_norm || recognized_norm == target_norm {
            continue;
        }
        let stray = stray_words(&expected_norm, &recognized_norm);
        // Drop one-letter crumbs and the target itself.
        let stray: Vec<String> = stray
            .into_iter()
            .filter(|word| word.chars().count() > 1 && word != &target_norm)
            .collect();
        if stray.is_empty() || stray.join(" ") == target_norm {
            continue;
        }
        let heard = stray.join(" ");
        if seen
            .iter()
            .any(|known| known.to_lowercase() == heard.to_lowercase())
        {
            continue;
        }
        seen.push(heard.clone());
        rules.push(format!("{heard} => {target_clean}"));
    }
    rules
}

/// The take currently being recorded, if any. One at a time: a take owns the
/// microphone until it is stopped or cancelled.
static ACTIVE_TAKE: std::sync::Mutex<Option<crate::mic_take::MicTake>> =
    std::sync::Mutex::new(None);

/// Start recording one wizard take to a temp WAV. The wizard calls this
/// before each prompt and `wizard_record_stop` after it.
#[tauri::command(rename_all = "snake_case")]
pub async fn wizard_record_start(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut slot = ACTIVE_TAKE
            .lock()
            .map_err(|_| "wizard recording state is poisoned".to_string())?;
        if slot.is_some() {
            return Err("a take is already being recorded".into());
        }
        *slot = Some(crate::mic_take::start(&handle)?);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stop the take, write its WAV and return the path. The file lives in the
/// app temp directory and is removed once it has been transcribed.
#[tauri::command(rename_all = "snake_case")]
pub async fn wizard_record_stop() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let take = ACTIVE_TAKE
            .lock()
            .map_err(|_| "wizard recording state is poisoned".to_string())?
            .take()
            .ok_or_else(|| "no take is being recorded".to_string())?;
        take.finish().map(|path| path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Abandon the take and delete its file (the user closed the wizard or asked
/// to start over).
#[tauri::command(rename_all = "snake_case")]
pub async fn wizard_record_cancel() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let take = ACTIVE_TAKE
            .lock()
            .map_err(|_| "wizard recording state is poisoned".to_string())?
            .take();
        if let Some(take) = take {
            take.cancel();
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// One take as the wizard sends it back: what we asked the user to say and
/// what the recogniser heard.
#[derive(serde::Deserialize)]
pub struct WizardTake {
    pub expected: String,
    pub recognized: String,
}

const MAX_TAKES: usize = 12;
const MAX_TAKE_TEXT: usize = 200;

/// Turn the recognised takes into candidate rules. Nothing is saved here:
/// the user confirms first and `wizard_apply_rules` stores the accepted ones.
#[tauri::command(rename_all = "snake_case")]
pub async fn wizard_suggest_rules(
    window: tauri::Window,
    target: String,
    takes: Vec<WizardTake>,
) -> Result<Vec<String>, String> {
    crate::require_studio(&window)?;
    let target = target.trim().to_string();
    if target.is_empty() || target.chars().count() > MAX_TAKE_TEXT {
        return Err("the word must be 1 to 200 characters".into());
    }
    if takes.len() > MAX_TAKES {
        return Err(format!("a wizard run takes at most {MAX_TAKES} takes"));
    }
    for take in &takes {
        if take.expected.chars().count() > MAX_TAKE_TEXT
            || take.recognized.chars().count() > MAX_TAKE_TEXT
        {
            return Err("a take is longer than 200 characters".into());
        }
    }
    let takes: Vec<Take> = takes
        .into_iter()
        .map(|take| Take {
            expected: take.expected,
            recognized: take.recognized,
        })
        .collect();
    Ok(suggest_rules(&target, &takes))
}

/// Provenance of every stored rule, keyed by rule text, so the UI can show
/// where a rule came from (manual, voice wizard, passive learning).
#[tauri::command(rename_all = "snake_case")]
pub async fn get_word_meta(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<std::collections::BTreeMap<String, crate::settings::WordMeta>, String> {
    crate::require_studio(&window)?;
    Ok(crate::settings::load(&app)
        .custom_word_meta
        .unwrap_or_default())
}

/// Save the rules the user confirmed; they are marked as voice-sourced.
#[tauri::command(rename_all = "snake_case")]
pub async fn wizard_apply_rules(
    app: tauri::AppHandle,
    window: tauri::Window,
    rules: Vec<String>,
) -> Result<usize, String> {
    crate::require_studio(&window)?;
    if rules.is_empty() {
        return Ok(0);
    }
    if rules.len() > MAX_TAKES {
        return Err(format!("at most {MAX_TAKES} rules per run"));
    }
    let mut changed = 0;
    crate::settings::update(&app, |settings| {
        changed = settings.add_voice_rules(&rules);
    })?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::{normalize_phrase, suggest_rules, Take};

    fn take(expected: &str, recognized: &str) -> Take {
        Take {
            expected: expected.to_string(),
            recognized: recognized.to_string(),
        }
    }

    #[test]
    fn a_correct_take_adds_nothing() {
        let rules = suggest_rules(
            "Casinoz",
            &[take("запиши слово casinoz", "Запиши слово Casinoz.")],
        );
        assert!(rules.is_empty(), "{rules:?}");
    }

    #[test]
    fn a_misheard_word_becomes_a_rule() {
        let rules = suggest_rules(
            "Casinoz",
            &[
                take("casinoz", "Казиноз."),
                take("это casinoz", "Это Казинос."),
                take("запиши слово casinoz", "Запиши слово Casinoz."),
            ],
        );
        assert_eq!(rules, vec!["казиноз => Casinoz", "казинос => Casinoz"]);
    }

    #[test]
    fn duplicates_collapse_ignoring_case_and_punctuation() {
        let rules = suggest_rules(
            "МКД",
            &[take("мкд", "Эм-Кэ-Дэ"), take("это мкд", "это эм-кэ-дэ!")],
        );
        assert_eq!(rules.len(), 1, "{rules:?}");
        assert!(rules[0].ends_with("=> МКД"));
    }

    #[test]
    fn normalization_keeps_hyphens_and_digits() {
        assert_eq!(normalize_phrase("  Итог: 3-й  Пункт! "), "итог 3-й пункт");
    }
}
