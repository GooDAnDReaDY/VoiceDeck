//! Curated term sets (#456): ready-made word lists a user adds to custom
//! words with one click. A catalog in code, shipped with the app and updated
//! with releases; the frontend toggles a set by adding or removing its words.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct TermSetInfo {
    pub id: &'static str,
    pub words: Vec<String>,
}

struct TermSet {
    id: &'static str,
    words: &'static [&'static str],
}

const SETS: &[TermSet] = &[
    TermSet {
        id: "it_ru",
        words: &[
            "коммит",
            "пуш",
            "пул-реквест",
            "мерж",
            "ребейз",
            "черри-пик",
            "репозиторий",
            "деплой",
            "бэкенд",
            "фронтенд",
            "фулстек",
            "рефакторинг",
            "релиз",
            "хотфикс",
            "багфикс",
            "тикет",
            "фича",
            "ревью",
            "билд",
            "апдейт",
            "скрипт",
            "конфиг",
            "кэш",
            "роутер",
            "эндпоинт",
            "воркер",
            "линтер",
            "миграция",
            "дебаг",
            "брейкпоинт",
            "токен",
            "дашборд",
            "виджет",
            "скриншот",
            "вайб-кодинг",
            "вайбкодинг",
            "кодинг",
            "логи",
            "бэклог",
            "спринт",
            "стендап",
            "макет",
            "прототип",
            "лендинг",
        ],
    },
    TermSet {
        id: "tech_en",
        words: &[
            "GitHub",
            "GitLab",
            "GitHub Actions",
            "Docker",
            "Kubernetes",
            "Ollama",
            "Grok",
            "PyTorch",
            "TensorFlow",
            "TypeScript",
            "JavaScript",
            "PostgreSQL",
            "SQLite",
            "Nginx",
            "Redis",
            "Kafka",
            "WebSocket",
            "GraphQL",
            "Next.js",
            "Node.js",
            "React",
            "Tauri",
            "WebView2",
            "Vulkan",
            "CUDA",
            "Linux",
            "Windows",
            "macOS",
            "Android",
            "Telegram",
            "Discord",
            "YouTube",
            "VS Code",
            "JetBrains",
            "ChatGPT",
            "OpenAI",
            "Anthropic",
            "Claude",
            "Gemini",
            "DeepSeek",
            "Qwen",
            "Whisper",
            "GigaAM",
            "Hugging Face",
            "Bitbucket",
            "Jira",
            "Notion",
            "Figma",
            "Vercel",
            "Cloudflare",
            "ffmpeg",
            "systemd",
            "Ubuntu",
            "Debian",
            "Arch Linux",
            "Chrome",
            "Firefox",
            "Safari",
            "vibe-coding",
        ],
    },
];

/// Collapse whitespace and drop entries that cannot be a custom word:
/// empty, containing replacement syntax (`=>`), control characters or
/// anything over 64 characters.
fn normalize_word(word: &str) -> Option<String> {
    let collapsed = word.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty()
        || collapsed.chars().count() > 64
        || collapsed.chars().any(|c| c.is_control())
        || collapsed.contains("=>")
    {
        return None;
    }
    Some(collapsed)
}

/// The curated sets with normalized words, duplicates removed
/// case-insensitively inside a set and across sets.
pub fn normalized_sets() -> Vec<TermSetInfo> {
    let mut seen: Vec<String> = Vec::new();
    let mut sets = Vec::with_capacity(SETS.len());
    for set in SETS {
        let mut words = Vec::new();
        for raw in set.words {
            let Some(word) = normalize_word(raw) else {
                continue;
            };
            let key = word.to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            words.push(word);
        }
        sets.push(TermSetInfo { id: set.id, words });
    }
    sets
}

#[tauri::command]
pub fn get_term_sets() -> Vec<TermSetInfo> {
    normalized_sets()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_word_trims_collapses_and_rejects_bad_entries() {
        assert_eq!(
            normalize_word("  pull   request "),
            Some("pull request".into())
        );
        assert_eq!(normalize_word("   "), None);
        assert_eq!(normalize_word("a=>b"), None);
        assert_eq!(normalize_word("bad\u{0007}word"), None);
        assert_eq!(normalize_word(&"x".repeat(65)), None);
    }

    #[test]
    fn curated_sets_are_clean_and_do_not_overlap() {
        let sets = normalized_sets();
        assert!(!sets.is_empty());
        let mut ids: Vec<&str> = Vec::new();
        let mut all: Vec<String> = Vec::new();
        for set in &sets {
            assert!(!set.id.is_empty(), "empty set id");
            assert!(!ids.contains(&set.id), "duplicate set id {}", set.id);
            ids.push(set.id);
            assert!(!set.words.is_empty(), "set {} is empty", set.id);
            for word in &set.words {
                assert_eq!(*word, word.trim(), "untrimmed word in {}", set.id);
                assert!(!word.contains("  "), "double space in {}", set.id);
                assert!(!word.contains("=>"), "replacement syntax in {}", set.id);
                assert!(!word.chars().any(char::is_control));
                let key = word.to_lowercase();
                assert!(
                    !all.contains(&key),
                    "word '{word}' repeats in set {}",
                    set.id
                );
                all.push(key);
            }
        }
        assert!(sets.iter().any(|s| s.id == "it_ru"));
        assert!(sets.iter().any(|s| s.id == "tech_en"));
        assert!(sets.iter().any(|s| s.words.iter().any(|w| w == "Ollama")));
        assert!(sets.iter().any(|s| s.words.iter().any(|w| w == "коммит")));
    }

    #[test]
    fn command_returns_the_same_normalized_catalog() {
        assert_eq!(get_term_sets(), normalized_sets());
    }
}
