import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import type {
  AppBehaviorPrefs,
  AppMode,
  AudioPrefs,
  DeviceInfo,
  Diagnostics,
  FileJob,
  HistoryEntry,
  HistoryPrefs,
  HistoryStats,
  HotkeyConfig,
  MicLevel,
  ModelStatus,
  OnboardingState,
  OutputPrefs,
  PostprocessPrefs,
  Snippet,
  ThemeMode,
  UiMode,
  WritingPrefs,
} from "../types";

const terminalFileStatus = (status: FileJob["status"]) =>
  status === "done" || status === "failed" || status === "cancelled";

/** Merge snapshots/events without regressing a terminal job or its progress. */
function mergeFileJobs(current: FileJob[], incoming: FileJob[]): FileJob[] {
  const byId = new Map(current.map((job) => [job.id, job]));
  for (const candidate of incoming) {
    const old = byId.get(candidate.id);
    if (!old) {
      byId.set(candidate.id, candidate);
      continue;
    }
    if (terminalFileStatus(old.status) && !terminalFileStatus(candidate.status)) {
      continue;
    }
    let merged = candidate;
    if (old.status === candidate.status) {
      if (candidate.progress < old.progress) {
        merged = { ...merged, progress: old.progress };
      }
      if (old.cancel_requested && !merged.cancel_requested) {
        merged = { ...merged, cancel_requested: true };
      }
      if (old.error && !merged.error) {
        merged = { ...merged, error: old.error };
      }
    }
    byId.set(candidate.id, merged);
  }
  return [...byId.values()].sort((a, b) => a.id - b.id);
}

