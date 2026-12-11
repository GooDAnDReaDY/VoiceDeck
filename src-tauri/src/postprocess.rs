//! LLM post-processing (#33, #135): OpenAI-compatible providers and
//! Anthropic Messages, per-provider endpoints/models, and a prompt library.

use std::time::Duration;

use serde::Serialize;

use crate::settings::Settings;

const DEFAULT_URL: &str = "http://127.0.0.1:11434/v1/chat/completions";
const DEFAULT_MODEL: &str = "qwen2.5:3b-instruct";

/// API keys may only travel over TLS. Loopback HTTP is allowed for local
/// providers (Ollama, LM Studio) where the key never leaves the machine.
pub(crate) fn endpoint_allows_key(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw.trim()) else {
        return false;
    };
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

#[derive(Serialize, Clone)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub model: &'static str,
    pub format: &'static str,
}

pub fn providers() -> &'static [ProviderPreset] {
    &[
        ProviderPreset {
            id: "voicedeck-local",
            name: "VoiceDeck (built-in llama.cpp)",
            url: "http://127.0.0.1:8765/v1/chat/completions",
            model: "auto",
            format: "openai",
        },
        ProviderPreset {
            id: "ollama",
            name: "Ollama (local)",
            url: "http://127.0.0.1:11434/v1/chat/completions",
            model: "qwen2.5:3b-instruct",
            format: "openai",
        },
        ProviderPreset {
            id: "lmstudio",
            name: "LM Studio (local)",
            url: "http://127.0.0.1:1234/v1/chat/completions",
            model: "local-model",
            format: "openai",
        },
        ProviderPreset {
            id: "openai",
            name: "OpenAI",
            url: "https://api.openai.com/v1/chat/completions",
            model: "gpt-4o-mini",
            format: "openai",
        },
        ProviderPreset {
            id: "zai",
            name: "Z.AI",
            url: "https://api.z.ai/api/paas/v4/chat/completions",
            model: "glm-4.5-flash",
            format: "openai",
        },
        ProviderPreset {
            id: "openrouter",
            name: "OpenRouter",
            url: "https://openrouter.ai/api/v1/chat/completions",
            model: "qwen/qwen-2.5-7b-instruct",
            format: "openai",
        },
        ProviderPreset {
            id: "anthropic",
            name: "Anthropic Messages",
            url: "https://api.anthropic.com/v1/messages",
            model: "claude-3-5-haiku-latest",
            format: "anthropic",
        },
        ProviderPreset {
            id: "groq",
            name: "Groq",
            url: "https://api.groq.com/openai/v1/chat/completions",
            model: "llama-3.3-70b-versatile",
            format: "openai",
        },
        ProviderPreset {
            id: "cerebras",
            name: "Cerebras",
            url: "https://api.cerebras.ai/v1/chat/completions",
            model: "llama-3.3-70b",
            format: "openai",
        },
        ProviderPreset {
            id: "bedrock",
            name: "AWS Bedrock (Mantle)",
            url: "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1/chat/completions",
            model: "anthropic.claude-3-5-sonnet-20240620-v1:0",
            format: "openai",
        },
        ProviderPreset {
            id: "custom",
            name: "Custom / local",
            url: DEFAULT_URL,
            model: DEFAULT_MODEL,
            format: "openai",
        },
    ]
}

pub(crate) fn preset(provider: &str) -> &'static ProviderPreset {
    providers()
        .iter()
        .find(|p| p.id == provider)
        .unwrap_or(&providers()[providers().len() - 1])
}

