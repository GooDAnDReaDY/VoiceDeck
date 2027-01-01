const APP_COMMANDS: &[&str] = &[
    "app_info",
    "platform_caps",
    "punto_switcher_detected",
    "open_permission_settings",
    "list_mics",
    "list_output_devices",
    "capture_start",
    "capture_stop",
    "capture_cancel",
    "capture_state",
    "set_model",
    "transcribe_last",
    "engine_state",
    "get_hotkey_config",
    "get_hotkey_status",
    "set_hotkey_config",
    "get_hotkey_defaults",
    "set_hotkey_capture",
    "list_models",
    "machine_info",
    "recommend_models",
    "download_model",
    "cancel_download",
    "delete_model",
    "use_model",
    "add_custom_model",
    "remove_custom_model",
    "get_models_dir",
    "set_models_dir",
    "list_runtime_packages",
    "install_runtime_package",
    "cancel_runtime_package",
    "remove_runtime_package",
    "translation_hide",
    "get_translation_display",
    "get_live_captions_prefs",
    "set_live_captions_prefs",
    "get_live_captions_state",
    "live_captions_set_height",
    "live_captions_start",
    "live_captions_stop",
    "picker_entries",
    "picker_choose",
    "picker_hide",
    "get_assistant_result",
    "result_panel_copy",
    "result_panel_hide",
    "get_assistant_delivery",
    "set_assistant_delivery",
    "result_panel_open",
    "import_hub_preview",
    "import_hub_apply",
    "get_preview_display",
    "preview_choose",
    "live_editor_edit",
    "live_editor_finish",
    "mt_translate",
    "overlay_hide",
    "get_audio_prefs",
    "set_audio_prefs",
    "get_app_behavior",
    "set_app_behavior",
    "reveal_path",
    "reset_gpu_quarantine",
    "autostart_status",
    "autostart_set",
    "get_output_prefs",
    "set_output_prefs",
    "get_model_language",
    "set_model_language",
    "list_history",
    "delete_history",
    "update_history_text",
    "get_history_prefs",
    "set_history_prefs",
    "set_history_favorite",
    "get_history_audio",
    "get_history_audio_clip",
    "retranscribe_history",
    "cancel_retranscribe",
    "search_history",
    "set_history_tags",
    "export_history",
    "export_dict_bundle",
    "import_dict_bundle",
    "preview_dict_import",
    "undo_dict_import",
    "get_history_stats",
    "enqueue_file_transcription",
    "get_file_jobs",
    "cancel_file_job",
    "transcribe_file",
    "transcribe_file_bytes",
    "wizard_transcribe_take",
    "wizard_record_start",
    "wizard_record_stop",
    "wizard_record_cancel",
    "wizard_suggest_rules",
    "wizard_apply_rules",
    "get_word_meta",
    "get_learning_status",
    "cleanup_model_status",
    "check_cleanup_update",
    "set_learning_consent",
    "clear_learned_fixes",
    "open_studio",
    "get_theme",
    "set_theme",
    "get_ui_language",
    "set_ui_language",
    "get_app_modes",
    "set_app_modes",
    "get_update_silent",
    "set_update_silent",
    "get_pending_update",
    "get_available_update",
    "install_available_update",
    "check_updates_now",
    "get_update_channel",
    "set_update_channel",
    "list_update_releases",
    "install_release_version",
    "suggest_vocabulary",
    "ignore_vocabulary_word",
    "get_punctuation_rules",
    "open_punctuation_folder",
    "get_loopback_api_state",
    "set_loopback_api",
    "rotate_loopback_token",
    "set_mcp",
    "history_chat_ask",
    "get_setup_status",
    "get_recovery_buffer",
    "set_cloud_consent",
    "set_cleanup_skip",
    "get_end_words",
    "set_end_words",
    "get_notices",
    "dismiss_notice",
    "clear_notices",
    "get_ai_status",
    "set_ai_prefs",
    "dismiss_setup",
    "get_hf_endpoint",
    "set_hf_endpoint",
    "undo_last_dictation",
    "restore_raw_transcript",
    "list_crash_reports",
    "read_crash_report",
    "delete_crash_report",
    "open_crash_report_issue",
    "get_snippets",
    "set_snippets",
    "get_diagnostics",
    "open_logs",
    "restart_engine",
    "get_onboarding_state",
    "set_onboarding_done",
    "get_vocabulary_suggestions",
    "dismiss_vocabulary_suggestion",
    "assistant_transform",
    "assistant_insert",
    "get_compute_info",
    "set_compute_backend",
    "set_compute_device",
    "get_sync_state",
    "set_sync_relay",
    "sync_generate",
    "sync_push",
    "sync_pull",
    "apply_assistant_result",
    "restore_history_text",
    "get_postprocess_prefs",
    "set_polish_mode",
    "set_postprocess_prefs",
    "export_settings_bundle",
    "import_settings_bundle",
    "postprocess_providers",
    "compose_prompt",
    "clear_llm_key",
    "get_writing_prefs",
    "set_writing_prefs",
    "get_output_pipeline",
    "set_output_pipeline",
    "preview_output_pipeline",
    "get_context_status",
    "get_term_sets",
    "get_language_prefs",
    "set_language_prefs",
    "list_local_llm",
    "install_local_llm_runtime",
    "install_local_llm_model",
    "cancel_local_llm_download",
    "remove_local_llm_model",
    "start_local_llm",
    "stop_local_llm",
    "toggle_capture_pause",
    "get_ui_mode",
    "set_ui_mode",
    "meeting_status",
    "meeting_start",
    "meeting_stop",
    "meeting_cancel",
    "meeting_confirm_cancel",
    "mcp_approval_decision",
    "export_meeting",
    "summarize_meeting",
    "set_loopback_api_history",
    "list_meeting_history",
    "open_history_audio",
    "retranscribe_history_variant",
    "set_history_variant",
];

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "linux" {
        cc::Build::new()
            .file("src/alsa_silence.c")
            .compile("vd_alsa_silence");
    }
    // Metal's ggml-metal-device.m uses @available(...), whose runtime check
    // calls compiler-rt's availability builtin. rustc links with
    // -nodefaultlibs, so clang's builtins archive is not picked up
    // automatically and macOS arm64 fails on ___isPlatformVersionAtLeast.
    if target_os == "macos" {
        // Native paste/clipboard/permission helpers (paste.rs, app_modes.rs,
        // setup.rs, audio_mute.rs). Frameworks are system-provided on macOS.
        cc::Build::new()
            .file("src/macos_platform.m")
            .file("src/macos_audio.m")
            .flag("-fobjc-arc")
            .compile("vd_macos_platform");
        for framework in [
            "Foundation",
            "AppKit",
            "CoreGraphics",
            "ApplicationServices",
            "AVFoundation",
            "Carbon",
            "CoreAudio",
            "CoreMedia",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        // ScreenCaptureKit exists only on macOS 12.3+ (audio API 13+), while
        // the app supports macOS 11.0. Weak-link it so launch works on older
        // systems; macos_audio.m guards every use at runtime.
        let weak_screen_capture = "-Wl,-weak_framework,ScreenCaptureKit";
        println!("cargo:rustc-link-arg-bin=voicedeck={weak_screen_capture}");
        println!("cargo:rustc-link-arg={weak_screen_capture}");
        if let Ok(output) = std::process::Command::new("clang")
            .arg("-print-resource-dir")
            .output()
        {
            if output.status.success() {
                let resource = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let lib_dir = std::path::Path::new(&resource).join("lib").join("darwin");
                let preferred = lib_dir.join("libclang_rt.osx.a");
                let chosen = if preferred.is_file() {
                    Some(preferred)
                } else {
                    std::fs::read_dir(&lib_dir).ok().and_then(|entries| {
                        let mut found: Vec<_> = entries
                            .flatten()
                            .map(|entry| entry.path())
                            .filter(|path| {
                                path.file_name().and_then(|name| name.to_str()).is_some_and(
                                    |name| {
                                        name.starts_with("libclang_rt.osx") && name.ends_with(".a")
                                    },
                                )
                            })
                            .collect();
                        found.sort();
                        found.into_iter().next()
                    })
                };
                match chosen {
                    Some(lib) => {
                        println!("cargo:rustc-link-arg-bin=voicedeck={}", lib.display());
                        // `rustc-link-arg` also reaches the library test
                        // harness, which links Metal and the Objective-C
                        // @available helpers.
                        println!("cargo:rustc-link-arg={}", lib.display());
                    }
                    None => println!(
                        "cargo:warning=libclang_rt.osx.a not found under {}",
                        lib_dir.display()
                    ),
                }
            }
        }
    }
    // Windows-only delay-load manifest fixes. On Linux the transcribe.cpp
    // build script emits its own link line from the installed manifest; the
    // MSVC `/DELAYLOAD` flags and `delayimp.lib` below would break the link.
    if target_os == "windows" {
        let dynamic = std::env::var_os("CARGO_FEATURE_DYNAMIC_BACKENDS").is_some();
        let mut delay_load = false;
        // transcribe.cpp's Windows CUDA link manifest omits the CUDA runtime
        // libraries, so downstream binaries get unresolved cudart/cublas symbols.
        // Emit them explicitly when the cuda feature is enabled.
        if !dynamic && std::env::var_os("CARGO_FEATURE_CUDA").is_some() {
            if let Ok(cuda_path) = std::env::var("CUDA_PATH") {
                let lib_dir = std::path::Path::new(&cuda_path).join("lib").join("x64");
                println!("cargo:rustc-link-search=native={}", lib_dir.display());
                for lib in ["cudart", "cublas", "cublasLt", "cuda"] {
                    println!("cargo:rustc-link-lib=dylib={lib}");
                }
                // Keep the CUDA runtime optional at startup: without the Toolkit
                // the app must still run on Vulkan/CPU. The worker checks and
                // disables CUDA before touching these delay-loaded imports.
                for dll in ["cudart64_13.dll", "cublas64_13.dll", "cublasLt64_13.dll"] {
                    println!("cargo:rustc-link-arg=/DELAYLOAD:{dll}");
                }
                delay_load = true;
            } else {
                println!("cargo:warning=CUDA_PATH is not set; CUDA link libraries may be missing");
            }
        }
        if !dynamic && std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
            // The Vulkan loader ships with GPU drivers, but keep the app able to
            // start on systems without it (CPU fallback) and let the runtime
            // package install the loader on demand.
            println!("cargo:rustc-link-arg=/DELAYLOAD:vulkan-1.dll");
            delay_load = true;
        }
        if delay_load {
            println!("cargo:rustc-link-arg=delayimp.lib");
        }
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(APP_COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
