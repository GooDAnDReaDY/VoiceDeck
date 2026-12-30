//! Paste-failure fallback (#473): when the transcript cannot be pasted (no
//! text field, changed window, blocked input), the text also goes to the
//! clipboard. With `paste_fallback_app` configured, it is additionally saved
//! to a text file and opened in that app (Notepad or a user-chosen program).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// The command line that opens `file` in the configured fallback app.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FallbackCommand {
    pub program: String,
    pub args: Vec<String>,
}

/// "notepad" means the system text editor (Notepad on Windows, the default
/// handler on other platforms); any other non-empty value is an executable
/// path that receives the file as its first argument.
pub(crate) fn fallback_command(choice: &str, file: &Path) -> FallbackCommand {
    let value = choice.trim();
    let arg = file.to_string_lossy().to_string();
    if value.eq_ignore_ascii_case("notepad") {
        if cfg!(windows) {
            return FallbackCommand {
                program: "notepad.exe".to_string(),
                args: vec![arg],
            };
        }
        if cfg!(target_os = "macos") {
            return FallbackCommand {
                program: "open".to_string(),
                args: vec!["-a".to_string(), "TextEdit".to_string(), arg],
            };
        }
        return FallbackCommand {
            program: "xdg-open".to_string(),
            args: vec![arg],
        };
    }
    FallbackCommand {
        program: value.to_string(),
        args: vec![arg],
    }
}

fn timestamp_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Write the transcript into `dir` under a timestamped name, restricted to
/// the owner on Unix.
pub(crate) fn write_fallback_text(dir: &Path, stamp: &str, text: &str) -> Result<PathBuf, String> {
    crate::paths::ensure_private_dir(dir).map_err(|e| format!("create fallback dir: {e}"))?;
    let path = dir.join(format!("dictation-{stamp}.txt"));
    crate::atomic_file::write_atomic(&path, text.as_bytes())?;
    crate::paths::restrict_file(&path);
    Ok(path)
}

/// Save the text and launch the configured app. A no-op when the setting is
/// empty.
pub(crate) fn open_fallback_app(
    text: &str,
    settings: &crate::settings::Settings,
) -> Result<(), String> {
    let choice = settings.paste_fallback_app.clone().unwrap_or_default();
    if choice.trim().is_empty() || text.trim().is_empty() {
        return Ok(());
    }
    let dir = crate::paths::app_data_dir()
        .map(|base| base.join("paste-fallback"))
        .ok_or_else(|| "application data directory is unavailable".to_string())?;
    let path = write_fallback_text(&dir, &timestamp_millis().to_string(), text)
        .map_err(|e| format!("save fallback text: {e}"))?;

    let cmd = fallback_command(&choice, &path);
    let child = Command::new(&cmd.program)
        .args(&cmd.args)
        .spawn()
        .map_err(|e| format!("open {}: {e}", cmd.program))?;
    log::info!(
        "paste fallback: transcript saved to {} and opened in {}",
        path.display(),
        cmd.program
    );
    drop(child);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notepad_maps_to_the_system_editor() {
        let file = PathBuf::from("/tmp/dictation-1.txt");
        let cmd = fallback_command(" notepad ", &file);
        if cfg!(windows) {
            assert_eq!(cmd.program, "notepad.exe");
            assert_eq!(cmd.args, vec!["/tmp/dictation-1.txt"]);
        } else if cfg!(target_os = "macos") {
            assert_eq!(cmd.program, "open");
            assert_eq!(cmd.args, vec!["-a", "TextEdit", "/tmp/dictation-1.txt"]);
        } else {
            assert_eq!(cmd.program, "xdg-open");
            assert_eq!(cmd.args, vec!["/tmp/dictation-1.txt"]);
        }
    }

    #[test]
    fn custom_program_is_used_as_given() {
        let file = PathBuf::from("/tmp/dictation-2.txt");
        let cmd = fallback_command("C:\\Tools\\MyNotes.exe", &file);
        assert_eq!(cmd.program, "C:\\Tools\\MyNotes.exe");
        assert_eq!(cmd.args, vec![file.to_string_lossy().to_string()]);
    }

    #[test]
    fn empty_setting_is_a_noop() {
        let settings = crate::settings::Settings::default();
        assert_eq!(open_fallback_app("привет", &settings), Ok(()));
    }

    #[test]
    fn text_is_written_to_a_timestamped_file() {
        let dir = std::env::temp_dir().join(format!(
            "vd-paste-fallback-{}-{}",
            std::process::id(),
            timestamp_millis()
        ));
        let path = write_fallback_text(&dir, "42", "привет, мир\nвторая строка").expect("write");
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("dictation-42.txt")
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "привет, мир\nвторая строка"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
