//! System tray & Dual-Surface window manager:
//! - "main": compact frameless flyout (360x480) anchored near the tray, hides on blur
//! - "studio": full resizable desktop window (920x620), stays open on blur, hides on close

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition,
};

static LAST_HIDE_MS: AtomicU64 = AtomicU64::new(0);
/// Tray flyout size used for anchoring (logical px, matches tauri.conf).
const PANEL_W: f64 = 360.0;
const PANEL_H: f64 = 480.0;
const EDGE: f64 = 8.0;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Place the tray flyout in the bottom-right corner above the taskbar.
fn place(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let monitor = app.primary_monitor().ok().flatten();
    let Some(m) = monitor else { return };
    let mpos = m.position();
    let msize = m.size();
    let scale = m.scale_factor();
    let x = mpos.x as f64 + msize.width as f64 - PANEL_W * scale - EDGE * scale;
    let y = mpos.y as f64 + msize.height as f64 - PANEL_H * scale - 56.0 * scale;
    let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
    let _ = window.set_size(tauri::LogicalSize::new(PANEL_W, PANEL_H));
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        place(app);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn show_studio(app: &AppHandle, tab: Option<String>) {
    if let Some(window) = app.get_webview_window("studio") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        if let Some(t) = tab {
            let _ = app.emit("studio-navigate", t);
        }
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_studio(app: AppHandle, tab: Option<String>) {
    hide_if_idle(&app);
    show_studio(&app, tab);
}

fn toggle_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        LAST_HIDE_MS.store(now_ms(), Ordering::Relaxed);
    } else if now_ms().saturating_sub(LAST_HIDE_MS.load(Ordering::Relaxed)) > 250 {
        show_main(app);
    }
}

/// Called on focus loss / close for the tray flyout ("main").
pub fn hide_if_idle(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
            LAST_HIDE_MS.store(now_ms(), Ordering::Relaxed);
        }
    }
}

/// Localized tray labels (#137). Keeping a tiny table here avoids pulling the
/// whole i18next catalogue into the Rust side.
#[derive(Clone, Copy)]
struct TrayLabels {
    open: &'static str,
    studio: &'static str,
    search: &'static str,
    copy_last: &'static str,
    fix_last: &'static str,
    recordings: &'static str,
    language: &'static str,
    auto: &'static str,
    updates: &'static str,
    update_available: &'static str,
    quit: &'static str,
}