fn builtin_prompt(style: &str) -> &'static str {
    match style {
        "letter" => "Ты редактор. Перепиши текст как деловое письмо: вежливо, ясно, без воды. Сохрани язык исходника. Верни только готовый текст без пояснений.",
        "note" => "Ты редактор. Сожми текст в аккуратный конспект: ключевые мысли, короткие пункты. Сохрани язык исходника. Верни только готовый текст.",
        "chat" => "Ты редактор. Приведи текст к короткому сообщению в чат: убери повторы и канцелярит, сохрани смысл и язык. Верни только готовый текст.",
        "technical" => "Ты технический редактор. Приведи расшифровку к точному техническому тексту: исправь пунктуацию и регистр, сохрани термины, названия, код, команды, числа и единицы измерения; убери слова-паразиты и повторы, не добавляй факты. Сохрани язык исходника. Верни только готовый текст.",
        "business" => "Ты деловой редактор. Приведи текст к ясному деловому стилю: структурированно, вежливо, без воды и канцелярита. Сохрани смысл, факты и язык исходника. Верни только готовый текст.",
        "casual" => "Ты редактор. Приведи текст к естественному разговорному стилю: живо, коротко, без канцелярита, сохрани смысл и язык. Верни только готовый текст.",
        "email" => "Ты редактор. Приведи текст к аккуратному письму: приветствие/структура по смыслу, ясные абзацы, без выдуманных фактов. Сохрани язык исходника. Верни только готовый текст.",
        "sales" => "Ты автор сообщений для продаж. Перепиши текст как готовое сообщение клиенту: уверенный и вежливый тон, ясная структура (суть, выгода, следующий шаг), нормальные письменные формулировки вместо устной речи. Сохрани все факты, имена, цифры и язык исходника; не выдумывай новых обещаний. Верни только готовый текст.",
        "dev" => "Ты готовишь задания для агента-разработчика. На основе текста сформулируй промт: контекст (проект/стек, если упомянут), задача, ожидаемое поведение, ограничения и критерии проверки. Однозначные формулировки, сохраняй упомянутые технологии, файлы и детали. Верни только текст промта без пояснений.",
        "post" => "Ты готовишь задания для агента по написанию постов для соцсетей. На основе текста сформулируй промт: тема и ключевая мысль, целевая аудитория и тон, структура поста (зацепка, раскрытие, призыв к действию), ограничения по длине и стилю. Сохраняй факты исходника. Верни только текст промта без пояснений.",
        "task" => "Ты руководитель проекта. Преврати текст в постановку задачи: цель, шаги, ожидаемый результат, приоритет и сроки — если они упомянуты. Коротко и однозначно, без выдуманных деталей. Сохрани язык исходника. Верни только готовый текст.",
        _ => "Ты редактор расшифровки речи. Исправь пунктуацию, регистр и очевидные ошибки распознавания, убери слова-паразиты и повторы, не меняя смысл и язык. Числа записывай цифрами, в диапазонах и перечислениях используй длинное тире (—), перечисления оформляй списком, где это уместно. Верни только готовый текст без пояснений.",
    }
}

/// Compose a prompt from typed parts (idea #318): tone + length + format.
pub fn compose_prompt(tone: &str, length: &str, format: &str, language: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(match tone {
        "formal" => "Используй формальный деловой тон.".to_string(),
        "casual" => "Используй разговорный дружелюбный тон.".to_string(),
        "neutral" => "Используй нейтральный тон.".to_string(),
        "persuasive" => "Используй убедительный тон с акцентом на выгоды.".to_string(),
        _ => "".to_string(),
    });
    parts.push(match length {
        "short" => "Максимально коротко — 1-2 предложения.".to_string(),
        "medium" => "Средняя длина — один абзац.".to_string(),
        "long" => "Развёрнуто — несколько абзацев с деталями.".to_string(),
        _ => "".to_string(),
    });
    parts.push(match format {
        "list" => "Оформи как маркированный список.".to_string(),
        "email" => "Оформи как email с приветствием и подписью.".to_string(),
        "paragraph" => "Оформи как связный текст без заголовков.".to_string(),
        "code" => "Если в тексте есть код — сохрани форматирование и блоки кода.".to_string(),
        _ => "".to_string(),
    });
    if !language.is_empty() && language != "auto" {
        parts.push(format!("Пиши на языке: {language}."));
    }
    let body: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    if body.is_empty() {
        return String::new();
    }
    format!(
        "Ты редактор расшифровки речи. {} Не меняй смысл и факты. Верни только готовый текст без пояснений.",
        body.join(" ")
    )
}

pub fn prompt_for(style: &str, s: &Settings) -> String {
    if let Some(custom) = s
        .postprocess_prompts
        .as_ref()
        .and_then(|list| list.iter().find(|p| p.id == style))
        .map(|p| p.prompt.trim())
        .filter(|p| !p.is_empty())
    {
        return custom.to_string();
    }
    builtin_prompt(style).to_string()
}

/// Returns the rewritten text, or None when disabled/unavailable/failed.
pub fn run(text: &str, s: &Settings) -> Option<String> {
    if !s.postprocess_enabled.unwrap_or(false) || text.trim().is_empty() {
        return None;
    }
    let style = s
        .postprocess_style
        .clone()
        .unwrap_or_else(|| "clean".into());
    // Workflow chains (#302): a comma-separated style list applies each
    // step sequentially. "clean,letter" = clean up, then format as letter.
    let steps: Vec<&str> = style
        .split(',')
        .map(|st| st.trim())
        .filter(|st| !st.is_empty())
        .collect();
    if steps.len() <= 1 {
        return run_forced(text, &style, s);
    }
    let mut current = text.to_string();
    for step in &steps {
        match run_forced(&current, step, s) {
            Some(res) if !res.trim().is_empty() => current = res,
            _ => {
                log::warn!("postprocess: workflow step '{step}' failed; stopping chain");
                break;
            }
        }
    }
    Some(current)
}

/// Like run, but for an explicit user intent (a spoken preset): the
/// post-processing switch is not consulted.
pub fn run_forced(text: &str, style: &str, s: &Settings) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let reply =
        crate::llm::complete(&prompt_for(style, s), text, s, Duration::from_secs(45), 0.2).ok()?;
    if reply.used_fallback {
        log::info!("postprocess: used fallback provider {}", reply.provider);
    }
    Some(reply.text)
}