export function useVoiceDeck(onFileTranscribed?: (historyId?: string) => void) {
  const { t, i18n } = useTranslation();

  const [theme, setThemeState] = useState<ThemeMode>(() =>
    localStorage.getItem("voicedeck.theme") === "light" ? "light" : "dark",
  );
  const [uiMode, setUiModeState] = useState<UiMode>(() =>
    localStorage.getItem("voicedeck.uiMode") === "expert" ? "expert" : "simple",
  );
  const [meetingState, setMeetingState] = useState<string>("idle");
  const uiModeTouched = useRef(false);
  const historyRefreshSeq = useRef(0);
  const [recording, setRecording] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [fileEnqueueing, setFileEnqueueing] = useState(false);
  const [fileJobs, setFileJobs] = useState<FileJob[]>([]);
  const [transcript, setTranscript] = useState("");
  const [error, setError] = useState("");
  const [statusFileError, setStatusFileError] = useState("");
  const [backupStatus, setBackupStatus] = useState("");
  const [level, setLevel] = useState<MicLevel | null>(null);

  const [mics, setMics] = useState<DeviceInfo[]>([]);
  const [audio, setAudio] = useState<AudioPrefs | null>(null);
  const [hotkey, setHotkey] = useState<HotkeyConfig | null>(null);
  const [autostart, setAutostart] = useState(false);
  const [output, setOutput] = useState<OutputPrefs | null>(null);
  const [writing, setWriting] = useState<WritingPrefs | null>(null);
  const [appModes, setAppModes] = useState<AppMode[]>([]);
  const [snippets, setSnippets] = useState<Snippet[]>([]);
  const [postprocess, setPostprocess] = useState<PostprocessPrefs | null>(null);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [historyHasMore, setHistoryHasMore] = useState(false);
  const [historyLoadingMore, setHistoryLoadingMore] = useState(false);
  const [stats, setStats] = useState<HistoryStats | null>(null);
  const [historyPrefs, setHistoryPrefs] = useState<HistoryPrefs | null>(null);
  const [diagnostics, setDiagnostics] = useState<Diagnostics | null>(null);
  const [silentUpdate, setSilentUpdate] = useState(false);
  const [appBehavior, setAppBehavior] = useState<AppBehaviorPrefs | null>(null);
  const [notice, setNotice] = useState<{ kind: "welcome" | "whatsnew"; version: string } | null>(null);
  const [version, setVersion] = useState("");
  const [availableUpdate, setAvailableUpdate] = useState<string | null>(null);
  const [updateInstalling, setUpdateInstalling] = useState(false);
  const [updateError, setUpdateError] = useState("");

  const applyThemeLocal = useCallback((next: ThemeMode) => {
    setThemeState(next);
    document.documentElement.setAttribute("data-theme", next);
    localStorage.setItem("voicedeck.theme", next);
  }, []);

  const applyUiModeLocal = useCallback((next: UiMode) => {
    setUiModeState(next);
    localStorage.setItem("voicedeck.uiMode", next);
  }, []);

  const refreshSettings = useCallback(() => {
    invoke<DeviceInfo[]>("list_mics").then(setMics).catch(() => {});
    invoke<AudioPrefs>("get_audio_prefs").then(setAudio).catch(() => {});
    invoke<HotkeyConfig>("get_hotkey_config").then(setHotkey).catch(() => {});
    invoke<boolean>("autostart_status").then(setAutostart).catch(() => {});
    invoke<OutputPrefs>("get_output_prefs").then(setOutput).catch(() => {});
    invoke<WritingPrefs>("get_writing_prefs").then(setWriting).catch(() => {});
    invoke<AppMode[]>("get_app_modes").then(setAppModes).catch(() => {});
    invoke<Snippet[]>("get_snippets").then(setSnippets).catch(() => {});
    invoke<PostprocessPrefs>("get_postprocess_prefs").then(setPostprocess).catch(() => {});
    invoke<AppBehaviorPrefs>("get_app_behavior").then(setAppBehavior).catch(() => {});
    invoke<HistoryPrefs>("get_history_prefs")
      .then(setHistoryPrefs)
      .catch((e) => setError(String(e)));
    invoke<boolean>("get_update_silent").then(setSilentUpdate).catch(() => {});
    invoke<ThemeMode>("get_theme")
      .then((th) => applyThemeLocal(th === "light" ? "light" : "dark"))
      .catch(() => {});
    invoke<UiMode>("get_ui_mode")
      .then((mode) => {
        if (!uiModeTouched.current) {
          applyUiModeLocal(mode === "expert" ? "expert" : "simple");
        }
      })
      .catch(() => {});
  }, [applyThemeLocal, applyUiModeLocal]);

  const refreshModels = useCallback(() => {
    invoke<ModelStatus[]>("list_models").then(setModels).catch(() => {});
  }, []);

  const refreshFileJobs = useCallback(() => {
    invoke<FileJob[]>("get_file_jobs")
      .then((jobs) => {
        if (!Array.isArray(jobs)) return;
        setFileJobs((prev) => {
          const ids = new Set(jobs.map((job) => job.id));
          const newest = jobs.length ? Math.max(...jobs.map((job) => job.id)) : 0;
          return mergeFileJobs(prev, jobs).filter(
            (job) => ids.has(job.id) || job.id > newest,
          );
        });
      })
      .catch(() => {});
  }, []);

  const refreshHistory = useCallback(() => {
    // Several history-updated events can overlap; only the newest refresh may
    // replace rows, pagination and stats (an older response must not erase a
    // transcript that just arrived).
    const seq = ++historyRefreshSeq.current;
    invoke<HistoryEntry[]>("list_history", { limit: 100, offset: 0 })
      .then((list) => {
        if (seq !== historyRefreshSeq.current) return;
        const rows = Array.isArray(list) ? list : [];
        setHistory(rows);
        setHistoryHasMore(rows.length === 100);
        if (rows.length > 0) {
          setTranscript((prev) => prev || rows[0].text);
        }
      })
      .catch((e) => {
        if (seq === historyRefreshSeq.current) setError(String(e));
      });
    invoke<HistoryStats>("get_history_stats")
      .then((next) => {
        if (seq === historyRefreshSeq.current && next) setStats(next);
      })
      .catch(() => {});
  }, []);

  const mergeHistoryEntry = useCallback((entry: HistoryEntry) => {
    setHistory((prev) => {
      const exists = prev.some((item) => item.id === entry.id);
      return exists
        ? prev.map((item) => (item.id === entry.id ? entry : item))
        : [entry, ...prev];
    });
  }, []);

  const removeHistoryEntry = useCallback((id: string) => {
    setHistory((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const loadMoreHistory = useCallback(() => {
    if (historyLoadingMore || !historyHasMore) return;
    const seq = historyRefreshSeq.current;
    setHistoryLoadingMore(true);
    invoke<HistoryEntry[]>("list_history", { limit: 100, offset: history.length })
      .then((more) => {
        if (seq !== historyRefreshSeq.current) return;
        const rows = Array.isArray(more) ? more : [];
        setHistory((prev) => {
          const seen = new Set(prev.map((entry) => entry.id));
          return [...prev, ...rows.filter((entry) => !seen.has(entry.id))];
        });
        setHistoryHasMore(rows.length === 100);
      })
      .catch(() => {})
      .finally(() => setHistoryLoadingMore(false));
  }, [history.length, historyHasMore, historyLoadingMore]);

  const refreshDiagnostics = useCallback(() => {
    invoke<Diagnostics>("get_diagnostics").then(setDiagnostics).catch(() => {});
  }, []);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
    refreshSettings();
    refreshModels();
    refreshHistory();
    refreshDiagnostics();
    invoke<{ version: string }>("app_info")
      .then((i) => setVersion(i.version))
      .catch(() => {});
    invoke<string | null>("get_available_update")
      .then((v) => setAvailableUpdate(v ?? null))
      .catch(() => {});
    invoke("check_updates_now", { force: false }).catch(() => {});
    invoke<OnboardingState>("get_onboarding_state")
      .then((o) => {
        if (!o.onboarded) setNotice({ kind: "welcome", version: o.version });
        else if (o.show_whats_new && o.last_seen_version !== o.version)
          setNotice({ kind: "whatsnew", version: o.version });
      })
      .catch(() => {});
  }, [refreshSettings, refreshModels, refreshHistory, refreshDiagnostics]);

  useEffect(() => {
    let disposed = false;
    let eventSeen = false;
    invoke<{ state?: string } | null>("meeting_status")
      .then((status) => {
        if (!disposed && !eventSeen && status?.state) setMeetingState(status.state);
      })
      .catch(() => {});
    const unUpdated = listen<{ state?: string }>("meeting-updated", (event) => {
      if (disposed) return;
      eventSeen = true;
      if (event.payload?.state) setMeetingState(event.payload.state);
    });
    const unFinished = listen("meeting-finished", () => {
      if (disposed) return;
      eventSeen = true;
      setMeetingState("idle");
    });
    return () => {
      disposed = true;
      void unUpdated.then((off) => off());
      void unFinished.then((off) => off());
    };
  }, []);

  useEffect(() => {
    const uns = [
      listen<MicLevel>("mic-level", (e) => setLevel(e.payload)),
      listen<string>("capture-state", (e) => {
        if (e.payload === "recording") {
          setRecording(true);
          setTranscribing(false);
          setError("");
        } else if (e.payload === "transcribing") {
          setRecording(false);
          setTranscribing(true);
        } else {
          setRecording(false);
          setTranscribing(false);
        }
      }),
      listen<string>("capture-error", (e) => {
        setError(e.payload);
        setRecording(false);
        setTranscribing(false);
      }),
      listen("streaming-audio-truncated", () => {
        setError(t("warnings.audio_truncated"));
      }),
      listen<number>("file-transcribe-warning", (e) => {
        setError(t("warnings.file_decode", { count: e.payload }));
      }),
      listen<string>("update-available", (e) => {
        setAvailableUpdate(e.payload);
        setUpdateInstalling(false);
        setUpdateError("");
      }),
      listen("update-available-cleared", () => {
        setAvailableUpdate(null);
        setUpdateInstalling(false);
      }),
      listen<{ text: string }>("transcript-ready", (e) => {
        setTranscript(e.payload.text.trim() === "" ? "" : e.payload.text);
        setTranscribing(false);
        refreshHistory();
      }),
      listen<string>("transcribe-error", (e) => {
        setError(e.payload);
        setTranscribing(false);
      }),
      listen<string>("paste-error", (e) => setError(e.payload)),
      listen("models-refresh", refreshModels),
      // A hotkey capture whose new combination did not register is rolled
      // back to the previous set on the backend: show that set again (#685).
      listen("hotkey-config", () => {
        invoke<HotkeyConfig>("get_hotkey_config").then(setHotkey).catch(() => {});
      }),
      listen<{ id: string; downloaded: number; total?: number }>("model-download-progress", (e) => {
        setModels((prev) =>
          prev.map((m) =>
            m.id === e.payload.id
              ? {
                  ...m,
                  downloading: true,
                  downloaded_bytes: e.payload.downloaded,
                  size: e.payload.total && e.payload.total > 0 ? e.payload.total : m.size,
                }
              : m,
          ),
        );
      }),
      listen("history-updated", refreshHistory),
      listen<FileJob>("file-job-updated", (event) => {
        const job = event.payload;
        if (!job) return;
        setFileJobs((prev) => mergeFileJobs(prev, [job]));
        if (job.status === "done" || job.status === "cancelled") {
          refreshHistory();
        }
        if (job.status === "done") {
          onFileTranscribed?.(job.history_id ?? undefined);
        }
      }),
      listen("settings-changed", refreshSettings),
      listen<string>("theme-changed", (e) => {
        applyThemeLocal(e.payload === "light" ? "light" : "dark");
      }),
      listen<string>("ui-mode-changed", (e) => {
        applyUiModeLocal(e.payload === "expert" ? "expert" : "simple");
      }),
    ];
    refreshFileJobs();
    return () => {
      uns.forEach((u) => u.then((f) => f()));
    };
  }, [
    applyThemeLocal,
    applyUiModeLocal,
    onFileTranscribed,
    refreshFileJobs,
    refreshHistory,
    refreshModels,
    refreshSettings,
    t,
  ]);

  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "drop" && e.payload.paths.length > 0) {
        setFileEnqueueing(true);
        setError("");
        Promise.all(
          e.payload.paths.map((path) =>
            invoke<FileJob>("enqueue_file_transcription", { path }),
          ),
        )
          .then(() => refreshFileJobs())
          .catch((err) => setError(String(err)))
          .finally(() => setFileEnqueueing(false));
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, [refreshFileJobs]);

  const setTheme = useCallback(
    (next: ThemeMode) => {
      applyThemeLocal(next);
      invoke("set_theme", { theme: next }).catch(() => {});
    },
    [applyThemeLocal],
  );

  const setUiMode = useCallback(
    (next: UiMode) => {
      uiModeTouched.current = true;
      applyUiModeLocal(next);
      invoke("set_ui_mode", { mode: next }).catch(() => {});
    },
    [applyUiModeLocal],
  );

  const saveHotkey = useCallback(
    (next: HotkeyConfig) => {
      const prev = hotkey;
      setHotkey(next);
      invoke("set_hotkey_config", { config: next }).catch((e) => {
        setHotkey(prev);
        setError(String(e));
      });
    },
    [hotkey],
  );

  const saveAudio = useCallback(
    (patch: Partial<AudioPrefs>) => {
      if (!audio) {
        // Never send defaults before the group has loaded: one early click
        // would overwrite the user's devices, private apps and other prefs.
        invoke<AudioPrefs>("get_audio_prefs")
          .then((loaded) => {
            const next = { ...loaded, ...patch };
            setAudio(next);
            invoke("set_audio_prefs", next).catch((e) => {
              setAudio(loaded);
              setError(String(e));
            });
          })
          .catch((e) => setError(String(e)));
        return;
      }
      const prev = audio;
      const next: AudioPrefs = {
        mic_device: patch.mic_device !== undefined ? patch.mic_device : audio?.mic_device ?? null,
        mic_priority:
          patch.mic_priority !== undefined ? patch.mic_priority : audio?.mic_priority ?? [],
        channel: patch.channel !== undefined ? patch.channel : audio?.channel ?? "Mix",
        source: patch.source !== undefined ? patch.source : audio?.source ?? "mic",
        input_gain: patch.input_gain !== undefined ? patch.input_gain : audio?.input_gain ?? 1,
        input_gain_auto:
          patch.input_gain_auto !== undefined
            ? patch.input_gain_auto
            : audio?.input_gain_auto ?? true,
        vad_sensitivity:
          patch.vad_sensitivity !== undefined ? patch.vad_sensitivity : audio?.vad_sensitivity ?? "normal",
        audio_feedback:
          patch.audio_feedback !== undefined ? patch.audio_feedback : audio?.audio_feedback ?? false,
        audio_feedback_volume:
          patch.audio_feedback_volume !== undefined
            ? patch.audio_feedback_volume
            : audio?.audio_feedback_volume ?? 60,
        audio_feedback_theme:
          patch.audio_feedback_theme !== undefined
            ? patch.audio_feedback_theme
            : audio?.audio_feedback_theme ?? "soft",
        always_on_microphone:
          patch.always_on_microphone !== undefined
            ? patch.always_on_microphone
            : audio?.always_on_microphone ?? false,
        mute_while_recording:
          patch.mute_while_recording !== undefined
            ? patch.mute_while_recording
            : audio?.mute_while_recording ?? false,
        duck_volume:
          patch.duck_volume !== undefined
            ? patch.duck_volume
            : audio?.duck_volume ?? 100,
        hold_space_mute:
          patch.hold_space_mute !== undefined
            ? patch.hold_space_mute
            : audio?.hold_space_mute ?? true,
        private_apps:
          patch.private_apps !== undefined
            ? patch.private_apps
            : audio?.private_apps ?? [],
        pause_media_while_recording:
          patch.pause_media_while_recording !== undefined
            ? patch.pause_media_while_recording
            : audio?.pause_media_while_recording ?? false,
        output_device:
          patch.output_device !== undefined ? patch.output_device : audio?.output_device ?? null,
        extra_recording_buffer_ms:
          patch.extra_recording_buffer_ms !== undefined
            ? patch.extra_recording_buffer_ms
            : audio?.extra_recording_buffer_ms ?? 0,
        pre_roll_ms:
          patch.pre_roll_ms !== undefined ? patch.pre_roll_ms : audio?.pre_roll_ms ?? 500,
        auto_stop_silence_ms:
          patch.auto_stop_silence_ms !== undefined
            ? patch.auto_stop_silence_ms
            : audio?.auto_stop_silence_ms ?? 5000,
        vad_enabled:
          patch.vad_enabled !== undefined ? patch.vad_enabled : audio?.vad_enabled ?? true,
        vad_backend:
          patch.vad_backend !== undefined ? patch.vad_backend : audio?.vad_backend ?? "auto",
        model_unload_timeout_secs:
          patch.model_unload_timeout_secs !== undefined
            ? patch.model_unload_timeout_secs
            : audio?.model_unload_timeout_secs ?? 300,
        model_keep_loaded:
          patch.model_keep_loaded !== undefined
            ? patch.model_keep_loaded
            : audio?.model_keep_loaded ?? false,
        preload_model:
          patch.preload_model !== undefined
            ? patch.preload_model
            : audio?.preload_model ?? true,
        overlay_enabled:
          patch.overlay_enabled !== undefined
            ? patch.overlay_enabled
            : audio?.overlay_enabled ?? true,
      };
      setAudio(next);
      invoke("set_audio_prefs", {
        mic_device: next.mic_device,
        mic_priority: next.mic_priority,
        channel: next.channel,
        source: next.source,
        input_gain: next.input_gain,
        input_gain_auto: next.input_gain_auto,
        vad_sensitivity: next.vad_sensitivity,
        audio_feedback: next.audio_feedback,
        audio_feedback_volume: next.audio_feedback_volume,
        audio_feedback_theme: next.audio_feedback_theme,
        always_on_microphone: next.always_on_microphone,
        mute_while_recording: next.mute_while_recording,
        duck_volume: next.duck_volume,
        private_apps: next.private_apps,
        hold_space_mute: next.hold_space_mute,
        pause_media_while_recording: next.pause_media_while_recording,
        output_device: next.output_device,
        extra_recording_buffer_ms: next.extra_recording_buffer_ms,
        pre_roll_ms: next.pre_roll_ms,
        auto_stop_silence_ms: next.auto_stop_silence_ms,
        vad_enabled: next.vad_enabled,
        vad_backend: next.vad_backend,
        model_unload_timeout_secs: next.model_unload_timeout_secs,
        model_keep_loaded: next.model_keep_loaded,
        preload_model: next.preload_model,
        overlay_enabled: next.overlay_enabled,
      }).catch((e) => {
        setAudio((curr) => (curr === next ? prev : curr));
        setError(String(e));
      });
    },
    [audio],
  );

  const saveOutput = useCallback(
    (patch: Partial<OutputPrefs>) => {
      if (!output) {
        invoke<OutputPrefs>("get_output_prefs")
          .then((loaded) => {
            const next = { ...loaded, ...patch };
            setOutput(next);
            invoke("set_output_prefs", next).catch((e) => {
              setOutput(loaded);
              setError(String(e));
            });
          })
          .catch((e) => setError(String(e)));
        return;
      }
      const prev = output;
      const base: OutputPrefs = output ?? {
        paste_method: "clipboard",
        paste_fallback_app: "",
        auto_submit: false,
        auto_submit_key: "enter",
        translate_to_english: false,
        translate_to: "en",
        translate_from: "auto",
        translate_style: "neutral",
        translate_selection_replace: false,
        dictation_language: "auto",
        allow_remote_translate_fallback: false,
        paste_delay_ms: 0,
        paste_delay_after_ms: 800,
        clipboard_handling: "restore",
        terminal_direct: true,
        streaming_dictation: false,
        copy_only: false,
        insertion_whitelist: "edit, richedit20w, richedit50w",
        insertion_verify_after_write: true,
        insertion_on_unverifiable: "clipboard",
      };
      const next = { ...base, ...patch };
      setOutput(next);
      invoke("set_output_prefs", next).catch((e) => {
        setOutput((curr) => (curr === next ? prev : curr));
        setError(String(e));
      });
    },
    [output],
  );

  const saveWriting = useCallback(
    (patch: Partial<WritingPrefs>) => {
      if (!writing) {
        invoke<WritingPrefs>("get_writing_prefs")
          .then((loaded) => {
            const next = { ...loaded, ...patch };
            setWriting(next);
            invoke("set_writing_prefs", next).catch((e) => {
              setWriting(loaded);
              setError(String(e));
            });
          })
          .catch((e) => setError(String(e)));
        return;
      }
      const prev = writing;
      const base: WritingPrefs = writing ?? {
        custom_words: [],
        profile_first_name: "",
        profile_email: "",
        remove_fillers: true,
        stop_word: "",
        custom_filler_words: [],
        word_correction_threshold: 0.18,
        vocabulary_bias: "normal",
        long_form_chunking: true,
        chunk_overlap_secs: 1,
        trailing_space: false,
        final_period: false,
        sentence_newline: false,
        auto_capitalize: false,
        yo_to_e: false,
        number_style: "as_spoken",
        profanity_filter: false,
        preview_before_insert: false,
        live_editor: false,
        reconcile_tail_words: 6,
        auto_route: false,
        island_position: "bottom",
        island_margin_px: 52,
        island_scale: "normal",
        context_enabled: false,
        context_roots: [],
        context_at_prefix: true,
        voice_commands: true,
        assistant_voice_commands: true,
        post_transcript_hook: "",
        post_transcript_hook_timeout_ms: 5000,
      };
      const next = { ...base, ...patch };
      setWriting(next);
      invoke("set_writing_prefs", next).catch((e) => {
        setWriting((curr) => (curr === next ? prev : curr));
        setError(String(e));
      });
    },
    [writing],
  );

  const saveAppBehavior = useCallback(
    (patch: Partial<AppBehaviorPrefs>) => {
      const apply = (base: AppBehaviorPrefs) => {
        const next = { ...base, ...patch };
        setAppBehavior(next);
        invoke("set_app_behavior", next)
          .then(() => {
            if (patch.status_file !== undefined) setStatusFileError("");
          })
          .catch((e) => {
            setError(String(e));
            if (patch.status_file !== undefined) setStatusFileError(String(e));
            setAppBehavior(base);
          });
      };
      if (appBehavior) {
        apply(appBehavior);
        return;
      }
      // Do not send defaults for a settings group that has not loaded yet:
      // they could re-enable a disabled Labs feature.
      invoke<AppBehaviorPrefs>("get_app_behavior")
        .then(apply)
        .catch((e) => {
          if (patch.status_file !== undefined) setStatusFileError(String(e));
        });
    },
    [appBehavior],
  );

  const saveAppModes = useCallback(
    (next: AppMode[]) => {
      const prev = appModes;
      setAppModes(next);
      invoke("set_app_modes", { modes: next }).catch((e) => {
        setAppModes((curr) => (curr === next ? prev : curr));
        setError(String(e));
      });
    },
    [appModes],
  );

  const saveSnippets = useCallback(
    (next: Snippet[]) => {
      const prev = snippets;
      setSnippets(next);
      invoke("set_snippets", { snippets: next }).catch((e) => {
        setSnippets((curr) => (curr === next ? prev : curr));
        setError(String(e));
      });
    },
    [snippets],
  );

  const savePostprocess = useCallback(
    (patch: Partial<PostprocessPrefs>) => {
      if (!postprocess) {
        invoke<PostprocessPrefs>("get_postprocess_prefs")
          .then((loaded) => {
            const next = { ...loaded, ...patch };
            setPostprocess(next);
            const { has_api_key: _hasKey, ...payload } = next;
            invoke("set_postprocess_prefs", payload).catch((e) => {
              setPostprocess(loaded);
              setError(String(e));
            });
          })
          .catch((e) => setError(String(e)));
        return;
      }
      const prev = postprocess;
      const base: PostprocessPrefs = postprocess ?? {
        enabled: false,
        provider: "custom",
        url: "http://127.0.0.1:11434/v1/chat/completions",
        model: "qwen2.5:3b-instruct",
        style: "clean",
        profiles: [],
        prompts: [],
        api_key: "",
        has_api_key: false,
        fallback_enabled: false,
        fallback_provider: "openai",
        fallback_url: "",
        fallback_model: "",
        fallback_has_api_key: false,
        cleanup_skip_enabled: true,
        cleanup_skip_max_chars: 80,
        cleanup_keep_paragraphs: true,
        cleanup_keep_bullets: true,
        cleanup_budget_dictation_ms: 20000,
        cleanup_budget_command_ms: 60000,
        cleanup_budget_long_ms: 180000,
        cleanup_warmup: true,
      };
      const next = { ...base, ...patch };
      setPostprocess(next);
      const { has_api_key: _hasKey, ...payload } = next;
      invoke("set_postprocess_prefs", payload).catch((e) => {
        setPostprocess((curr) => (curr === next ? prev : curr));
        setError(String(e));
      });
    },
    [postprocess],
  );

  const saveHistoryPrefs = useCallback(
    (patch: Partial<HistoryPrefs>) => {
      if (!historyPrefs) {
        return invoke<HistoryPrefs>("get_history_prefs")
          .then((loaded) => {
            const next = { ...loaded, ...patch };
            setHistoryPrefs(next);
            return invoke("set_history_prefs", next)
              .then(() => refreshHistory())
              .catch((e) => {
                setHistoryPrefs(loaded);
                setError(String(e));
              });
          })
          .catch((e) => {
            setError(String(e));
          });
      }
      const prev = historyPrefs;
      const base: HistoryPrefs = historyPrefs ?? {
        history_limit: null,
        retention_days: null,
        save_dictation_audio: true,
        audio_storage_limit_mb: 0,
        save_history: true,
      };
      const next = { ...base, ...patch };
      setHistoryPrefs(next);
      return invoke("set_history_prefs", next)
        .then(() => {
          refreshHistory();
        })
        .catch((e) => {
          setHistoryPrefs((curr) => (curr === next ? prev : curr));
          setError(String(e));
        });
    },
    [historyPrefs, refreshHistory],
  );

  const toggleAutostart = useCallback(() => {
    invoke("autostart_set", { enable: !autostart })
      .then(() => setAutostart(!autostart))
      .catch((e) => setError(String(e)));
  }, [autostart]);

  const exportSettings = useCallback(async () => {
    try {
      const path = await save({
        defaultPath: "voicedeck-settings.json",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (typeof path !== "string") return;
      await invoke("export_settings_bundle", { path });
      setError("");
      setBackupStatus(t("backup.exported"));
    } catch (err) {
      setError(String(err));
    }
  }, [t]);

  const importSettings = useCallback(async () => {
    try {
      const path = await open({
        multiple: false,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (typeof path !== "string") return;
      const result = await invoke<{
        applied: number;
        skipped: string[];
        needs_restart: boolean;
        restart_reason: string[];
      }>("import_settings_bundle", { path });
      refreshSettings();
      let status = result.needs_restart
        ? t("backup.imported_restart", { count: result.applied })
        : t("backup.imported", { count: result.applied });
      if (result.skipped.length > 0) {
        status += " " + t("backup.imported_skipped_hook");
      }
      setBackupStatus(status);
    } catch (err) {
      setError(String(err));
    }
  }, [refreshSettings, t]);

  const pickAudioFile = useCallback(async () => {
    try {
      const picked = await open({
        multiple: true,
        filters: [
          {
            name: "Audio",
            extensions: [
              "wav",
              "mp3",
              "m4a",
              "flac",
              "ogg",
              "opus",
              "webm",
              "mp4",
              "mov",
              "aac",
              "wma",
              "aiff",
              "aif",
              "caf",
              "mkv",
            ],
          },
        ],
      });
      const paths = Array.isArray(picked)
        ? picked.filter((value): value is string => typeof value === "string")
        : typeof picked === "string"
          ? [picked]
          : [];
      if (paths.length === 0) return;
      setFileEnqueueing(true);
      setError("");
      const failures: string[] = [];
      for (const path of paths) {
        try {
          await invoke<FileJob>("enqueue_file_transcription", { path });
        } catch (err) {
          failures.push(`${path}: ${String(err)}`);
        }
      }
      refreshFileJobs();
      if (failures.length > 0) setError(failures.join("; "));
    } catch (err) {
      setError(String(err));
    } finally {
      setFileEnqueueing(false);
    }
  }, [refreshFileJobs]);

  const cancelFileJob = useCallback(
    async (id: number) => {
      try {
        const job = await invoke<FileJob>("cancel_file_job", { id });
        setFileJobs((prev) => mergeFileJobs(prev, [job]));
      } catch (err) {
        setError(String(err));
      }
    },
    [],
  );

  const dismissNotice = useCallback(() => {
    if (!notice) return;
    invoke("set_onboarding_done", { version: notice.version }).catch(() => {});
    setNotice(null);
  }, [notice]);

  const showWhatsNew = useCallback(() => {
    invoke<OnboardingState>("get_onboarding_state")
      .then((o) => setNotice({ kind: "whatsnew", version: o.version }))
      .catch(() => {});
  }, []);

  const installAvailableUpdate = useCallback(async () => {
    setUpdateInstalling(true);
    setUpdateError("");
    try {
      await invoke("install_available_update");
    } catch (e) {
      setUpdateInstalling(false);
      setUpdateError(String(e));
    }
  }, []);

  const activeModel = models.find((m) => m.active) ?? null;
  const fileBusy =
    fileEnqueueing ||
    fileJobs.some((job) => job.status === "queued" || job.status === "running");
  const phase = fileBusy
    ? t("status.files")
    : recording
      ? t("status.recording")
      : transcribing
        ? t("status.transcribing")
        : t("status.ready");

  return {
    t,
    i18n,
    theme,
    setTheme,
    uiMode,
    setUiMode,
    meetingState,
    recording,
    transcribing,
    fileBusy,
    fileEnqueueing,
    fileJobs,
    phase,
    transcript,
    error,
    statusFileError,
    setError,
    level,
    mics,
    audio,
    saveAudio,
    hotkey,
    saveHotkey,
    autostart,
    toggleAutostart,
    output,
    saveOutput,
    writing,
    saveWriting,
    appModes,
    saveAppModes,
    snippets,
    saveSnippets,
    postprocess,
    savePostprocess,
    models,
    activeModel,
    refreshModels,
    history,
    historyHasMore,
    historyLoadingMore,
    loadMoreHistory,
    stats,
    refreshHistory,
    mergeHistoryEntry,
    removeHistoryEntry,
    refreshSettings,
    historyPrefs,
    saveHistoryPrefs,
    diagnostics,
    refreshDiagnostics,
    silentUpdate,
    setSilentUpdate,
    appBehavior,
    saveAppBehavior,
    notice,
    showWhatsNew,
    dismissNotice,
    version,
    availableUpdate,
    updateInstalling,
    updateError,
    installAvailableUpdate,
    pickAudioFile,
    cancelFileJob,
    exportSettings,
    importSettings,
    backupStatus,
  };
}