fn labels(lang: &str) -> TrayLabels {
    match lang {
        "ru" => TrayLabels {
            open: "Открыть пульт",
            studio: "Открыть студию VoiceDeck",
            search: "Поиск по диктовкам",
            copy_last: "Копировать последнюю расшифровку",
            fix_last: "Исправить последнюю диктовку",
            recordings: "Открыть папку записей",
            language: "Язык интерфейса",
            auto: "Автоматически",
            updates: "Проверить обновления",
            update_available: "Доступно обновление",
            quit: "Выход",
        },
        "de" => TrayLabels {
            open: "Pult öffnen",
            studio: "VoiceDeck Studio öffnen",
            search: "Diktate durchsuchen",
            copy_last: "Letztes Transkript kopieren",
            fix_last: "Letzte Diktat korrigieren",
            recordings: "Aufnahmeordner öffnen",
            language: "Sprache",
            auto: "Automatisch",
            updates: "Nach Updates suchen",
            update_available: "Update verfügbar",
            quit: "Beenden",
        },
        "es" => TrayLabels {
            open: "Abrir panel",
            studio: "Abrir VoiceDeck Studio",
            search: "Buscar dictados",
            copy_last: "Copiar última transcripción",
            fix_last: "Corregir última dictación",
            recordings: "Abrir carpeta de grabaciones",
            language: "Idioma",
            auto: "Automático",
            updates: "Buscar actualizaciones",
            update_available: "Actualización disponible",
            quit: "Salir",
        },
        "fr" => TrayLabels {
            open: "Ouvrir le panneau",
            studio: "Ouvrir VoiceDeck Studio",
            search: "Rechercher des dictées",
            copy_last: "Copier la dernière transcription",
            fix_last: "Corriger la dernière dictée",
            recordings: "Ouvrir le dossier des enregistrements",
            language: "Langue",
            auto: "Automatique",
            updates: "Rechercher des mises à jour",
            update_available: "Mise à jour disponible",
            quit: "Quitter",
        },
        "zh" => TrayLabels {
            open: "打开面板",
            studio: "打开 VoiceDeck 工作室",
            search: "搜索听写记录",
            copy_last: "复制上次转写",
            fix_last: "修正上次听写",
            recordings: "打开录音文件夹",
            language: "语言",
            auto: "自动",
            updates: "检查更新",
            update_available: "有可用更新",
            quit: "退出",
        },
        "ja" => TrayLabels {
            open: "パネルを開く",
            studio: "VoiceDeck Studio を開く",
            search: "ディクテーションを検索",
            copy_last: "最後の文字起こしをコピー",
            fix_last: "最後のディクテーションを修正",
            recordings: "録音フォルダーを開く",
            language: "言語",
            auto: "自動",
            updates: "アップデートを確認",
            update_available: "アップデートがあります",
            quit: "終了",
        },
        "ar" => TrayLabels {
            open: "فتح اللوحة",
            studio: "فتح VoiceDeck Studio",
            search: "البحث في الإملاءات",
            copy_last: "نسخ آخر نص",
            fix_last: "تصحيح آخر إملاء",
            recordings: "فتح مجلد التسجيلات",
            language: "اللغة",
            auto: "تلقائي",
            updates: "التحقق من التحديثات",
            update_available: "تحديث متاح",
            quit: "إنهاء",
        },
        "hi" => TrayLabels {
            open: "पैनल खोलें",
            studio: "VoiceDeck Studio खोलें",
            search: "डिक्टेशन खोजें",
            copy_last: "पिछला ट्रांसक्रिप्ट कॉपी करें",
            fix_last: "पिछला डिक्टेशन ठीक करें",
            recordings: "रिकॉर्डिंग फ़ोल्डर खोलें",
            language: "भाषा",
            auto: "स्वचालित",
            updates: "अपडेट जांचें",
            update_available: "अपडेट उपलब्ध",
            quit: "बाहर निकलें",
        },
        "pt" => TrayLabels {
            open: "Abrir painel",
            studio: "Abrir VoiceDeck Studio",
            search: "Pesquisar ditados",
            copy_last: "Copiar última transcrição",
            fix_last: "Corrigir último ditado",
            recordings: "Abrir pasta de gravações",
            language: "Idioma",
            auto: "Automático",
            updates: "Verificar atualizações",
            update_available: "Atualização disponível",
            quit: "Sair",
        },
        _ => TrayLabels {
            open: "Open deck",
            studio: "Open VoiceDeck Studio",
            search: "Search dictations",
            copy_last: "Copy last transcript",
            fix_last: "Fix last dictation",
            recordings: "Open recordings folder",
            language: "Language",
            auto: "Automatic",
            updates: "Check for updates",
            update_available: "Update available",
            quit: "Quit",
        },
    }
}

fn system_language() -> String {
    let raw = sys_locale::get_locale()
        .unwrap_or_else(|| "en".into())
        .to_ascii_lowercase();
    let base = raw.split(['-', '_']).next().unwrap_or("en");
    if crate::app_commands::UI_LANGUAGES.contains(&base) {
        base.to_string()
    } else {
        "en".into()
    }
}

fn effective_language(app: &AppHandle) -> String {
    crate::settings::load(app)
        .ui_language
        .unwrap_or_else(system_language)
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let configured = crate::settings::load(app).ui_language;
    let l = labels(&effective_language(app));
    let open = MenuItem::with_id(app, "open", l.open, true, None::<&str>)?;
    let studio = MenuItem::with_id(app, "open_studio", l.studio, true, None::<&str>)?;
    let search = MenuItem::with_id(app, "search", l.search, true, None::<&str>)?;
    let copy_last = MenuItem::with_id(app, "copy_last", l.copy_last, true, None::<&str>)?;
    let fix_last = MenuItem::with_id(app, "fix_last", l.fix_last, true, None::<&str>)?;
    let recordings = MenuItem::with_id(app, "open_recordings", l.recordings, true, None::<&str>)?;
    let updates_label = if crate::update_worker::available_version(app).is_some() {
        l.update_available
    } else {
        l.updates
    };
    let updates = MenuItem::with_id(app, "check_updates", updates_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", l.quit, true, None::<&str>)?;

    let auto = CheckMenuItem::with_id(
        app,
        "lang:auto",
        l.auto,
        true,
        configured.is_none(),
        None::<&str>,
    )?;
    let mut checks = Vec::new();
    for (code, name) in [
        ("en", "English"),
        ("ru", "Русский"),
        ("zh", "中文"),
        ("hi", "हिन्दी"),
        ("es", "Español"),
        ("fr", "Français"),
        ("ar", "العربية"),
        ("pt", "Português"),
        ("de", "Deutsch"),
        ("ja", "日本語"),
    ] {
        checks.push(CheckMenuItem::with_id(
            app,
            format!("lang:{code}"),
            name,
            true,
            configured.as_deref() == Some(code),
            None::<&str>,
        )?);
    }
    let mut lang_items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&auto];
    lang_items.extend(
        checks
            .iter()
            .map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>),
    );
    let language = Submenu::with_items(app, l.language, true, &lang_items)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    Menu::with_items(
        app,
        &[
            &open,
            &studio,
            &search,
            &copy_last,
            &fix_last,
            &recordings,
            &sep1,
            &language,
            &updates,
            &sep2,
            &quit,
        ],
    )
}