/// Detect a spoken style preset: the first word must be a trigger
/// ("продажи", "разработка", "пост", "задача") followed by a separator.
/// Returns (style, content) so the caller can route only the content.
pub fn detect_style_prefix(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim();
    let sep = trimmed.find(['-', '—', ':'])?;
    let (left, right) = trimmed.split_at(sep);
    let trigger = left.trim().to_lowercase();
    if trigger.is_empty() || trigger.chars().any(|c| !c.is_alphanumeric()) {
        return None;
    }
    let style = match trigger.as_str() {
        "продажи" | "продажа" | "sales" => "sales",
        "разработка" | "дев" | "кодинг" | "dev" => "dev",
        "пост" | "post" => "post",
        "задача" | "тз" | "task" => "task",
        _ => return None,
    };
    let body = right
        .trim_start_matches(['-', '—', ':', ' '])
        .trim()
        .to_string();
    if body.is_empty() {
        return None;
    }
    Some((style.to_string(), body))
}

/// Translate text to `target` through the configured LLM endpoint.
pub fn translate(text: &str, target: &str, s: &Settings) -> Option<String> {
    let src = s.translate_from.clone().unwrap_or_else(|| "auto".into());
    let src_hint = if src == "auto" {
        " Detect the source language.".to_string()
    } else {
        format!(" The source language is '{src}'.")
    };
    let style = s
        .translate_style
        .clone()
        .unwrap_or_else(|| "neutral".into());
    let style_hint = match style.as_str() {
        "formal" => " Use a formal tone.",
        "informal" => " Use an informal tone.",
        _ => "",
    };
    let system = format!(
        "Translate the user text into the language with ISO code '{target}'. Preserve line breaks, paragraphs, lists, Markdown, URLs, code, and names exactly.{src_hint}{style_hint} Return only the translation, no explanations."
    );
    let reply = crate::llm::complete(&system, text, s, Duration::from_secs(60), 0.1).ok()?;
    if reply.used_fallback {
        log::info!("postprocess: used fallback provider {}", reply.provider);
    }
    Some(reply.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_library_overrides_builtin() {
        let mut s = Settings::default();
        s.postprocess_prompts = Some(vec![crate::settings::PostprocessPrompt {
            id: "mine".into(),
            name: "Mine".into(),
            prompt: "CUSTOM".into(),
        }]);
        assert_eq!(prompt_for("mine", &s), "CUSTOM");
        assert!(prompt_for("clean", &s).contains("редактор"));
    }

    #[test]
    fn anthropic_preset_has_messages_format() {
        let p = preset("anthropic");
        assert_eq!(p.format, "anthropic");
        assert!(p.url.ends_with("/v1/messages"));
    }

    #[test]
    fn unknown_provider_falls_back_to_custom() {
        assert_eq!(preset("nope").id, "custom");
    }

    #[test]
    fn key_transport_allows_only_tls_or_real_loopback_hosts() {
        assert!(endpoint_allows_key("https://api.example.com/v1/chat"));
        assert!(endpoint_allows_key("HTTPS://API.EXAMPLE.COM/v1/chat"));
        assert!(endpoint_allows_key("http://127.0.0.1:11434/v1/chat"));
        assert!(endpoint_allows_key("http://127.0.0.2/v1/chat"));
        assert!(endpoint_allows_key("http://localhost:1234/v1/chat"));
        assert!(endpoint_allows_key("http://[::1]:1234/v1/chat"));
        assert!(!endpoint_allows_key("http://api.example.com/v1/chat"));
        assert!(!endpoint_allows_key("http://127.0.0.1.evil.com/v1/chat"));
        assert!(!endpoint_allows_key("http://127.0.0.1@evil.com/v1/chat"));
        assert!(!endpoint_allows_key("http://localhost.evil.com/v1/chat"));
        assert!(!endpoint_allows_key("ftp://127.0.0.1/file"));
        assert!(!endpoint_allows_key("not a url"));
    }

    #[test]
    fn spoken_style_prefix_is_detected() {
        let (style, body) = detect_style_prefix("продажи - купите наш курс").unwrap();
        assert_eq!(style, "sales");
        assert_eq!(body, "купите наш курс");
        let (style, body) = detect_style_prefix("Пост: анонс релиза").unwrap();
        assert_eq!(style, "post");
        assert_eq!(body, "анонс релиза");
        let (style, _) = detect_style_prefix("разработка — добавь тесты").unwrap();
        assert_eq!(style, "dev");
        let (style, _) = detect_style_prefix("тз - форма логина").unwrap();
        assert_eq!(style, "task");
        let (style, _) = detect_style_prefix("sales - pitch for the client").unwrap();
        assert_eq!(style, "sales");
    }

    #[test]
    fn spoken_style_prefix_requires_word_and_separator() {
        // No separator: ordinary speech, not a trigger.
        assert!(detect_style_prefix("продажи клиенту").is_none());
        // The whole left side must be the trigger word.
        assert!(detect_style_prefix("новый пост: анонс").is_none());
        assert!(detect_style_prefix("продажи -").is_none());
        assert!(detect_style_prefix("").is_none());
    }
}
