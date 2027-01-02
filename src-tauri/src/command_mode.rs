//! Command Mode: a dedicated hotkey records a short spoken command and runs
//! an app action instead of pasting text. The parser is deterministic and
//! only matches the whole utterance, so ordinary sentences never trigger.

use tauri::Emitter;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Command {
    CopyLast,
    PasteLast,
    TranslateLast,
    FixLast,
    OpenStudio,
    Search,
    Cancel,
}

fn normalize(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in text.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            space = false;
        } else if !out.is_empty() && !space {
            out.push(' ');
            space = true;
        }
    }
    out.trim().to_string()
}

pub(crate) fn parse(text: &str) -> Option<Command> {
    let s = normalize(text);
    Some(match s.as_str() {
        "скопируй последнюю"
        | "скопируй последнюю диктовку"
        | "копировать последнюю"
        | "copy last"
        | "copy last dictation" => Command::CopyLast,
        "вставь последнюю"
        | "вставь последнюю диктовку"
        | "повтори последнюю"
        | "paste last"
        | "paste last dictation"
        | "repeat last" => Command::PasteLast,
        "переведи последнюю"
        | "переведи последнюю диктовку"
        | "translate last"
        | "translate last dictation" => Command::TranslateLast,
        "исправь последнюю" | "исправь последнюю диктовку" | "fix last" | "fix last dictation" => {
            Command::FixLast
        }
        "открой студию" | "открой настройки" | "open studio" | "open settings" => {
            Command::OpenStudio
        }
        "поиск" | "поиск по диктовкам" | "search" | "search dictations" => {
            Command::Search
        }
        "отмена" | "отменить" | "отмени" | "cancel" => Command::Cancel,
        _ => return None,
    })
}

/// Paste without the auto-submit keystroke: command actions re-insert text,
/// they do not submit it.
fn paste_plain(app: &tauri::AppHandle, text: &str) {
    let settings = crate::settings::load(app);
    let method = settings
        .paste_method
        .clone()
        .unwrap_or_else(|| "clipboard".into());
    let delay = settings.paste_delay_ms.unwrap_or(0) as u64;
    let delay_after = settings.paste_delay_after_ms.unwrap_or(800).min(3_000) as u64;
    let restore = !matches!(settings.clipboard_handling.as_deref(), Some("leave"));
    if let Err(e) = crate::paste::paste_text(
        text,
        &method,
        None,
        delay,
        delay_after,
        restore,
        settings.terminal_direct.unwrap_or(true),
        0,
        false,
    ) {
        log::warn!("command: paste failed: {e}");
    }
}

/// The error shown when a command needs a recent dictation and there is
/// none: the island has no i18n runtime, so the backend resolves the UI
/// language (#441).
pub(crate) fn no_recent_dictations(app: &tauri::AppHandle) -> String {
    crate::overlay::localized_message(app, "Нет недавних диктовок", "No recent dictations")
}

/// Run a matched command. Returns Ok(false) when the text is not a command,
/// so the caller can fall back to normal dictation.
pub(crate) fn run(app: &tauri::AppHandle, text: &str) -> Result<bool, String> {
    let Some(command) = parse(text) else {
        return Ok(false);
    };
    log::info!("command mode: {command:?}");
    match command {
        Command::CopyLast => {
            let last = crate::history::latest_text(app).ok_or_else(|| no_recent_dictations(app))?;
            crate::paste::copy_to_clipboard(&last)?;
        }
        Command::PasteLast => {
            let last = crate::history::latest_text(app).ok_or_else(|| no_recent_dictations(app))?;
            paste_plain(app, &last);
        }
        Command::TranslateLast => {
            let Some((id, source)) = crate::history::latest_source_entry(app) else {
                return Err(no_recent_dictations(app));
            };
            let settings = crate::settings::load(app);
            let target = settings.translate_to.clone().unwrap_or_else(|| "en".into());
            let translated =
                crate::assistant::transform(&source, "translate", &target, 0, &settings)?;
            crate::history::set_translation(app, &id, &translated)?;
            let _ = app.emit("history-updated", ());
            paste_plain(app, &translated);
        }
        Command::FixLast => {
            let fixed = crate::app_commands::fix_last_dictation_impl(app)?;
            paste_plain(app, &fixed);
        }
        Command::OpenStudio => {
            crate::tray::show_studio(app, None);
        }
        Command::Search => {
            crate::tray::show_main(app);
            let _ = app.emit("open-search", ());
        }
        Command::Cancel => {
            log::info!("command mode: cancelled");
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{parse, Command};

    #[test]
    fn parses_russian_and_english_commands() {
        assert_eq!(parse("Скопируй последнюю!"), Some(Command::CopyLast));
        assert_eq!(parse("вставь последнюю диктовку"), Some(Command::PasteLast));
        assert_eq!(parse("Переведи последнюю"), Some(Command::TranslateLast));
        assert_eq!(parse("исправь последнюю"), Some(Command::FixLast));
        assert_eq!(parse("открой студию"), Some(Command::OpenStudio));
        assert_eq!(parse("search dictations"), Some(Command::Search));
        assert_eq!(parse("cancel"), Some(Command::Cancel));
    }

    #[test]
    fn ordinary_sentences_are_not_commands() {
        assert_eq!(parse("завтра встреча отмена"), None);
        assert_eq!(parse("надо отменить подписку"), None);
        assert_eq!(parse("скопируй последнюю и отправь"), None);
        assert_eq!(parse("поиск работы"), None);
        assert_eq!(parse(""), None);
    }
}