/// Rebuild the tray after a language change so labels and checkmarks follow
/// the selected locale (#137).
pub fn refresh_menu(app: &AppHandle) {
    match build_menu(app) {
        Ok(menu) => {
            if let Some(tray) = app.tray_by_id("main") {
                if let Err(e) = tray.set_menu(Some(menu)) {
                    log::warn!("tray: menu refresh failed: {e}");
                }
            }
        }
        Err(e) => log::warn!("tray: menu build failed: {e}"),
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app)?;

    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("VoiceDeck")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "open_studio" => show_studio(app, None),
            "search" => {
                show_main(app);
                let _ = app.emit("open-search", ());
            }
            "copy_last" => match crate::history::latest_text(app) {
                Some(text) => match crate::paste::copy_to_clipboard(&text) {
                    Ok(()) => log::info!("tray: copied the last transcript"),
                    Err(e) => log::warn!("tray: copy failed: {e}"),
                },
                None => log::info!("tray: no transcript to copy yet"),
            },
            "fix_last" => {
                let app2 = app.clone();
                std::thread::spawn(move || {
                    match crate::app_commands::fix_last_dictation_impl(&app2) {
                        Ok(text) => match crate::paste::copy_to_clipboard(&text) {
                            Ok(()) => log::info!(
                                "tray: fixed the last transcript ({} chars)",
                                text.chars().count()
                            ),
                            Err(e) => log::warn!("tray: fix-last copy failed: {e}"),
                        },
                        Err(e) => {
                            log::warn!("tray: fix-last failed: {e}");
                            let shown = crate::overlay::localized_error(&app2, &e);
                            crate::overlay::set_state(&app2, "error", None, Some(&shown));
                        }
                    }
                });
            }
            "open_recordings" => open_recordings(app),
            "check_updates" => {
                if crate::update_worker::available_version(app).is_some() {
                    let app2 = app.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = crate::update_worker::install_now(&app2) {
                            log::error!("tray update install failed: {e}");
                        }
                    });
                } else {
                    show_studio(app, Some("system".into()));
                    let _ = app.emit("check-updates", ());
                }
            }
            id if id.starts_with("lang:") => {
                let code = &id["lang:".len()..];
                let value = (code != "auto").then(|| code.to_string());
                if let Err(e) = crate::app_commands::apply_ui_language(app, value) {
                    log::warn!("tray: language change failed: {e}");
                }
            }
            "quit" => {
                crate::shutdown_cleanup(app);
                app.exit(0)
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // A tray click is a good moment to refresh availability; the
                // worker throttles repeated requests.
                crate::update_worker::check_now(tray.app_handle().clone());
                if button == MouseButton::Left {
                    toggle_main(tray.app_handle());
                }
            }
        });
    if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.ico")) {
        tray = tray.icon(icon);
    }
    tray.build(app)?;
    Ok(())
}

/// Whether the tray icon should exist (#141).
pub fn enabled(app: &AppHandle) -> bool {
    crate::settings::load(app).show_tray_icon.unwrap_or(true)
}

/// Create or remove the tray icon to match the setting. Removing it opens
/// Studio so the app cannot become unreachable.
pub fn apply_visibility(app: &AppHandle) {
    let want = enabled(app);
    let exists = app.tray_by_id("main").is_some();
    if want && !exists {
        if let Err(e) = setup(app) {
            log::warn!("tray: re-enable failed: {e}");
        }
    } else if !want && exists {
        let _ = app.remove_tray_by_id("main");
        show_studio(app, Some("system".into()));
        log::info!("tray: icon hidden by settings");
    }
}

/// Open the recordings folder (created on demand) in Explorer.
fn open_recordings(app: &AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let dir = dir.join("recordings");
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(windows)]
    {
        if let Err(e) = std::process::Command::new("explorer").arg(&dir).spawn() {
            log::warn!("tray: open recordings failed: {e}");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
    }
}

/// Second launch (single-instance): bring the flyout up.
pub fn focus_main(app: &AppHandle) {
    show_main(app);
}
