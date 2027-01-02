import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Download, FolderOpen, Plus, RefreshCw, RotateCw, Send, Sparkles, Trash2, Upload, X } from "lucide-react";
import { Segmented, Switch } from "./UiControls";
import { StyleOptions } from "./StyleOptions";
import { ImportHubCard } from "./ImportHubCard";
import { BUILTIN_STYLES } from "../lib/styles";
import { writeClipboardText } from "../lib/clipboard";
import { HintLabel } from "./SettingsPrimitives";
import { LearningCard, WordWizard } from "./WordWizard";
import { OutputPipelineCard } from "./OutputPipelineCard";
import type {
  AiStatus,
  AppMode,
  HistoryStats,
  ProviderPreset,
  Snippet,
  TermSet,
} from "../types";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";

type DeckState = ReturnType<typeof useVoiceDeck>;

interface LoopbackState {
  enabled: boolean;
  port: number;
  running: boolean;
  token: string;
  mcp_enabled: boolean;
  mcp_allow_control: boolean;
  save_history: boolean;
}


export { InputOutputTab } from "./InputOutputTab";

export function RulesTab({ deck }: { deck: DeckState }) {
  const { i18n } = useTranslation();
  const { t, writing, saveWriting, appModes, saveAppModes, snippets, saveSnippets, postprocess, savePostprocess } =
    deck;
  const [aiStatus, setAiStatus] = useState<AiStatus | null>(null);
  const [wordMeta, setWordMeta] = useState<Record<string, import("../types").WordMeta>>({});
  const [cleanupModel, setCleanupModel] = useState<import("../types").CleanupModelStatus | null>(null);
  const [cleanupCheck, setCleanupCheck] = useState<"idle" | "busy" | "current">("idle");
  const [cleanupChecked, setCleanupChecked] = useState("");
  const [aiBlocked, setAiBlocked] = useState<{ reason?: string } | null>(null);
  const [assistantDelivery, setAssistantDelivery] = useState("auto");
  const [cleanupLimit, setCleanupLimit] = useState("80");
  const refreshAi = () =>
    invoke<AiStatus>("get_ai_status").then(setAiStatus).catch(() => {});
  useEffect(() => {
    refreshAi();
    invoke<string>("get_assistant_delivery")
      .then((value) => setAssistantDelivery(value === "insert" || value === "panel" ? value : "auto"))
      .catch(() => {});
    try {
      const pending = sessionStorage.getItem("vd-ai-blocked");
      if (pending) {
        sessionStorage.removeItem("vd-ai-blocked");
        const parsed = JSON.parse(pending) as {
          reason?: string;
          saved_at?: number;
        };
        if (!parsed.saved_at || Date.now() - parsed.saved_at < 15_000) {
          setAiBlocked(parsed);
        }
      }
    } catch {
      // Storage can be unavailable in a restricted webview.
    }
    const listeners = [
      listen<{ reason?: string }>("ai-request-blocked", (event) => {
        try {
          sessionStorage.removeItem("vd-ai-blocked");
        } catch {
          // ignore storage errors
        }
        setAiBlocked(event.payload);
        refreshAi();
      }),
      listen("settings-changed", refreshAi),
    ];
    return () => {
      for (const listener of listeners) {
        void listener.then((unlisten) => unlisten());
      }
    };
  }, []);
  useEffect(() => {
    if (!aiBlocked) return;
    const target =
      aiBlocked.reason === "cloud_consent"
        ? "ai-cloud-consent"
        : aiBlocked.reason === "commands"
          ? "ai-commands"
          : "ai-master";
    if (target === "ai-cloud-consent" && !aiStatus?.cloud_remote) return;
    const element =
      document.getElementById(target) ?? document.getElementById("ai-master");
    element?.scrollIntoView({ block: "center" });
    const timer = setTimeout(() => setAiBlocked(null), 10_000);
    return () => clearTimeout(timer);
  }, [aiBlocked, aiStatus?.cloud_remote]);
  const aiMaster = aiStatus?.master ?? !!postprocess?.enabled;
  const cloudScope =
    aiStatus?.cloud_consent === "always"
      ? "always"
      : aiStatus?.cloud_consent === "session"
        ? "session"
        : "never";
  const saveCloud = (scope: "never" | "session" | "always") => {
    invoke("set_cloud_consent", { scope })
      .then(refreshAi)
      .catch(() => {});
  };
  const saveAi = (patch: { enabled?: boolean; polish?: boolean; commands?: boolean }) => {
    invoke("set_ai_prefs", {
      enabled: patch.enabled ?? aiMaster,
      polish: patch.polish ?? aiStatus?.polish ?? true,
      commands: patch.commands ?? aiStatus?.commands ?? true,
    })
      .then(refreshAi)
      .catch(() => {});
  };
  const [newWord, setNewWord] = useState("");
  const [dictStatus, setDictStatus] = useState("");
  const [dictPreview, setDictPreview] = useState<{
    path: string;
    preview: {
      terms: number;
      replacements: number;
      fillers: number;
      dismissed: number;
      snippets: number;
      prompts: number;
      total: number;
      fresh: number;
      conflicts: number;
    };
  } | null>(null);
  const [dictUndoAvailable, setDictUndoAvailable] = useState(false);
  const [termSets, setTermSets] = useState<TermSet[]>([]);
  const [newFiller, setNewFiller] = useState("");
  const [thresholdInput, setThresholdInput] = useState(
    String(writing?.word_correction_threshold ?? 0.18),
  );
  const [suggestions, setSuggestions] = useState<{ word: string; count: number }[]>([]);
  const [punctRules, setPunctRules] = useState<{ from: string; to: string }[]>([]);
  const [profileName, setProfileName] = useState(writing?.profile_first_name ?? "");
  const [profileEmail, setProfileEmail] = useState(writing?.profile_email ?? "");
  // #688: a blur before the stored prefs arrive must not write the empty
  // defaults over them, and an arriving document must not clobber what the
  // user already typed.
  const nameEdited = useRef(false);
  const emailEdited = useRef(false);
  const thresholdEdited = useRef(false);
  useEffect(() => {
    if (!nameEdited.current) setProfileName(writing?.profile_first_name ?? "");
    if (!emailEdited.current) setProfileEmail(writing?.profile_email ?? "");
  }, [writing?.profile_first_name, writing?.profile_email]);
  useEffect(() => {
    if (!thresholdEdited.current) {
      setThresholdInput(String(writing?.word_correction_threshold ?? 0.18));
    }
  }, [writing?.word_correction_threshold]);
  const [ppUrl, setPpUrl] = useState(postprocess?.url ?? "http://127.0.0.1:11434/v1/chat/completions");
  const [ppModel, setPpModel] = useState(postprocess?.model ?? "qwen2.5:3b-instruct");
  const [ppKey, setPpKey] = useState(postprocess?.api_key ?? "");
  const [fbProvider, setFbProvider] = useState(postprocess?.fallback_provider ?? "openai");
  const [fbUrl, setFbUrl] = useState(postprocess?.fallback_url ?? "");
  const [fbModel, setFbModel] = useState(postprocess?.fallback_model ?? "");
  const [fbKey, setFbKey] = useState("");
  const [hookCmd, setHookCmd] = useState(writing?.post_transcript_hook ?? "");
  const [hookTimeout, setHookTimeout] = useState(writing?.post_transcript_hook_timeout_ms ?? 5000);
  const [presets, setPresets] = useState<ProviderPreset[]>([]);

  useEffect(() => {
    invoke<ProviderPreset[]>("postprocess_providers")
      .then((list) => setPresets(Array.isArray(list) ? list : []))
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (writing) {
      setHookCmd(writing.post_transcript_hook ?? "");
      setHookTimeout(writing.post_transcript_hook_timeout_ms ?? 5000);
    }
  }, [writing]);

  const saveHook = () => {
    // Never write the local drafts before the stored preferences arrived: an
    // early blur would overwrite the saved hook with the empty default (#688).
    if (!writing) return;
    saveWriting({
      post_transcript_hook: hookCmd.trim(),
      post_transcript_hook_timeout_ms: Math.min(30000, Math.max(500, hookTimeout || 5000)),
    });
  };

  useEffect(() => {
    if (postprocess) {
      setCleanupLimit(String(postprocess.cleanup_skip_max_chars ?? 80));
      setPpUrl(postprocess.url || "http://127.0.0.1:11434/v1/chat/completions");
      setPpModel(postprocess.model || "qwen2.5:3b-instruct");
      setPpKey(postprocess.api_key ?? "");
      setFbProvider(postprocess.fallback_provider || "openai");
      setFbUrl(postprocess.fallback_url || "");
      setFbModel(postprocess.fallback_model || "");
    }
  }, [postprocess]);

  const provider = postprocess?.provider ?? "custom";
  const profiles = postprocess?.profiles ?? [];
  const prompts = postprocess?.prompts ?? [];
  const [composerTone, setComposerTone] = useState("neutral");
  const [composerLength, setComposerLength] = useState("medium");
  const [composerFormat, setComposerFormat] = useState("paragraph");
  const builtinStyles = BUILTIN_STYLES;
  const applyProvider = (id: string) => {
    const preset = presets.find((p) => p.id === id);
    const saved = profiles.find((p) => p.id === id);
    const url = saved?.url || preset?.url || ppUrl;
    const model = saved?.model || preset?.model || ppModel;
    setPpUrl(url);
    setPpModel(model);
    const nextProfiles = [
      ...profiles.filter((p) => p.id !== id),
      { id, url, model },
    ];
    savePostprocess({ provider: id, url, model, profiles: nextProfiles });
  };
  const saveEndpoint = (patch: { url?: string; model?: string }) => {
    const url = patch.url ?? ppUrl;
    const model = patch.model ?? ppModel;
    const nextProfiles = [
      ...profiles.filter((p) => p.id !== provider),
      { id: provider, url, model },
    ];
    savePostprocess({ ...patch, profiles: nextProfiles });
  };
  const applyFallbackProvider = (id: string) => {
    const preset = presets.find((p) => p.id === id);
    const url = preset?.url ?? fbUrl;
    const model = preset?.model ?? fbModel;
    setFbProvider(id);
    setFbUrl(url);
    setFbModel(model);
    savePostprocess({ fallback_provider: id, fallback_url: url, fallback_model: model });
  };
  const toggleFallback = () => {
    const enabled = !(postprocess?.fallback_enabled ?? false);
    if (enabled) {
      const preset = presets.find((p) => p.id === fbProvider);
      const url = fbUrl || preset?.url || "https://api.openai.com/v1/chat/completions";
      const model = fbModel || preset?.model || "gpt-4o-mini";
      setFbUrl(url);
      setFbModel(model);
      savePostprocess({ fallback_enabled: true, fallback_url: url, fallback_model: model });
    } else {
      savePostprocess({ fallback_enabled: false });
    }
  };
  const updatePrompt = (id: string, patch: Partial<{ name: string; prompt: string }>) => {
    savePostprocess({
      prompts: prompts.map((p) => (p.id === id ? { ...p, ...patch } : p)),
    });
  };
  const addPrompt = () => {
    const id = `custom-${Date.now()}`;
    savePostprocess({
      prompts: [...prompts, { id, name: "My prompt", prompt: "" }],
      style: id,
    });
  };
  const addComposedPrompt = () => {
    invoke<string>("compose_prompt", {
      tone: composerTone,
      length: composerLength,
      format: composerFormat,
      language: "auto",
      ui: i18n.language,
    })
      .then((prompt) => {
        const id = `custom-${Date.now()}`;
        savePostprocess({
          prompts: [...prompts, { id, name: t("general.composed_prompt_name"), prompt }],
          style: id,
        });
      })
      .catch(() => {});
  };
  const removePrompt = (id: string) => {
    savePostprocess({
      prompts: prompts.filter((p) => p.id !== id),
      style: postprocess?.style === id ? "clean" : postprocess?.style ?? "clean",
    });
  };

  useEffect(() => {
    invoke<import("../types").CleanupModelStatus>("cleanup_model_status")
      .then(setCleanupModel)
      .catch(() => {});
  }, []);

  const checkCleanupUpdate = async () => {
    setCleanupCheck("busy");
    setCleanupChecked("");
    try {
      const updated = await invoke<string | null>("check_cleanup_update");
      setCleanupChecked(
        updated
          ? t("general.cleanup_updated", { version: updated })
          : t("general.cleanup_current"),
      );
      setCleanupCheck("current");
      invoke<import("../types").CleanupModelStatus>("cleanup_model_status")
        .then(setCleanupModel)
        .catch(() => {});
    } catch (e) {
      setCleanupCheck("idle");
      setCleanupChecked(String(e));
    }
  };

  useEffect(() => {
    invoke<Record<string, import("../types").WordMeta>>("get_word_meta")
      .then((meta) => setWordMeta(meta && typeof meta === "object" ? meta : {}))
      .catch(() => {});
  }, [writing?.custom_words]);

  useEffect(() => {
    invoke<TermSet[]>("get_term_sets")
      .then((sets) => setTermSets(Array.isArray(sets) ? sets : []))
      .catch(() => {});
  }, []);

  useEffect(() => {
    invoke<{ from: string; to: string }[]>("get_punctuation_rules")
      .then((rules) => setPunctRules(Array.isArray(rules) ? rules : []))
      .catch(() => {});
  }, []);

  useEffect(() => {
    invoke<{ word: string; count: number }[]>("get_vocabulary_suggestions", { limit: 10 })
      .then((list) => setSuggestions(Array.isArray(list) ? list : []))
      .catch(() => {});
  }, [writing?.custom_words]);

  const addSuggestion = (word: string) => {
    const current = writing?.custom_words ?? [];
    if (!current.includes(word)) {
      saveWriting({ custom_words: [...current, word] });
    }
    setSuggestions((prev) => prev.filter((x) => x.word !== word));
  };

  const dismissSuggestion = (word: string) => {
    invoke("dismiss_vocabulary_suggestion", { word }).catch(() => {});
    setSuggestions((prev) => prev.filter((x) => x.word !== word));
  };

  const addWord = () => {
    const w = newWord.trim();
    if (!w) return;
    const current = writing?.custom_words ?? [];
    if (!current.includes(w)) {
      saveWriting({ custom_words: [...current, w] });
    }
    setNewWord("");
  };

  const removeWord = (w: string) => {
    const current = writing?.custom_words ?? [];
    saveWriting({ custom_words: current.filter((x) => x !== w) });
  };

  // Ready-made term sets (#456): a toggle adds the missing words of a set
  // or removes all of them; matching is case-insensitive like the list.
  const termSetLabel = (id: string) =>
    id === "it_ru"
      ? t("general.term_set_it_ru")
      : id === "tech_en"
        ? t("general.term_set_tech_en")
        : id;
  const termSetActive = (set: TermSet) => {
    const current = new Set((writing?.custom_words ?? []).map((w) => w.toLowerCase()));
    return set.words.length > 0 && set.words.every((w) => current.has(w.toLowerCase()));
  };
  const toggleTermSet = (set: TermSet) => {
    const current = writing?.custom_words ?? [];
    const lower = new Set(set.words.map((w) => w.toLowerCase()));
    if (termSetActive(set)) {
      saveWriting({ custom_words: current.filter((w) => !lower.has(w.toLowerCase())) });
      return;
    }
    const present = new Set(current.map((w) => w.toLowerCase()));
    const missing = set.words.filter((w) => !present.has(w.toLowerCase()));
    saveWriting({ custom_words: [...current, ...missing] });
  };

  const exportDictionary = async () => {
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const path = await save({
        defaultPath: "voicedeck-dictionary.json",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (typeof path !== "string") return;
      const count = await invoke<number>("export_dict_bundle", { path });
      setDictStatus(t("general.dict_exported", { count }));
    } catch (err) {
      setDictStatus(String(err) || t("general.dict_failed"));
    }
  };

  const importDictionary = async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const path = await open({
        multiple: false,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (typeof path !== "string") return;
      const preview = await invoke<{
        terms: number;
        replacements: number;
        fillers: number;
        dismissed: number;
        snippets: number;
        prompts: number;
        total: number;
        fresh: number;
        conflicts: number;
      }>("preview_dict_import", { path });
      setDictPreview({ path, preview });
      setDictStatus("");
    } catch (err) {
      setDictPreview(null);
      setDictStatus(String(err) || t("general.dict_failed"));
    }
  };

  const applyDictionaryImport = async (path: string) => {
    try {
      const added = await invoke<{
        words: number;
        updated: number;
        fillers: number;
        dismissed: number;
        snippets: number;
        prompts: number;
        skipped: number;
      }>("import_dict_bundle", { path });
      const total =
        added.words +
        added.updated +
        added.fillers +
        added.dismissed +
        added.snippets +
        added.prompts;
      setDictStatus(t("general.dict_imported", { count: total }));
      setDictPreview(null);
      setDictUndoAvailable(true);
    } catch (err) {
      setDictPreview(null);
      setDictStatus(String(err) || t("general.dict_failed"));
    }
  };

  const undoDictionaryImport = async () => {
    try {
      const undone = await invoke<boolean>("undo_dict_import");
      setDictUndoAvailable(false);
      setDictStatus(undone ? t("general.dict_undone") : "");
    } catch (err) {
      setDictStatus(String(err) || t("general.dict_failed"));
    }
  };

  const addFiller = () => {
    const w = newFiller.trim();
    if (!w) return;
    const current = writing?.custom_filler_words ?? [];
    if (!current.some((x) => x.toLowerCase() === w.toLowerCase())) {
      saveWriting({ custom_filler_words: [...current, w] });
    }
    setNewFiller("");
  };

  const removeFiller = (w: string) => {
    const current = writing?.custom_filler_words ?? [];
    saveWriting({ custom_filler_words: current.filter((x) => x !== w) });
  };

  const commitThreshold = () => {
    // The stored prefs have not arrived yet: writing now would save the
    // 0.18 default over the user's value (#688).
    if (!writing) return;
    const value = Number(thresholdInput);
    if (!Number.isFinite(value)) {
      setThresholdInput(String(writing?.word_correction_threshold ?? 0.18));
      return;
    }
    const clamped = Math.max(0.05, Math.min(0.5, value));
    setThresholdInput(String(clamped));
    thresholdEdited.current = false;
    saveWriting({ word_correction_threshold: clamped });
  };

  const updateMode = (i: number, patch: Partial<AppMode>) =>
    saveAppModes(appModes.map((m, j) => (j === i ? { ...m, ...patch } : m)));

  const normalizeHostPattern = (raw: string): string => {
    let value = raw.trim().toLowerCase();
    if (!value) return "";
    if (value.startsWith("*.")) value = value.slice(2);
    try {
      const url = new URL(value.includes("://") ? value : `https://${value}`);
      return url.hostname.replace(/\.$/, "").toLowerCase();
    } catch {
      return "";
    }
  };
  const hostPatternMatches = (host: string, pattern: string) =>
    host === pattern || host.endsWith(`.${pattern}`);
  const domainPatternConflict = (modeIndex: number, patternIndex: number): string | null => {
    const source = appModes[modeIndex];
    if (!source || source.match_type !== "domain") return null;
    const host = normalizeHostPattern(source.host_patterns?.[patternIndex] ?? "");
    if (!host) return null;
    const sourceBundles = new Set(
      (source.bundle_ids ?? []).map((b) => b.trim().toLowerCase()).filter(Boolean),
    );
    type Candidate = {
      hostLen: number;
      pathLen: number;
      modeIndex: number;
      patternIndex: number;
      label: string;
    };
    let best: Candidate | null = null;
    appModes.forEach((mode, index) => {
      if (mode.match_type !== "domain") return;
      const bundles = new Set(
        (mode.bundle_ids ?? []).map((b) => b.trim().toLowerCase()).filter(Boolean),
      );
      if (
        sourceBundles.size > 0 &&
        bundles.size > 0 &&
        ![...sourceBundles].some((bundle) => bundles.has(bundle))
      ) {
        return;
      }
      const rawPrefix = (mode.path_prefix ?? "").trim().split(/[?#]/)[0].replace(/\/+$/, "");
      const pathLen = rawPrefix === "" || rawPrefix === "/" ? 0 : rawPrefix.length;
      (mode.host_patterns ?? []).forEach((rawPattern, pIndex) => {
        const pattern = normalizeHostPattern(rawPattern);
        if (!pattern || !hostPatternMatches(host, pattern)) return;
        const candidate: Candidate = {
          hostLen: pattern.length,
          pathLen,
          modeIndex: index,
          patternIndex: pIndex,
          label: `${pattern} (#${index + 1})`,
        };
        const better =
          !best ||
          candidate.hostLen > best.hostLen ||
          (candidate.hostLen === best.hostLen &&
            (candidate.pathLen > best.pathLen ||
              (candidate.pathLen === best.pathLen &&
                (candidate.modeIndex < best.modeIndex ||
                  (candidate.modeIndex === best.modeIndex &&
                    candidate.patternIndex < best.patternIndex)))));
        if (better) best = candidate;
      });
    });
    const winner = best as Candidate | null;
    if (!winner) return null;
    if (winner.modeIndex === modeIndex && winner.patternIndex === patternIndex) return null;
    return winner.label;
  };

  const updateSnippet = (i: number, patch: Partial<Snippet>) =>
    saveSnippets(snippets.map((sn, j) => (j === i ? { ...sn, ...patch } : sn)));

  // Local project context (#389): explicit opt-in roots with a live status.
  const [contextStatus, setContextStatus] = useState<import("../types").ContextStatus | null>(null);
  const [contextRootInput, setContextRootInput] = useState("");
  const contextRootsKey = (writing?.context_roots ?? []).join("|");
  useEffect(() => {
    invoke<import("../types").ContextStatus>("get_context_status")
      .then(setContextStatus)
      .catch(() => {});
  }, [writing?.context_enabled, contextRootsKey]);
  const addContextRoot = (raw?: string) => {
    const value = (raw ?? contextRootInput).trim();
    if (!value) return;
    const roots = writing?.context_roots ?? [];
    if (!roots.some((root) => root.toLowerCase() === value.toLowerCase())) {
      saveWriting({ context_roots: [...roots, value].slice(0, 8) });
    }
    setContextRootInput("");
  };
  const removeContextRoot = (root: string) =>
    saveWriting({ context_roots: (writing?.context_roots ?? []).filter((item) => item !== root) });
  const pickContextRoot = async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const dir = await open({ directory: true });
      if (typeof dir === "string" && dir) addContextRoot(dir);
    } catch {
      // The path field remains available when the native dialog is closed.
    }
  };

  return (
    <div className="space-y-4">
      <h1 className="text-lg font-bold tracking-tight m-0">{t("nav.rules")}</h1>

      <OutputPipelineCard />

      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 items-start">
        <div className="space-y-4">
          <div className="vd-card p-4 space-y-3 text-xs">
            <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("general.vocabulary")}
            </div>
            <div className="flex justify-between items-center">
              <HintLabel text={t("general.remove_fillers")} hint={t("general.hint_remove_fillers")} />
              <Switch label={t("general.remove_fillers")}
                checked={!!writing?.remove_fillers}
                onToggle={() => saveWriting({ remove_fillers: !(writing?.remove_fillers ?? false) })}
              />
            </div>
            <div className="space-y-1.5 pl-2 border-l" style={{ borderColor: "var(--vd-border)" }}>
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                <HintLabel
                  text={t("general.custom_fillers")}
                  hint={t("general.hint_custom_fillers")}
                />
              </div>
              <div className="flex flex-wrap gap-1.5">
                {(writing?.custom_filler_words ?? []).map((w) => (
                  <span key={w} className="vd-subcard px-2 py-0.5 inline-flex items-center gap-1.5">
                    <span>{w.includes("=>") ? w.replace("=>", "→") : w}</span>
                    <button
                      type="button"
                      onClick={() => removeFiller(w)}
                      className="bg-transparent border-0 p-0 cursor-pointer flex items-center"
                      style={{ color: "var(--vd-muted)" }}
                    >
                      <X size={12} />
                    </button>
                  </span>
                ))}
              </div>
              <div className="flex gap-2">
                <input
                  type="text"
                  className="vd-input flex-1"
                  placeholder={t("general.custom_fillers_hint")}
                  value={newFiller}
                  onChange={(e) => setNewFiller(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && addFiller()}
                />
                <button
                  type="button"
                  onClick={addFiller}
                  className="vd-btn-cta px-3"
                  aria-label={t("general.term_set_add")}
                >
                  <Plus size={13} />
                </button>
              </div>
            </div>
            <div className="flex justify-between items-center">
              <HintLabel text={t("general.word_correction_threshold")} hint={t("general.hint_word_threshold")} />
              <input
                type="number"
                min={0.05}
                max={0.5}
                step={0.01}
                className="vd-input mono w-24 text-right"
                value={thresholdInput}
                onChange={(e) => {
                  thresholdEdited.current = true;
                  setThresholdInput(e.target.value);
                }}
                onBlur={commitThreshold}
                onKeyDown={(e) => e.key === "Enter" && commitThreshold()}
              />
            </div>
            <div className="flex justify-between items-center gap-3">
              <HintLabel text={t("general.vocab_bias")} hint={t("general.hint_vocab_bias")} />
              <select
                className="vd-input text-[11px] w-32"
                aria-label={t("general.vocab_bias")}
                value={writing?.vocabulary_bias ?? "normal"}
                onChange={(e) => saveWriting({ vocabulary_bias: e.target.value })}
              >
                <option value="off">{t("general.vocab_bias_off")}</option>
                <option value="normal">{t("general.vocab_bias_normal")}</option>
                <option value="strong">{t("general.vocab_bias_strong")}</option>
              </select>
            </div>
            <div className="flex justify-between items-center">
              <HintLabel text={t("general.long_form")} hint={t("general.hint_long_form")} />
              <Switch label={t("general.long_form")}
                checked={writing?.long_form_chunking ?? true}
                onToggle={() =>
                  saveWriting({ long_form_chunking: !(writing?.long_form_chunking ?? true) })
                }
              />
            </div>
            {(writing?.long_form_chunking ?? true) && (
              <div className="flex justify-between items-center">
                <HintLabel text={t("general.chunk_overlap")} hint={t("general.hint_chunk_overlap")} />
                <input
                  type="number"
                  min={0}
                  max={5}
                  step={1}
                  className="vd-input mono w-24 text-right"
                  value={writing?.chunk_overlap_secs ?? 1}
                  onChange={(e) => {
                    const value = Number(e.target.value);
                    if (Number.isFinite(value)) {
                      saveWriting({ chunk_overlap_secs: Math.max(0, Math.min(5, value)) });
                    }
                  }}
                />
              </div>
            )}
            <div className="flex justify-between items-center">
              <HintLabel text={t("general.voice_commands")} hint={t("general.hint_voice_commands")} />
              <Switch label={t("general.voice_commands")}
                checked={writing?.voice_commands ?? true}
                onToggle={() => saveWriting({ voice_commands: !(writing?.voice_commands ?? true) })}
              />
            </div>
            <div className="flex justify-between items-center">
              <HintLabel text={t("general.assistant_voice")} hint={t("general.hint_assistant_voice")} />
              <Switch label={t("general.assistant_voice")}
                checked={writing?.assistant_voice_commands ?? true}
                onToggle={() =>
                  saveWriting({
                    assistant_voice_commands: !(writing?.assistant_voice_commands ?? true),
                  })
                }
              />
            </div>
            <div className="flex justify-between items-center gap-3">
              <HintLabel text={t("assistant.delivery")} hint={t("assistant.hint_delivery")} />
              <select
                className="vd-input text-[11px] w-36"
                aria-label={t("assistant.delivery")}
                value={assistantDelivery}
                onChange={(e) => {
                  const mode = e.target.value;
                  setAssistantDelivery(mode);
                  invoke<string>("set_assistant_delivery", { mode })
                    .then((saved) => setAssistantDelivery(saved || mode))
                    .catch(() => {});
                }}
              >
                <option value="auto">{t("assistant.delivery_auto")}</option>
                <option value="insert">{t("assistant.delivery_insert")}</option>
                <option value="panel">{t("assistant.delivery_panel")}</option>
              </select>
            </div>
            <div className="flex justify-between items-center">
              <HintLabel text={t("general.auto_route")} hint={t("general.hint_auto_route")} />
              <Switch label={t("general.auto_route")}
                checked={writing?.auto_route ?? false}
                onToggle={() => saveWriting({ auto_route: !(writing?.auto_route ?? false) })}
              />
            </div>
          </div>

          <div className="vd-card p-4 space-y-2.5 text-xs">
            <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("general.custom_words")}
            </div>
            <div className="flex flex-wrap gap-1.5">
              {(writing?.custom_words ?? []).map((w) => (
                <span key={w} className="vd-subcard px-2.5 py-1 inline-flex items-center gap-1.5 text-xs">
                  <span>{w.includes("=>") ? w.replace("=>", "→") : w}</span>
                  {wordMeta[w] && wordMeta[w].source !== "manual" && (
                    <span className="vd-chip" style={{ cursor: "default" }}>
                      {wordMeta[w].source === "voice"
                        ? t("wizard.badge_voice")
                        : t("wizard.badge_learned")}
                    </span>
                  )}
                  <button
                    type="button"
                    onClick={() => removeWord(w)}
                    className="bg-transparent border-0 p-0 cursor-pointer flex items-center"
                    style={{ color: "var(--vd-muted)" }}
                  >
                    <X size={12} />
                  </button>
                </span>
              ))}
            </div>
            <div className="flex gap-2 pt-1">
              <input
                type="text"
                className="vd-input flex-1"
                placeholder={t("general.custom_words_hint")}
                value={newWord}
                onChange={(e) => setNewWord(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && addWord()}
              />
              <button
                type="button"
                onClick={addWord}
                className="vd-btn-cta px-3"
                aria-label={t("general.term_set_add")}
              >
                <Plus size={13} />
              </button>
            </div>
            <div className="flex flex-wrap items-center gap-2 pt-1">
              <button type="button" className="vd-btn text-[11px]" onClick={() => void exportDictionary()}>
                <Download size={12} />
                <span>{t("general.dict_export")}</span>
              </button>
              <button type="button" className="vd-btn text-[11px]" onClick={() => void importDictionary()}>
                <Upload size={12} />
                <span>{t("general.dict_import")}</span>
              </button>
              {dictUndoAvailable && (
                <button type="button" className="vd-btn text-[11px]" onClick={() => void undoDictionaryImport()}>
                  {t("general.dict_undo")}
                </button>
              )}
              {dictStatus && (
                <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  {dictStatus}
                </span>
              )}
            </div>
            {dictPreview && (
              <div className="vd-subcard p-2 space-y-2 text-[11px]">
                <div>
                  {t("general.dict_review", {
                    total: dictPreview.preview.total,
                    fresh: dictPreview.preview.fresh,
                    conflicts: dictPreview.preview.conflicts,
                  })}
                </div>
                <div className="flex flex-wrap gap-2">
                  <button
                    type="button"
                    className="vd-btn-cta text-[11px] px-3 py-1"
                    onClick={() => void applyDictionaryImport(dictPreview.path)}
                  >
                    {t("general.dict_apply")}
                  </button>
                  <button
                    type="button"
                    className="vd-btn text-[11px] px-3 py-1"
                    onClick={() => setDictPreview(null)}
                  >
                    {t("general.dict_cancel")}
                  </button>
                </div>
              </div>
            )}
            {termSets.length > 0 && (
              <div className="pt-2 border-t space-y-1.5" style={{ borderColor: "var(--vd-border)" }}>
                <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  <HintLabel
                    text={t("general.term_sets_title")}
                    hint={t("general.hint_term_sets")}
                  />
                </div>
                <div className="flex flex-wrap gap-2">
                  {termSets.map((set) => {
                    const active = termSetActive(set);
                    return (
                      <button
                        key={set.id}
                        type="button"
                        className="vd-btn text-[11px]"
                        aria-pressed={active}
                        onClick={() => toggleTermSet(set)}
                      >
                        <span>{termSetLabel(set.id)}</span>
                        <span className="mono text-[10px]" style={{ color: "var(--vd-muted)" }}>
                          {set.words.length}
                        </span>
                        <span>
                          {active ? t("general.term_set_remove") : t("general.term_set_add")}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
            <div className="pt-2 border-t space-y-1.5" style={{ borderColor: "var(--vd-border)" }}>
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("punct.title")}
              </div>
              <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
                {t("punct.hint", { n: punctRules.length })}
              </p>
              <div className="flex flex-wrap gap-2">
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() => invoke("open_punctuation_folder").catch(() => {})}
                >
                  <FolderOpen size={12} />
                  <span>{t("punct.open")}</span>
                </button>
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() =>
                    invoke<{ from: string; to: string }[]>("get_punctuation_rules")
                      .then((rules) => setPunctRules(Array.isArray(rules) ? rules : []))
                      .catch(() => {})
                  }
                >
                  <RefreshCw size={12} />
                  <span>{t("punct.reload")}</span>
                </button>
              </div>
            </div>
            {suggestions.length > 0 && (
              <div className="pt-2 border-t space-y-1.5" style={{ borderColor: "var(--vd-border)" }}>
                <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  {t("general.vocab_suggestions")}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {suggestions.map((s) => (
                    <span key={s.word} className="vd-subcard px-2 py-0.5 inline-flex items-center gap-1.5">
                      <span>{s.word}</span>
                      <span className="mono text-[10px]" style={{ color: "var(--vd-muted)" }}>{s.count}</span>
                      <button
                        type="button"
                        onClick={() => addSuggestion(s.word)}
                        className="bg-transparent border-0 p-0 cursor-pointer flex items-center"
                        style={{ color: "var(--vd-success)" }}
                        aria-label={t("general.add_snippet")}
                      >
                        <Plus size={11} />
                      </button>
                      <button
                        type="button"
                        onClick={() => dismissSuggestion(s.word)}
                        className="bg-transparent border-0 p-0 cursor-pointer flex items-center"
                        style={{ color: "var(--vd-muted)" }}
                        aria-label={t("general.remove")}
                      >
                        <X size={11} />
                      </button>
                    </span>
                  ))}
                </div>
              </div>
            )}
          </div>

          <div className="vd-card p-4 space-y-2.5 text-xs">
            <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("general.post_hook")}
            </div>
            <input
              type="text"
              className="vd-input w-full mono"
              placeholder={t("general.post_hook_placeholder")}
              value={hookCmd}
              onChange={(e) => setHookCmd(e.target.value)}
              onBlur={saveHook}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.currentTarget.blur();
                }
              }}
            />
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.post_hook_timeout")}</span>
              <input
                type="number"
                min={500}
                max={30000}
                step={500}
                className="vd-input mono w-24"
                value={hookTimeout}
                onChange={(e) => setHookTimeout(Number(e.target.value) || 5000)}
                onBlur={saveHook}
              />
            </div>
            <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
              {t("general.post_hook_hint")}
            </div>
          </div>

        </div>

        <div className="space-y-4">
          <div className="vd-card p-4 space-y-3 text-xs">
            <div className="flex items-center justify-between">
              <span className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
                {t("general.app_modes")}
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => saveAppModes([...appModes, { match: "" }])}
                  className="vd-btn text-[11px]"
                >
                  <Plus size={12} />
                  <span>{t("general.add_app")}</span>
                </button>
                <button
                  type="button"
                  onClick={() =>
                    saveAppModes([
                      ...appModes,
                      {
                        match: "",
                        match_type: "domain",
                        bundle_ids: [],
                        host_patterns: [],
                      },
                    ])
                  }
                  className="vd-btn text-[11px]"
                >
                  <Plus size={12} />
                  <span>{t("general.add_site")}</span>
                </button>
              </div>
            </div>
            {appModes.map((m, i) => (
              <div key={i} className="vd-subcard p-3 space-y-2.5">
                <div className="flex gap-2">
                  <select
                    className="vd-input text-xs w-28"
                    aria-label={t("general.profile_type")}
                    value={m.match_type === "domain" ? "domain" : "app"}
                    onChange={(e) =>
                      updateMode(
                        i,
                        e.target.value === "domain"
                          ? {
                              match_type: "domain",
                              bundle_ids: m.bundle_ids ?? [],
                              host_patterns: m.host_patterns ?? [],
                            }
                          : {
                              match_type: null,
                              bundle_ids: [],
                              host_patterns: [],
                              path_prefix: null,
                            },
                      )
                    }
                  >
                    <option value="app">{t("general.profile_type_app")}</option>
                    <option value="domain">{t("general.profile_type_domain")}</option>
                  </select>
                  {m.match_type !== "domain" && (
                    <input
                      className="vd-input flex-1 mono text-xs"
                      placeholder={t("general.app_match")}
                      value={m.match}
                      onChange={(e) => updateMode(i, { match: e.target.value })}
                    />
                  )}
                  <button
                    type="button"
                    className="vd-btn-danger px-2.5"
                    onClick={() => saveAppModes(appModes.filter((_, j) => j !== i))}
                    title={t("general.remove")}
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
                {m.match_type === "domain" && (
                  <div className="space-y-2">
                    <input
                      className="vd-input w-full mono text-xs"
                      aria-label={t("general.profile_bundle_ids")}
                      placeholder={t("general.profile_bundle_ids")}
                      value={(m.bundle_ids ?? []).join(", ")}
                      onChange={(e) =>
                        updateMode(i, {
                          bundle_ids: e.target.value
                            .split(",")
                            .map((value) => value.trim())
                            .filter(Boolean),
                        })
                      }
                    />
                    <textarea
                      className="vd-input w-full mono text-xs"
                      rows={3}
                      aria-label={t("general.profile_hosts")}
                      placeholder={t("general.profile_hosts")}
                      value={(m.host_patterns ?? []).join("\n")}
                      onChange={(e) =>
                        updateMode(i, {
                          host_patterns: e.target.value
                            .split(/\n/)
                            .map((value) => value.trim())
                            .filter(Boolean),
                        })
                      }
                    />
                    <input
                      className="vd-input w-full mono text-xs"
                      aria-label={t("general.profile_path_prefix")}
                      placeholder={t("general.profile_path_prefix")}
                      value={m.path_prefix ?? ""}
                      onChange={(e) =>
                        updateMode(i, { path_prefix: e.target.value.trim() || null })
                      }
                    />
                    <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                      {t("general.profile_domain_hint")}
                    </div>
                    {(m.host_patterns ?? []).map((pattern, pIndex) => {
                      const winner = domainPatternConflict(i, pIndex);
                      if (!winner) return null;
                      return (
                        <div
                          key={`${pattern}-${pIndex}`}
                          className="text-[11px]"
                          style={{ color: "var(--vd-warning, #d97706)" }}
                        >
                          {t("general.profile_conflict", { pattern, winner })}
                        </div>
                      );
                    })}
                  </div>
                )}
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <Segmented
                    value={(m.paste_method ?? "inherit") as "inherit" | "clipboard" | "direct"}
                    options={[
                      { value: "inherit", label: t("general.inherit") },
                      { value: "clipboard", label: "Ctrl+V" },
                      { value: "direct", label: t("general.paste_direct") },
                    ]}
                    onChange={(v) => updateMode(i, { paste_method: v === "inherit" ? null : v })}
                  />
                  <div className="flex items-center gap-2">
                    <span>{t("general.translate_en")}</span>
                    <Switch label={t("general.translate_en")}
                      checked={m.translate_to_english === true}
                      onToggle={() =>
                        updateMode(i, { translate_to_english: !(m.translate_to_english === true) })
                      }
                    />
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                    {t("general.formatting")}
                  </span>
                  <select
                    className="vd-input text-xs"
                    value={
                      m.formatting_enabled === true
                        ? "on"
                        : m.formatting_enabled === false
                          ? "off"
                          : "inherit"
                    }
                    onChange={(e) =>
                      updateMode(i, {
                        formatting_enabled:
                          e.target.value === "inherit" ? null : e.target.value === "on",
                      })
                    }
                  >
                    <option value="inherit">{t("general.inherit")}</option>
                    <option value="on">{t("general.on")}</option>
                    <option value="off">{t("general.off")}</option>
                  </select>
                  <select
                    className="vd-input text-xs flex-1 min-w-[110px]"
                    value={m.prompt_id || m.style || "inherit"}
                    onChange={(e) => {
                      const v = e.target.value;
                      updateMode(
                        i,
                        v === "inherit"
                          ? { prompt_id: null, style: null }
                          : builtinStyles.includes(v)
                            ? { style: v, prompt_id: null }
                            : { prompt_id: v, style: null },
                      );
                    }}
                  >
                    <option value="inherit">{t("general.inherit")}</option>
                    <StyleOptions
                      prompts={prompts}
                      current={m.prompt_id || m.style || undefined}
                    />
                  </select>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                    {t("general.cleanup_skip_short")}
                  </span>
                  <select
                    className="vd-input text-xs"
                    value={
                      m.cleanup_skip_enabled === true
                        ? "on"
                        : m.cleanup_skip_enabled === false
                          ? "off"
                          : "inherit"
                    }
                    onChange={(e) =>
                      updateMode(i, {
                        cleanup_skip_enabled:
                          e.target.value === "inherit"
                            ? null
                            : e.target.value === "on",
                      })
                    }
                  >
                    <option value="inherit">{t("general.inherit")}</option>
                    <option value="on">{t("general.on")}</option>
                    <option value="off">{t("general.off")}</option>
                  </select>
                  <input
                    key={`cleanup-limit-${i}-${m.cleanup_skip_max_chars ?? "inherit"}`}
                    type="number"
                    min={10}
                    max={2000}
                    className="vd-input w-20 text-xs"
                    placeholder={t("general.cleanup_skip_limit")}
                    defaultValue={m.cleanup_skip_max_chars ?? ""}
                    onBlur={(e) => {
                      const raw = e.target.value.trim();
                      const value =
                        raw === ""
                          ? null
                          : Math.min(2000, Math.max(10, Number(raw) || 80));
                      if (value !== (m.cleanup_skip_max_chars ?? null)) {
                        updateMode(i, { cleanup_skip_max_chars: value });
                      }
                    }}
                  />
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                    {t("general.post_insert")}
                  </span>
                  <select
                    className="vd-input text-xs"
                    value={m.post_insert?.enabled ? m.post_insert.key : "off"}
                    onChange={(e) => {
                      const key = e.target.value;
                      if (key === "return" && !window.confirm(t("general.post_insert_return_confirm"))) {
                        return;
                      }
                      updateMode(
                        i,
                        key === "off"
                          ? { post_insert: null }
                          : {
                              post_insert: {
                                enabled: true,
                                key,
                                delay_ms: m.post_insert?.delay_ms ?? 150,
                              },
                            },
                      );
                    }}
                  >
                    <option value="off">{t("general.off")}</option>
                    <option value="return">{t("general.post_insert_return")}</option>
                    <option value="tab">Tab</option>
                    <option value="esc">Esc</option>
                  </select>
                  {m.post_insert?.enabled && (
                    <input
                      key={`post-insert-delay-${i}-${m.post_insert.delay_ms}`}
                      type="number"
                      min={0}
                      max={5000}
                      className="vd-input w-20 text-xs"
                      title={t("general.post_insert_delay")}
                      placeholder={t("general.post_insert_delay")}
                      defaultValue={m.post_insert.delay_ms}
                      onBlur={(e) => {
                        const raw = e.target.value.trim();
                        const delay_ms = raw === "" ? 0 : Math.min(5000, Math.max(0, Number(raw) || 0));
                        if (delay_ms !== m.post_insert?.delay_ms) {
                          updateMode(i, {
                            post_insert: { ...m.post_insert!, delay_ms },
                          });
                        }
                      }}
                    />
                  )}
                </div>
              </div>
            ))}
          </div>

          <div className="vd-card p-4 space-y-3 text-xs">
            <div className="flex items-center justify-between">
              <span className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
                {t("general.snippets")}
              </span>
              <button
                type="button"
                onClick={() => saveSnippets([...snippets, { trigger: "", replacement: "" }])}
                className="vd-btn text-[11px]"
              >
                <Plus size={12} />
                <span>{t("general.add_snippet")}</span>
              </button>
            </div>
            <div className="grid grid-cols-2 gap-2">
              <input
                className="vd-input"
                placeholder={t("general.profile_name")}
                value={profileName}
                onChange={(e) => {
                  nameEdited.current = true;
                  setProfileName(e.target.value);
                }}
                onBlur={() => {
                  // Before the stored prefs arrive the field holds the empty
                  // default: never write it over the stored name (#688).
                  if (writing) saveWriting({ profile_first_name: profileName });
                }}
              />
              <input
                className="vd-input"
                placeholder={t("general.profile_email")}
                value={profileEmail}
                onChange={(e) => {
                  emailEdited.current = true;
                  setProfileEmail(e.target.value);
                }}
                onBlur={() => {
                  if (writing) saveWriting({ profile_email: profileEmail });
                }}
              />
            </div>
            <p className="text-[10px] m-0 leading-snug" style={{ color: "var(--vd-muted)" }}>
              {t("general.snippet_variables_hint", {
                clipboard: "{{clipboard}}",
                date: "{{date}}",
                first_name: "{{first_name}}",
                email: "{{email}}",
              })}
            </p>
            {snippets.map((sn, i) => (
              <div key={i} className="vd-subcard p-3 space-y-2">
                <div className="flex gap-2">
                  <input
                    className="vd-input flex-1"
                    placeholder={t("general.snippet_trigger")}
                    value={sn.trigger}
                    onChange={(e) => updateSnippet(i, { trigger: e.target.value })}
                  />
                  <button
                    type="button"
                    className="vd-btn-danger px-2.5"
                    onClick={() => saveSnippets(snippets.filter((_, j) => j !== i))}
                    title={t("general.remove")}
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
                <textarea
                  className="vd-input w-full"
                  rows={2}
                  placeholder={t("general.snippet_replacement")}
                  value={sn.replacement}
                  onChange={(e) => updateSnippet(i, { replacement: e.target.value })}
                />
              </div>
            ))}
          </div>
          {aiBlocked && (
            <div
              className="vd-card p-3 text-xs space-y-2"
              role="status"
              style={{ borderColor: "var(--vd-accent)" }}
            >
              <div>
                {t("general.ai_blocked", {
                  reason: aiBlocked.reason
                    ? t(`general.ai_blocked_${aiBlocked.reason}`, {
                        defaultValue: aiBlocked.reason,
                      })
                    : "",
                })}
              </div>
              <div className="flex flex-wrap gap-1.5">
                <button type="button" className="vd-btn-cta text-[11px]" onClick={() => saveAi({ enabled: true })}>
                  {t("general.ai_enable")}
                </button>
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() => invoke("open_studio", { tab: "slm" }).catch(() => {})}
                >
                  {t("general.ai_pick_model")}
                </button>
              </div>
            </div>
          )}
          <div
            id="ai-master"
            className="vd-card p-4 space-y-3 text-xs"
            style={aiBlocked ? { outline: "2px solid var(--vd-accent)", outlineOffset: "2px" } : undefined}
          >
            <div className="flex items-center justify-between">
              <span className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
                {t("general.ai_processing")}
              </span>
              <Switch
                checked={aiMaster}
                aria-label={t("general.ai_processing")}
                onToggle={() => {
                  const next = !aiMaster;
                  saveAi({ enabled: next });
                  if (next && !aiStatus?.llm) {
                    invoke("open_studio", { tab: "slm" }).catch(() => {});
                  }
                }}
              />
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.ai_polish")}</span>
              <Switch
                checked={aiStatus?.polish ?? true}
                aria-label={t("general.ai_polish")}
                onToggle={() => saveAi({ polish: !(aiStatus?.polish ?? true) })}
              />
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.cleanup_skip_short")}</span>
              <Switch
                checked={postprocess?.cleanup_skip_enabled ?? true}
                aria-label={t("general.cleanup_skip_short")}
                onToggle={() => {
                  if (!postprocess) return;
                  savePostprocess({
                    cleanup_skip_enabled: !(postprocess.cleanup_skip_enabled ?? true),
                  });
                }}
              />
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.cleanup_skip_limit")}</span>
              <input
                type="number"
                min={10}
                max={2000}
                className="vd-input w-24"
                aria-label={t("general.cleanup_skip_limit")}
                value={cleanupLimit}
                disabled={!postprocess}
                onChange={(event) => setCleanupLimit(event.target.value)}
                onBlur={() => {
                  if (!postprocess) return;
                  const parsed = Math.min(
                    2000,
                    Math.max(10, Number(cleanupLimit) || 80),
                  );
                  setCleanupLimit(String(parsed));
                  if (parsed !== (postprocess.cleanup_skip_max_chars ?? 80)) {
                    savePostprocess({ cleanup_skip_max_chars: parsed });
                  }
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    (event.target as HTMLInputElement).blur();
                  }
                }}
              />
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.cleanup_keep_paragraphs")}</span>
              <Switch
                checked={postprocess?.cleanup_keep_paragraphs ?? true}
                aria-label={t("general.cleanup_keep_paragraphs")}
                onToggle={() => {
                  if (!postprocess) return;
                  savePostprocess({
                    cleanup_keep_paragraphs: !(
                      postprocess.cleanup_keep_paragraphs ?? true
                    ),
                  });
                }}
              />
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.cleanup_keep_bullets")}</span>
              <Switch
                checked={postprocess?.cleanup_keep_bullets ?? true}
                aria-label={t("general.cleanup_keep_bullets")}
                onToggle={() => {
                  if (!postprocess) return;
                  savePostprocess({
                    cleanup_keep_bullets: !(postprocess.cleanup_keep_bullets ?? true),
                  });
                }}
              />
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.cleanup_model")}</span>
              <button
                type="button"
                className="vd-btn text-[11px]"
                disabled={cleanupCheck === "busy"}
                onClick={() => void checkCleanupUpdate()}
              >
                <RefreshCw
                  size={12}
                  className={cleanupCheck === "busy" ? "animate-spin" : undefined}
                />
                <span>
                  {cleanupCheck === "busy"
                    ? t("general.cleanup_checking")
                    : t("general.cleanup_check")}
                </span>
              </button>
            </div>
            <div
              id="ai-polish-models"
              className="space-y-1 rounded-lg p-2"
              style={{ border: "1px solid var(--vd-border)" }}
            >
              {(cleanupModel?.models ?? []).length === 0 && (
                <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  {t("general.cleanup_models_empty")}
                </div>
              )}
              {(cleanupModel?.models ?? []).map((entry) => (
                <div
                  key={entry.model}
                  className="flex items-center justify-between gap-2 text-[11px]"
                >
                  <span className="truncate">
                    <span className="font-semibold">{entry.display}</span>
                    <span style={{ color: "var(--vd-muted)" }}>
                      {` · ${t(`general.cleanup_lang_${entry.language}`, {
                        defaultValue: entry.language,
                      })}`}
                    </span>
                  </span>
                  <span style={{ color: "var(--vd-muted)" }}>
                    {(entry.bytes / (1024 * 1024)).toFixed(0)} MB
                  </span>
                </div>
              ))}
              <div className="text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.cleanup_models_hint")}
              </div>
              {cleanupModel?.neural_supported === false && (
                <div
                  className="text-[10.5px] font-semibold"
                  style={{ color: "var(--vd-danger)" }}
                >
                  {t("general.cleanup_rules_fallback")}
                </div>
              )}
            </div>
            {cleanupChecked && (
              <p
                className="text-[10.5px] m-0"
                style={{ color: "var(--vd-muted)" }}
              >
                {cleanupChecked}
              </p>
            )}
            <div
              id="ai-commands"
              className="flex items-center justify-between gap-2"
            >
              <span>{t("general.ai_commands")}</span>
              <Switch
                checked={aiStatus?.commands ?? true}
                aria-label={t("general.ai_commands")}
                onToggle={() => saveAi({ commands: !(aiStatus?.commands ?? true) })}
              />
            </div>
            <div className="flex items-center justify-between gap-2 text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
              <span>
                {aiMaster
                  ? aiStatus?.cloud_remote && aiStatus.cloud_allowed === false
                    ? t("general.ai_cloud_blocked")
                    : aiStatus?.llm
                      ? t("general.ai_status_ready", {
                          provider: aiStatus.provider,
                          model: aiStatus.model || "…",
                        })
                      : t("general.ai_need_model")
                  : t("general.ai_off_hint")}
              </span>
              {aiMaster && !aiStatus?.llm && (
                <button
                  type="button"
                  className="vd-btn text-[10px]"
                  onClick={() => invoke("open_studio", { tab: "slm" }).catch(() => {})}
                >
                  {t("general.ai_pick_model")}
                </button>
              )}
            </div>
            <div className="flex items-center justify-between gap-2">
              <span>{t("general.postprocess_style")}</span>
              <select
                className="vd-input w-44"
                value={postprocess?.style ?? "clean"}
                onChange={(e) => savePostprocess({ style: e.target.value })}
              >
                <StyleOptions
                  prompts={prompts}
                  current={postprocess?.style ?? "clean"}
                />
              </select>
            </div>
            {aiStatus?.cloud_remote && (
              <div
                id="ai-cloud-consent"
                className="space-y-2 rounded-lg p-2.5"
                style={{ border: "1px solid var(--vd-border-strong)" }}
              >
                <div className="font-semibold">
                  {t("general.cloud_consent_title", { provider: aiStatus.provider })}
                </div>
                <div style={{ color: "var(--vd-muted)" }}>
                  {t("general.cloud_consent_hint")}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {(["session", "always", "never"] as const).map((scope) => (
                    <button
                      key={scope}
                      type="button"
                      className={cloudScope === scope ? "vd-btn-cta text-[10px]" : "vd-btn text-[10px]"}
                      onClick={() => saveCloud(scope)}
                    >
                      {t(`general.cloud_scope_${scope}`)}
                    </button>
                  ))}
                </div>
                <div style={{ color: "var(--vd-muted)" }}>
                  {t("general.cloud_consent_current", {
                    scope: t(`general.cloud_scope_${cloudScope}`),
                  })}
                </div>
              </div>
            )}
            <div className="text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
              {t("general.workflow_hint")}
            </div>

            <div className="vd-subcard p-2 space-y-2">
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.prompt_composer")}
              </div>
              <div className="grid grid-cols-3 gap-1.5">
                <select
                  className="vd-input text-[11px]"
                  value={composerTone}
                  onChange={(e) => setComposerTone(e.target.value)}
                >
                  {["neutral", "formal", "casual", "persuasive"].map((v) => (
                    <option key={v} value={v}>
                      {t(`general.tone_${v}`)}
                    </option>
                  ))}
                </select>
                <select
                  className="vd-input text-[11px]"
                  value={composerLength}
                  onChange={(e) => setComposerLength(e.target.value)}
                >
                  {["short", "medium", "long"].map((v) => (
                    <option key={v} value={v}>
                      {t(`general.length_${v}`)}
                    </option>
                  ))}
                </select>
                <select
                  className="vd-input text-[11px]"
                  value={composerFormat}
                  onChange={(e) => setComposerFormat(e.target.value)}
                >
                  {["paragraph", "list", "email", "code"].map((v) => (
                    <option key={v} value={v}>
                      {t(`general.format_${v}`)}
                    </option>
                  ))}
                </select>
              </div>
              <button type="button" className="vd-btn text-[10px]" onClick={addComposedPrompt}>
                <Plus size={11} />
                {t("general.compose_add")}
              </button>
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  {t("general.prompt_library")}
                </span>
                <button type="button" className="vd-btn text-[10px]" onClick={addPrompt}>
                  <Plus size={11} />
                  {t("general.add_prompt")}
                </button>
              </div>
              {prompts.map((p) => (
                <div key={p.id} className="vd-subcard p-2 space-y-1.5">
                  <div className="flex items-center gap-1.5">
                    <input
                      className="vd-input flex-1 mono text-[11px]"
                      defaultValue={p.name}
                      placeholder={t("general.prompt_name")}
                      onBlur={(e) => updatePrompt(p.id, { name: e.target.value })}
                    />
                    <button
                      type="button"
                      className="vd-btn text-[10px] px-2"
                      onClick={() => removePrompt(p.id)}
                      aria-label={t("general.remove")}
                    >
                      <Trash2 size={11} />
                    </button>
                  </div>
                  <textarea
                    className="vd-input w-full mono text-[11px] min-h-16"
                    defaultValue={p.prompt}
                    placeholder={t("general.prompt_text")}
                    onBlur={(e) => updatePrompt(p.id, { prompt: e.target.value })}
                  />
                </div>
              ))}
            </div>
            <div className="space-y-1.5">
              <label className="block text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.postprocess_provider")}
              </label>
              <select className="vd-input w-full" value={provider} onChange={(e) => applyProvider(e.target.value)}>
                {presets.length === 0 && <option value="custom">{t("general.postprocess_custom")}</option>}
                {presets.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="space-y-1.5">
              <label className="block text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.postprocess_url")}
              </label>
              <input
                className="vd-input w-full mono text-[11.5px]"
                value={ppUrl}
                onChange={(e) => setPpUrl(e.target.value)}
                onBlur={() => saveEndpoint({ url: ppUrl })}
              />
            </div>
            <div className="space-y-1.5">
              <label className="block text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.postprocess_model")}
              </label>
              <input
                className="vd-input w-full mono text-[11.5px]"
                value={ppModel}
                onChange={(e) => setPpModel(e.target.value)}
                onBlur={() => saveEndpoint({ model: ppModel })}
              />
            </div>
            <div className="space-y-1.5">
              <label className="block text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.postprocess_key")}
              </label>
              <input
                type="password"
                className="vd-input w-full mono text-[11.5px]"
                value={ppKey}
                placeholder={
                  postprocess?.has_api_key
                    ? t("general.postprocess_key_saved")
                    : t("general.postprocess_key_hint")
                }
                onChange={(e) => setPpKey(e.target.value)}
                onBlur={() => {
                  if (ppKey.trim()) savePostprocess({ api_key: ppKey });
                }}
              />
              {postprocess?.has_api_key && (
                <button
                  type="button"
                  className="vd-btn text-[10px]"
                  onClick={() =>
                    invoke("clear_llm_key", { provider })
                      .then(() => {
                        setPpKey("");
                        savePostprocess({ has_api_key: false });
                      })
                      .catch(() => {})
                  }
                >
                  {t("general.postprocess_key_clear")}
                </button>
              )}
            </div>
            <div className="border-t pt-3 space-y-2.5" style={{ borderColor: "var(--vd-border)" }}>
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] font-semibold">{t("general.llm_fallback")}</span>
                <Switch label={t("general.llm_fallback")} checked={!!postprocess?.fallback_enabled} onToggle={toggleFallback} />
              </div>
              <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
                {t("general.llm_fallback_hint")}
              </p>
              {(postprocess?.fallback_enabled ?? false) && (
                <>
                  <select
                    className="vd-input w-full"
                    value={postprocess?.fallback_provider ?? "openai"}
                    onChange={(e) => applyFallbackProvider(e.target.value)}
                  >
                    {presets.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                  <input
                    className="vd-input w-full mono text-[11.5px]"
                    value={fbUrl}
                    placeholder={t("general.postprocess_url")}
                    onChange={(e) => setFbUrl(e.target.value)}
                    onBlur={() => savePostprocess({ fallback_url: fbUrl })}
                  />
                  <input
                    className="vd-input w-full mono text-[11.5px]"
                    value={fbModel}
                    placeholder={t("general.postprocess_model")}
                    onChange={(e) => setFbModel(e.target.value)}
                    onBlur={() => savePostprocess({ fallback_model: fbModel })}
                  />
                  <input
                    type="password"
                    className="vd-input w-full mono text-[11.5px]"
                    value={fbKey}
                    placeholder={
                      postprocess?.fallback_has_api_key
                        ? t("general.postprocess_key_saved")
                        : t("general.postprocess_key_hint")
                    }
                    onChange={(e) => setFbKey(e.target.value)}
                    onBlur={() => {
                      if (fbKey.trim()) {
                        savePostprocess({ fallback_api_key: fbKey, fallback_has_api_key: true });
                      }
                    }}
                  />
                  {postprocess?.fallback_has_api_key && (
                    <button
                      type="button"
                      className="vd-btn text-[10px]"
                      onClick={() =>
                        invoke("clear_llm_key", { provider: fbProvider })
                          .then(() => {
                            setFbKey("");
                            savePostprocess({ fallback_has_api_key: false });
                          })
                          .catch(() => {})
                      }
                    >
                      {t("general.postprocess_key_clear")}
                    </button>
                  )}
                </>
              )}
            </div>
          </div>
        </div>
      </div>

      <div className="vd-card p-4 space-y-3 text-xs">
        <div className="flex items-center justify-between gap-2">
          <div>
            <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("general.project_context")}
            </div>
            <div className="text-[11px] mt-0.5" style={{ color: "var(--vd-muted)" }}>
              {t("general.hint_project_context")}
            </div>
          </div>
          <Switch label={t("general.project_context")}
            checked={writing?.context_enabled ?? false}
            onToggle={() =>
              saveWriting({ context_enabled: !(writing?.context_enabled ?? false) })
            }
          />
        </div>
        {(writing?.context_enabled ?? false) && (
          <>
            <div className="space-y-1.5">
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("general.context_roots")}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {(writing?.context_roots ?? []).map((root) => (
                  <span
                    key={root}
                    className="vd-subcard px-2 py-0.5 inline-flex items-center gap-1.5 max-w-full"
                  >
                    <span className="truncate" title={root}>
                      {root}
                    </span>
                    <button
                      type="button"
                      onClick={() => removeContextRoot(root)}
                      className="bg-transparent border-0 p-0 cursor-pointer flex items-center"
                      style={{ color: "var(--vd-muted)" }}
                      aria-label={t("general.context_remove")}
                    >
                      <X size={12} />
                    </button>
                  </span>
                ))}
              </div>
              <div className="flex gap-2">
                <input
                  className="vd-input flex-1"
                  value={contextRootInput}
                  onChange={(e) => setContextRootInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") addContextRoot();
                  }}
                  placeholder={t("general.context_root_placeholder")}
                />
                <button type="button" className="vd-btn" onClick={() => void pickContextRoot()}>
                  {t("general.context_browse")}
                </button>
                <button
                  type="button"
                  className="vd-btn-cta px-3"
                  onClick={() => addContextRoot()}
                  aria-label={t("general.context_add")}
                >
                  <Plus size={13} />
                </button>
              </div>
            </div>
            <div className="flex justify-between items-center">
              <HintLabel
                text={t("general.context_at_prefix")}
                hint={t("general.hint_context_at_prefix")}
              />
              <Switch label={t("general.context_at_prefix")}
                checked={writing?.context_at_prefix ?? true}
                onToggle={() =>
                  saveWriting({ context_at_prefix: !(writing?.context_at_prefix ?? true) })
                }
              />
            </div>
            {contextStatus && (
              <div
                className="text-[11px]"
                style={{
                  color: contextStatus.error ? "var(--vd-danger)" : "var(--vd-muted)",
                }}
              >
                {contextStatus.error
                  ? contextStatus.error
                  : t("general.context_status", {
                      files: contextStatus.files,
                      symbols: contextStatus.symbols,
                      branch: contextStatus.branch || "—",
                      root: contextStatus.active_root || "—",
                    })}
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}

export function ComponentsTab() {
  const { t } = useTranslation();
  const [packages, setPackages] = useState<import("../types").RuntimePackageStatus[]>([]);
  const [packageStatus, setPackageStatus] = useState("");
  const refreshPackages = () =>
    invoke<import("../types").RuntimePackageStatus[]>("list_runtime_packages")
      .then(setPackages)
      .catch(() => {});
  useEffect(() => {
    refreshPackages();
    const listeners = [
      listen("runtime-packages-refresh", refreshPackages),
      listen<{ id: string; downloaded: number }>("runtime-package-progress", (e) => {
        setPackages((prev) =>
          prev.map((pkg) =>
            pkg.id === e.payload.id
              ? { ...pkg, downloading: true, downloaded_bytes: e.payload.downloaded }
              : pkg,
          ),
        );
      }),
      listen("runtime-package-done", () => {
        refreshPackages();
        setPackageStatus(t("runtime.restart_hint"));
      }),
      listen<{ msg?: string }>("runtime-package-error", (e) => {
        refreshPackages();
        setPackageStatus(e.payload.msg || t("runtime.error"));
      }),
    ];
    return () => {
      listeners.forEach((un) => un.then((f) => f()));
    };
  }, [t]);

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-lg font-bold tracking-tight m-0">{t("nav.components")}</h1>
        <p className="text-[10px] mt-1 m-0" style={{ color: "var(--vd-muted)" }}>
          {t("runtime.sub")}
        </p>
      </div>
      <div id="runtime-components" className="vd-card p-4 space-y-3 text-xs">
        {packages.map((pkg) => {
          const hint =
            t(`runtime.hint_${pkg.id.replace(/-/g, "_")}`, { defaultValue: "" }) ||
            pkg.description;
          const pct =
            pkg.downloading && pkg.size > 0
              ? Math.min(100, Math.round((pkg.downloaded_bytes / pkg.size) * 100))
              : 0;
          return (
            <div key={pkg.id} className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold">
                  <HintLabel text={pkg.name} hint={hint} />
                </span>
                <span style={{ color: "var(--vd-muted)" }}>
                  {pkg.system
                    ? t("runtime.system")
                    : pkg.installed
                      ? t("runtime.installed")
                      : t("runtime.missing")}
                </span>
              </div>
              <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                {pkg.description} · {Math.round(pkg.size / 1048576)} MB
              </div>
              {pkg.blocked_reason && (
                <div className="text-[10px]" style={{ color: "var(--vd-danger)" }}>
                  {pkg.blocked_reason}
                </div>
              )}
              {pkg.downloading && (
                <div className="space-y-1">
                  <div className="h-1.5 rounded-full overflow-hidden" style={{ background: "var(--vd-border-strong)" }}>
                    <div
                      className="h-full transition-all"
                      style={{ width: `${pct}%`, background: "var(--vd-transcribing)" }}
                    />
                  </div>
                  <div className="flex justify-between items-center text-[10px]">
                    <span>{pct}%</span>
                    <button
                      type="button"
                      className="vd-btn"
                      onClick={() => invoke("cancel_runtime_package", { id: pkg.id }).catch(() => {})}
                    >
                      {t("runtime.cancel")}
                    </button>
                  </div>
                </div>
              )}
              <div className="flex flex-wrap gap-2">
                {!pkg.system && !pkg.installed && !pkg.downloading && (
                  <button
                    type="button"
                    className="vd-btn-cta"
                    disabled={!!pkg.blocked_reason}
                    title={pkg.blocked_reason ?? undefined}
                    onClick={() => {
                      setPackageStatus(t("runtime.starting"));
                      invoke("install_runtime_package", { id: pkg.id }).catch((e) =>
                        setPackageStatus(String(e)),
                      );
                    }}
                  >
                    {t("runtime.install")}
                  </button>
                )}
                {(pkg.installed || pkg.has_files) && !pkg.downloading && (
                  <>
                    <button
                      type="button"
                      className="vd-btn-danger"
                      onClick={() =>
                        invoke("remove_runtime_package", { id: pkg.id })
                          .then(refreshPackages)
                          .catch((e) => setPackageStatus(String(e)))
                      }
                    >
                      {t("runtime.remove")}
                    </button>
                    {pkg.installed && (
                      <button
                        type="button"
                        className="vd-btn"
                        onClick={() =>
                          import("@tauri-apps/plugin-process").then(({ relaunch }) => relaunch())
                        }
                      >
                        {t("runtime.restart")}
                      </button>
                    )}
                  </>
                )}
              </div>
            </div>
          );
        })}
        {packageStatus && (
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {packageStatus}
          </div>
        )}
      </div>
    </div>
  );
}

export function SystemTab({ deck, checkTick }: { deck: DeckState; checkTick: number }) {
  const {
    t,
    theme,
    setTheme,
    autostart,
    toggleAutostart,
    silentUpdate,
    setSilentUpdate,
    installAvailableUpdate,
    updateInstalling,
    updateError,
    appBehavior,
    saveAppBehavior,
    statusFileError,
    diagnostics,
    refreshDiagnostics,
    version,
    exportSettings,
    importSettings,
    backupStatus,
  } = deck;

  const [stats, setStats] = useState<HistoryStats | null>(null);
  const [diarizationReady, setDiarizationReady] = useState<boolean | null>(null);
  useEffect(() => {
    if (!appBehavior?.experimental_enabled) return;
    invoke<import("../types").RuntimePackageStatus[]>("list_runtime_packages")
      .then((list) =>
        setDiarizationReady(
          list.some(
            (pkg) =>
              (pkg.id === "diarization-sortformer" ||
                pkg.id === "diarization-nemotron") &&
              pkg.installed,
          ),
        ),
      )
      .catch(() => {});
  }, [appBehavior?.experimental_enabled]);
  const [statusFile, setStatusFile] = useState(appBehavior?.status_file ?? "auto");
  const [downloadLimit, setDownloadLimit] = useState(String(appBehavior?.download_limit_kbps ?? 0));
  useEffect(() => {
    setDownloadLimit(String(appBehavior?.download_limit_kbps ?? 0));
  }, [appBehavior?.download_limit_kbps]);
  const commitDownloadLimit = () => {
    const parsed = Number(downloadLimit);
    const raw = Number.isFinite(parsed) && parsed > 0 ? Math.round(parsed) : 0;
    const clamped = raw === 0 ? 0 : Math.min(100000, Math.max(32, raw));
    setDownloadLimit(String(clamped));
    if (clamped !== (appBehavior?.download_limit_kbps ?? 0)) {
      saveAppBehavior({ download_limit_kbps: clamped });
    }
  };
  const [sync, setSync] = useState<import("../types").SyncState | null>(null);
  const [compute, setCompute] = useState<import("../types").ComputeInfo | null>(null);
  const [uiLanguage, setUiLanguage] = useState("auto");
  useEffect(() => {
    setStatusFile(appBehavior?.status_file ?? "auto");
  }, [appBehavior?.status_file]);
  useEffect(() => {
    invoke<string>("get_ui_language").then(setUiLanguage).catch(() => {});
    const listener = listen<string>("ui-language-changed", (e) => setUiLanguage(e.payload));
    return () => {
      listener.then((f) => f()).catch(() => {});
    };
  }, []);
  const refreshCompute = () => {
    invoke<import("../types").ComputeInfo>("get_compute_info").then(setCompute).catch(() => {});
  };
  useEffect(() => {
    refreshCompute();
  }, []);
  const [codeInput, setCodeInput] = useState("");
  const [relayUrl, setRelayUrl] = useState("");
  const [syncStatus, setSyncStatus] = useState("");
  // #688: the relay and the HF mirror load asynchronously; a blur before
  // they arrive must not save the empty default over the stored value.
  const relayLoaded = useRef(false);
  const relayEdited = useRef(false);
  const hfLoaded = useRef(false);
  const hfEdited = useRef(false);
  useEffect(() => {
    invoke<import("../types").SyncState>("get_sync_state")
      .then((s) => {
        setSync(s);
        if (!relayEdited.current) setRelayUrl(s.relay);
        relayLoaded.current = true;
      })
      .catch(() => {});
  }, []);
  useEffect(() => {
    invoke<HistoryStats>("get_history_stats").then(setStats).catch(() => {});
  }, []);
  const [updateStatus, setUpdateStatus] = useState("");
  const [hfEndpoint, setHfEndpoint] = useState("");
  const [hfStatus, setHfStatus] = useState("");
  useEffect(() => {
    invoke<string>("get_hf_endpoint")
      .then((value) => {
        if (!hfEdited.current) setHfEndpoint(value);
        hfLoaded.current = true;
      })
      .catch(() => {});
  }, []);
  const [loopback, setLoopback] = useState<LoopbackState | null>(null);
  const [loopbackPort, setLoopbackPort] = useState("47893");
  const [loopbackStatus, setLoopbackStatus] = useState("");
  const [crashReports, setCrashReports] = useState<
    { id: string; created_at: string; version: string; message: string }[]
  >([]);
  const [crashPreview, setCrashPreview] = useState<{ id: string; body: string } | null>(null);
  const [crashStatus, setCrashStatus] = useState("");
  const [modelsDir, setModelsDir] = useState<import("../types").ModelsDirInfo | null>(null);
  const [modelsDirPath, setModelsDirPath] = useState("");
  const [modelsDirStatus, setModelsDirStatus] = useState("");
  const refreshModelsDir = () => {
    invoke<import("../types").ModelsDirInfo>("get_models_dir")
      .then(setModelsDir)
      .catch((e) => setModelsDirStatus(String(e)));
  };
  useEffect(() => {
    refreshModelsDir();
  }, []);
  const applyModelsDir = async (raw: string) => {
    const value = raw.trim();
    const sizeGb = (modelsDir?.size_bytes ?? 0) / 1024 ** 3;
    if (sizeGb >= 10) {
      const ok = window.confirm(t("about.models_dir_confirm", { gb: sizeGb.toFixed(1) }));
      if (!ok) return;
    }
    setModelsDirStatus(t("about.models_dir_working"));
    try {
      const info = await invoke<import("../types").ModelsDirInfo>("set_models_dir", {
        path: value,
      });
      setModelsDir(info);
      setModelsDirPath("");
      setModelsDirStatus(t("about.models_dir_done"));
    } catch (e) {
      setModelsDirStatus(String(e));
    }
  };
  const pickModelsDir = async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const dir = await open({ directory: true });
      if (typeof dir === "string" && dir) {
        setModelsDirPath(dir);
        await applyModelsDir(dir);
      }
    } catch {
      // The path field remains available when the native dialog is closed.
    }
  };
  const refreshCrashReports = () => {
    invoke<{ id: string; created_at: string; version: string; message: string }[]>(
      "list_crash_reports",
    )
      .then((list) => setCrashReports(Array.isArray(list) ? list : []))
      .catch(() => {});
  };
  useEffect(() => {
    refreshCrashReports();
  }, []);

  useEffect(() => {
    invoke<LoopbackState>(
      "get_loopback_api_state",
    )
      .then((state) => {
        if (!state) return;
        setLoopback(state);
        setLoopbackPort(String(state.port));
      })
      .catch(() => {});
  }, []);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const [pendingUpdate, setPendingUpdate] = useState<string | null>(null);
  const [pendingAutoUpdate, setPendingAutoUpdate] = useState<string | null>(null);
  const [updateChannel, setUpdateChannel] = useState("stable");
  const [releases, setReleases] = useState<
    { tag: string; name: string; published_at: string; prerelease: boolean }[] | null
  >(null);
  const [rollbackStatus, setRollbackStatus] = useState("");
  useEffect(() => {
    invoke<string>("get_update_channel").then(setUpdateChannel).catch(() => {});
  }, []);
  const installing = updateInstalling;

  useEffect(() => {
    invoke<string | null>("get_pending_update")
      .then((v) => setPendingAutoUpdate(v ?? null))
      .catch(() => {});
    const staged = listen<string>("update-staged", (e) => setPendingAutoUpdate(e.payload));
    const cleared = listen("update-staged-cleared", () => setPendingAutoUpdate(null));
    return () => {
      staged.then((f) => f()).catch(() => {});
      cleared.then((f) => f()).catch(() => {});
    };
  }, []);

  const checkUpdates = async () => {
    setUpdateStatus(t("about.checking"));
    setPendingUpdate(null);
    try {
      // Ask the backend, which follows the selected stable/beta channel.
      const found = await invoke<string | null>("check_updates_now", { force: true });
      if (!found) {
        setUpdateStatus(t("about.up_to_date"));
        return;
      }
      setUpdateStatus(t("about.available", { version: found }));
      setPendingUpdate(found);
    } catch (e) {
      setUpdateStatus(t("about.update_error", { error: String(e) }));
    }
  };

  const installUpdate = async () => {
    if (!pendingUpdate) return;
    setUpdateStatus(t("about.installing"));
    await installAvailableUpdate();
  };

  const lastCheck = useRef(0);
  useEffect(() => {
    if (checkTick > 0 && checkTick !== lastCheck.current) {
      lastCheck.current = checkTick;
      void checkUpdates();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [checkTick]);

  return (
    <div className="space-y-4">
      <h1 className="text-lg font-bold tracking-tight m-0">{t("about.title")}</h1>

      <div className="vd-card p-4 space-y-3 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("stats.title")}
        </div>
        <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
          {[
            [t("stats.entries"), stats?.entries ?? 0],
            [t("stats.words"), stats?.words ?? 0],
            [t("stats.minutes"), Math.round((stats?.duration_secs ?? 0) / 60)],
            [t("stats.favorites"), stats?.favorites ?? 0],
          ].map(([label, value]) => (
            <div key={String(label)} className="vd-subcard px-3 py-2">
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>{label}</div>
              <div className="mono text-lg font-bold">{value}</div>
            </div>
          ))}
        </div>
        {stats && Object.keys(stats.models ?? {}).length > 0 && (
          <div className="flex flex-wrap gap-2">
            {Object.entries(stats.models ?? {}).map(([name, count]) => (
              <span key={name} className="text-[11px] px-2 py-0.5 rounded-full" style={{ background: "var(--vd-pill-bg)" }}>
                {name}: {count}
              </span>
            ))}
          </div>
        )}
        {stats && Object.keys(stats.apps ?? {}).length > 0 && (
          <div className="space-y-1">
            <div className="text-[10px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("stats.apps")}
            </div>
            <div className="flex flex-wrap gap-2">
              {Object.entries(stats.apps ?? {})
                .sort((a, b) => b[1] - a[1])
                .slice(0, 5)
                .map(([name, count]) => (
                  <span key={name} className="text-[11px] px-2 py-0.5 rounded-full" style={{ background: "var(--vd-pill-bg)" }}>
                    {name}: {count}
                  </span>
                ))}
            </div>
          </div>
        )}
        {stats && (
          <div className="flex items-end gap-[3px] h-8">
            {(stats.daily ?? []).map((d) => {
              const max = Math.max(1, ...(stats.daily ?? []).map((x) => x.count));
              return (
                <span
                  key={d.date}
                  title={`${d.date}: ${d.count}`}
                  style={{
                    flex: 1,
                    height: `${Math.max(8, (d.count / max) * 100)}%`,
                    background: d.count > 0 ? "var(--vd-accent)" : "var(--vd-border-strong)",
                    borderRadius: 2,
                  }}
                />
              );
            })}
          </div>
        )}
      </div>

      <div className="vd-card p-4 space-y-3 text-xs">
        <div className="flex items-center justify-between">
          <span className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
            {t("sync.title")}
          </span>
          <span className="text-[10px]" style={{ color: "var(--vd-muted)" }}>{t("sync.free")}</span>
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("sync.e2e_hint")}
        </p>
        <div className="flex items-center gap-2">
          <span className="mono text-sm tracking-widest">{sync?.code || "—"}</span>
          <button
            type="button"
            className="vd-btn"
            disabled={!sync?.code}
            onClick={() => {
              if (!sync?.code) return;
              void writeClipboardText(sync.code).then((ok) => {
                if (!ok) setSyncStatus(t("history.copy_failed"));
              });
            }}
          >
            {t("history.copy")}
          </button>
          <button
            type="button"
            className="vd-btn-cta"
            onClick={() =>
              invoke<string>("sync_generate")
                .then((code) => {
                  setSyncStatus(t("sync.generated", { code }));
                  invoke<import("../types").SyncState>("get_sync_state").then((s) => {
                    setSync(s);
                    setRelayUrl(s.relay);
                  }).catch(() => {});
                })
                .catch((e) => setSyncStatus(String(e)))
            }
          >
            {t("sync.generate")}
          </button>
        </div>
        <div className="flex gap-2">
          <input
            className="vd-input flex-1 mono"
            maxLength={14}
            placeholder={t("sync.code_hint")}
            value={codeInput}
            onChange={(e) =>
              setCodeInput(
                e.target.value
                  .toUpperCase()
                  .replace(/[^A-Z0-9-]/g, "")
                  .slice(0, 14),
              )
            }
          />
          <button
            type="button"
            className="vd-btn"
            onClick={() =>
              invoke("sync_pull", { code: codeInput.trim() || null })
                .then(() => setSyncStatus(t("sync.done")))
                .catch((e) => setSyncStatus(String(e)))
            }
          >
            {t("sync.pull")}
          </button>
          <button
            type="button"
            className="vd-btn"
            disabled={!sync?.code}
            onClick={() =>
              invoke("sync_push")
                .then(() => setSyncStatus(t("sync.pushed")))
                .catch((e) => setSyncStatus(String(e)))
            }
          >
            {t("sync.push")}
          </button>
        </div>
        <div className="flex items-center gap-2">
          <span style={{ color: "var(--vd-muted)" }}>{t("sync.relay")}</span>
          <input
            className="vd-input flex-1 mono"
            value={relayUrl}
            onChange={(e) => {
              relayEdited.current = true;
              setRelayUrl(e.target.value);
            }}
            onBlur={() => {
              if (relayLoaded.current) {
                invoke("set_sync_relay", { url: relayUrl }).catch(() => {});
              }
            }}
          />
        </div>
        {syncStatus && (
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>{syncStatus}</div>
        )}
        {sync?.last_sync && (
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {t("sync.last", { date: new Date(Number(sync.last_sync) * 1000).toLocaleString() })}
          </div>
        )}
      </div>

      <div className="vd-card p-4 space-y-2 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("compute.title")}
        </div>
        <div className="flex items-center justify-between gap-2">
          <span>{t("compute.backend")}</span>
          <select
            className="vd-input w-40"
            value={compute?.backend ?? "auto"}
            onChange={(e) =>
              invoke("set_compute_backend", { backend: e.target.value })
                .then(refreshCompute)
                .catch(() => {})
            }
          >
            <option value="auto">Auto</option>
            <option value="cpu">CPU</option>
            <option value="vulkan" disabled={!compute?.available.vulkan}>Vulkan</option>
            <option
              value="cuda"
              disabled={!compute?.available.cuda || !!compute?.cuda_blocked_reason}
            >
              CUDA
            </option>
            {compute?.available.metal && <option value="metal">Metal</option>}
            {compute?.available.rocm && <option value="rocm">ROCm</option>}
          </select>
        </div>
        {(compute?.devices ?? []).some((d) => d.selectable) && (
          <div className="flex items-center justify-between gap-2">
            <span>{t("compute.device")}</span>
            <select
              className="vd-input w-64"
              value={compute?.device && compute.device_available ? compute.device : ""}
              onChange={(e) =>
                invoke("set_compute_device", { device: e.target.value || null })
                  .then(refreshCompute)
                  .catch(() => {})
              }
            >
              <option value="">{t("compute.device_auto")}</option>
              {(compute?.devices ?? [])
                .filter((d) => d.selectable)
                .map((d) => (
                  <option key={d.key} value={d.key}>
                    {d.name}
                    {d.description && d.description !== d.name ? ` — ${d.description}` : ""}
                    {d.memory_total > 0
                      ? ` (${(d.memory_total / 1024 ** 3).toFixed(1)} GB)`
                      : ""}
                  </option>
                ))}
            </select>
          </div>
        )}
        {compute?.device && !compute.device_available && (
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {t("compute.device_missing")}
          </div>
        )}
        <div className="text-[10px] mono" style={{ color: "var(--vd-muted)" }}>
          {compute && compute.devices.length > 0
            ? compute.devices.map((d) => `${d.name} [${d.kind}]`).join(" · ")
            : "—"}
        </div>
        {compute && !compute.available.vulkan && !compute.available.cuda && (
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {t("compute.no_gpu_build")}
          </div>
        )}
        {compute?.cuda_blocked_reason && (
          <div className="text-[10px]" style={{ color: "var(--vd-danger)" }}>
            {compute.cuda_blocked_reason}
          </div>
        )}
        {compute && !compute.available.cuda && (
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {t("compute.cuda_hint")}
          </div>
        )}
      </div>

      <div className="vd-card p-4 space-y-2 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("backup.title")}
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("backup.hint")}
        </p>
        <div className="flex gap-2">
          <button type="button" className="vd-btn" onClick={() => void exportSettings()}>
            {t("backup.export")}
          </button>
          <button type="button" className="vd-btn" onClick={() => void importSettings()}>
            {t("backup.import")}
          </button>
        </div>
        {backupStatus && (
          <p role="status" className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
            {backupStatus}
          </p>
        )}
      </div>

      <ImportHubCard />

      <div className="vd-card p-4 space-y-2 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("loopback.title")}
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("loopback.hint")}
        </p>
        <div className="flex justify-between items-center">
          <span>{t("loopback.enabled")}</span>
          <Switch label={t("loopback.enabled")}
            checked={loopback?.enabled ?? false}
            onToggle={() => {
              if (!loopback) return;
              const port = Number(loopbackPort);
              if (!Number.isInteger(port) || port < 1024 || port > 65535) {
                setLoopbackStatus(t("loopback.bad_port"));
                return;
              }
              setLoopbackStatus("");
              invoke<LoopbackState>(
                "set_loopback_api",
                { enabled: !loopback.enabled, port },
              )
                .then(setLoopback)
                .catch((e) => setLoopbackStatus(String(e)));
            }}
          />
        </div>
        <div className="flex justify-between items-center gap-2">
          <span>{t("loopback.port")}</span>
          <input
            className="vd-input w-24 mono"
            value={loopbackPort}
            onChange={(e) => setLoopbackPort(e.target.value)}
            onBlur={() => {
              const port = Number(loopbackPort);
              if (!loopback) return;
              if (!Number.isInteger(port) || port < 1024 || port > 65535) {
                setLoopbackPort(String(loopback.port));
                setLoopbackStatus(t("loopback.bad_port"));
                return;
              }
              if (port === loopback.port) return;
              invoke<LoopbackState>(
                "set_loopback_api",
                { enabled: loopback.enabled, port },
              )
                .then(setLoopback)
                .catch((e) => setLoopbackStatus(String(e)));
            }}
          />
        </div>
        <div className="flex justify-between items-center">
          <span>{t("loopback.mcp")}</span>
          <Switch label={t("loopback.mcp")}
            checked={loopback?.mcp_enabled ?? false}
            onToggle={() => {
              if (!loopback) return;
              invoke<LoopbackState>(
                "set_mcp",
                { enabled: !loopback.mcp_enabled, allowControl: loopback.mcp_allow_control },
              )
                .then(setLoopback)
                .catch((e) => setLoopbackStatus(String(e)));
            }}
          />
        </div>
        <div className="flex justify-between items-center">
          <span>{t("loopback.mcp_control")}</span>
          <Switch label={t("loopback.mcp_control")}
            checked={loopback?.mcp_allow_control ?? false}
            onToggle={() => {
              if (!loopback) return;
              invoke<LoopbackState>(
                "set_mcp",
                { enabled: loopback.mcp_enabled, allowControl: !loopback.mcp_allow_control },
              )
                .then(setLoopback)
                .catch((e) => setLoopbackStatus(String(e)));
            }}
          />
        </div>
        <div className="flex justify-between items-center gap-2">
          <span>{t("loopback.save_history")}</span>
          <Switch label={t("loopback.save_history")}
            checked={loopback?.save_history ?? false}
            onToggle={() => {
              if (!loopback) return;
              invoke<LoopbackState>(
                "set_loopback_api_history",
                { enabled: !loopback.save_history },
              )
                .then(setLoopback)
                .catch((e) => setLoopbackStatus(String(e)));
            }}
          />
        </div>
        <p className="text-[10px] m-0 leading-snug" style={{ color: "var(--vd-muted)" }}>
          {t("loopback.hint_save_history")}
        </p>
        <p className="text-[10px] m-0 leading-snug" style={{ color: "var(--vd-muted)" }}>
          {t("loopback.mcp_hint")}
        </p>
        <div className="mono text-[10px] break-all" style={{ color: "var(--vd-muted)" }}>
          {loopback?.token}
        </div>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className="vd-btn text-[11px]"
            onClick={() => {
              if (!loopback?.token) return;
              void writeClipboardText(loopback.token).then((ok) => {
                setLoopbackStatus(ok ? t("loopback.copied") : t("history.copy_failed"));
              });
            }}
          >
            {t("loopback.copy")}
          </button>
          <button
            type="button"
            className="vd-btn text-[11px]"
            onClick={() =>
              invoke<LoopbackState>(
                "rotate_loopback_token",
              )
                .then(setLoopback)
                .catch((e) => setLoopbackStatus(String(e)))
            }
          >
            {t("loopback.rotate")}
          </button>
        </div>
        {loopbackStatus && (
          <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
            {loopbackStatus}
          </p>
        )}
      </div>

      <div className="vd-card p-4 space-y-2 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("crash.title")}
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("crash.hint")}
        </p>
        <div className="space-y-1" role="group" aria-label={t("crash.include_log_tail")}>
          <div className="flex justify-between items-center gap-2">
            <span>{t("crash.include_log_tail")}</span>
            <Switch
              checked={appBehavior?.crash_report_log_tail ?? false}
              label={t("crash.include_log_tail")}
              onToggle={() =>
                saveAppBehavior({
                  crash_report_log_tail: !(appBehavior?.crash_report_log_tail ?? false),
                })
              }
            />
          </div>
          <div className="text-[10px] leading-snug" style={{ color: "var(--vd-muted)" }}>
            {t("crash.hint_include_log_tail")}
          </div>
        </div>
        {crashReports.length === 0 && (
          <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
            {t("crash.empty")}
          </p>
        )}
        <div className="space-y-2">
          {crashReports.map((report) => (
            <div
              key={report.id}
              className="rounded-lg px-3 py-2 space-y-1"
              style={{ background: "var(--vd-surface-2)" }}
            >
              <div className="flex justify-between gap-2">
                <span className="mono text-[10px]">{report.created_at}</span>
                <span className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                  {report.version}
                </span>
              </div>
              <div className="text-[11px] break-words">{report.message}</div>
              <div className="flex flex-wrap gap-2 pt-1">
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() =>
                    invoke<{ id: string; body: string }>("read_crash_report", { id: report.id })
                      .then(setCrashPreview)
                      .catch(() => {})
                  }
                >
                  {t("crash.preview")}
                </button>
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() => invoke("open_crash_report_issue", { id: report.id }).catch(() => {})}
                >
                  {t("crash.issue")}
                </button>
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() =>
                    invoke("delete_crash_report", { id: report.id })
                      .then(refreshCrashReports)
                      .catch(() => {})
                  }
                >
                  {t("crash.delete")}
                </button>
              </div>
            </div>
          ))}
        </div>
        {crashPreview && (
          <div className="space-y-1">
            <pre
              className="text-[10px] leading-snug whitespace-pre-wrap max-h-64 overflow-y-auto rounded-lg p-2"
              style={{ background: "var(--vd-surface-2)" }}
            >
              {crashPreview.body}
            </pre>
            <div className="flex gap-2">
              <button
                type="button"
                className="vd-btn text-[11px]"
                onClick={() => {
                  void writeClipboardText(crashPreview.body).then((ok) => {
                    setCrashStatus(ok ? "" : t("history.copy_failed"));
                  });
                }}
              >
                {t("crash.copy")}
              </button>
              <button
                type="button"
                className="vd-btn text-[11px]"
                onClick={() => {
                  setCrashPreview(null);
                  setCrashStatus("");
                }}
              >
                {t("crash.close")}
              </button>
            </div>
            {crashStatus && (
              <div className="text-[10.5px]" style={{ color: "var(--vd-danger)" }}>
                {crashStatus}
              </div>
            )}
          </div>
        )}
      </div>

      <div className="vd-card p-4 space-y-2 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("about.models_dir_title")}
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("about.models_dir_hint")}
        </p>
        {modelsDir && (
          <>
            <div className="mono text-[11px] break-all">{modelsDir.current}</div>
            <div className="text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
              {t("about.models_dir_stats", {
                files: modelsDir.files,
                gb: (modelsDir.size_bytes / 1024 ** 3).toFixed(2),
              })}
            </div>
          </>
        )}
        <div className="flex flex-wrap gap-2 items-center">
          <input
            type="text"
            className="vd-input mono flex-1 min-w-[200px]"
            aria-label={t("about.models_dir_path")}
            placeholder={t("about.models_dir_path")}
            value={modelsDirPath}
            onChange={(e) => setModelsDirPath(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void applyModelsDir(modelsDirPath);
            }}
          />
          <button
            type="button"
            className="vd-btn text-[11px]"
            onClick={() => void pickModelsDir()}
          >
            <FolderOpen size={12} />
            <span>{t("about.models_dir_choose")}</span>
          </button>
          <button
            type="button"
            className="vd-btn text-[11px]"
            onClick={() => void applyModelsDir(modelsDirPath)}
          >
            <span>{t("about.models_dir_move")}</span>
          </button>
          {modelsDir?.custom && (
            <button
              type="button"
              className="vd-btn text-[11px]"
              onClick={() => void applyModelsDir("")}
            >
              <span>{t("about.models_dir_reset")}</span>
            </button>
          )}
        </div>
        {modelsDirStatus && (
          <div className="text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
            {modelsDirStatus}
          </div>
        )}
      </div>

      <div className="vd-card p-4 space-y-2 text-xs">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("hf.title")}
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("hf.hint")}
        </p>
        <input
          className="vd-input mono w-full"
          placeholder="https://huggingface.co"
          value={hfEndpoint}
          onChange={(e) => {
            hfEdited.current = true;
            setHfEndpoint(e.target.value);
          }}
          onBlur={() => {
            // Before the stored mirror arrives the field holds "": saving
            // it would clear the mirror (#688).
            if (!hfLoaded.current) return;
            setHfStatus("");
            invoke<string>("set_hf_endpoint", { url: hfEndpoint })
              .then((normalized) => {
                setHfEndpoint(normalized);
                setHfStatus(normalized ? t("hf.saved") : t("hf.cleared"));
              })
              .catch((e) => setHfStatus(String(e)));
          }}
        />
        {hfStatus && (
          <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
            {hfStatus}
          </p>
        )}
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-4 text-xs">
        <div className="vd-card p-4 space-y-3">
          <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
            {t("about.app_section")}
          </div>

          <div className="flex justify-between items-center">
            <HintLabel
              text={t("general.autostart")}
              hint={t("general.hint_autostart")}
            />
            <Switch label={t("general.autostart")} checked={autostart} onToggle={toggleAutostart} />
          </div>

          <div className="space-y-1">
            <div className="flex justify-between items-center">
              <span>{t("about.silent_updates")}</span>
              <Switch label={t("about.silent_updates")}
                checked={silentUpdate}
                onToggle={() => {
                  const next = !silentUpdate;
                  setSilentUpdate(next);
                  if (!next) setPendingAutoUpdate(null);
                  if (next && !(appBehavior?.update_checks_enabled ?? true)) {
                    saveAppBehavior({ update_checks_enabled: true });
                  }
                  invoke("set_update_silent", { silent: next }).catch(() =>
                    setSilentUpdate(!next),
                  );
                }}
              />
            </div>
            <div className="text-[10px] leading-snug" style={{ color: "var(--vd-muted)" }}>
              {t("about.silent_updates_hint")}
            </div>
            {pendingAutoUpdate && (
              <div className="flex items-center justify-between gap-2 text-[10px] leading-snug">
                <span style={{ color: "var(--vd-accent-text)" }}>
                  {t("about.update_ready", { version: pendingAutoUpdate })}
                </span>
                <button
                  type="button"
                  className="vd-btn shrink-0"
                  disabled={updateInstalling}
                  onClick={() => void installAvailableUpdate()}
                >
                  {t("about.restart_update")}
                </button>
              </div>
            )}
          </div>

          <div className="flex justify-between items-center">
            <HintLabel text={t("about.update_channel")} hint={t("about.hint_update_channel")} />
            <select
              className="vd-input w-32"
              value={updateChannel}
              onChange={(e) => {
                const next = e.target.value;
                const prev = updateChannel;
                setUpdateChannel(next);
                setPendingUpdate(null);
                setUpdateStatus("");
                invoke("set_update_channel", { channel: next }).catch((err) => {
                  setUpdateChannel(prev);
                  setUpdateStatus(t("about.update_error", { error: String(err) }));
                });
              }}
            >
              <option value="stable">{t("about.channel_stable")}</option>
              <option value="beta">{t("about.channel_beta")}</option>
            </select>
          </div>

          <div className="space-y-1">
            <div className="flex justify-between items-center">
              <HintLabel text={t("about.rollback")} hint={t("about.hint_rollback")} />
              <button
                type="button"
                className="vd-btn"
                onClick={() => {
                  setRollbackStatus("");
                  invoke<{ tag: string; name: string; published_at: string; prerelease: boolean }[]>(
                    "list_update_releases",
                  )
                    .then(setReleases)
                    .catch((e) => setRollbackStatus(String(e)));
                }}
              >
                {t("about.rollback_show")}
              </button>
            </div>
            {releases?.map((r) => (
              <div key={r.tag} className="flex justify-between items-center gap-2 text-[10.5px]">
                <span className="mono">
                  {r.tag}
                  {r.prerelease ? " · beta" : ""}
                </span>
                <button
                  type="button"
                  className="vd-btn"
                  onClick={() => {
                    if (!window.confirm(t("about.rollback_confirm", { version: r.tag }))) return;
                    setRollbackStatus(t("about.rollback_installing", { version: r.tag }));
                    invoke("install_release_version", { tag: r.tag }).catch((e) =>
                      setRollbackStatus(String(e)),
                    );
                  }}
                >
                  {t("about.rollback_install")}
                </button>
              </div>
            ))}
            {releases && releases.length === 0 && (
              <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                {t("about.rollback_empty")}
              </div>
            )}
            {rollbackStatus && (
              <div className="text-[10px] leading-snug" style={{ color: "var(--vd-muted)" }}>
                {rollbackStatus}
              </div>
            )}
          </div>

          <div className="flex justify-between items-center">
            <span>{t("about.show_tray")}</span>
            <Switch label={t("about.show_tray")}
              checked={appBehavior?.show_tray_icon ?? true}
              onToggle={() =>
                saveAppBehavior({ show_tray_icon: !(appBehavior?.show_tray_icon ?? true) })
              }
            />
          </div>

          {(appBehavior?.show_tray_icon ?? true) && (
            <div className="flex justify-between items-center">
              <span>{t("about.start_hidden")}</span>
              <Switch label={t("about.start_hidden")}
                checked={appBehavior?.start_hidden ?? true}
                onToggle={() =>
                  saveAppBehavior({ start_hidden: !(appBehavior?.start_hidden ?? true) })
                }
              />
            </div>
          )}

          <div className="flex justify-between items-center">
            <span>{t("about.log_level")}</span>
            <select
              className="vd-input w-32"
              value={appBehavior?.log_level ?? "info"}
              onChange={(e) => saveAppBehavior({ log_level: e.target.value })}
            >
              <option value="info">{t("about.log_info")}</option>
              <option value="debug">{t("about.log_debug")}</option>
              <option value="warn">{t("about.log_warn")}</option>
            </select>
          </div>

          <div className="space-y-1">
            <span>{t("about.status_file")}</span>
            <input
              className="vd-input mono w-full"
              value={statusFile}
              onChange={(e) => setStatusFile(e.target.value)}
              onBlur={() => saveAppBehavior({ status_file: statusFile })}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.currentTarget.blur();
              }}
            />
            <div className="text-[10px] leading-snug" style={{ color: "var(--vd-muted)" }}>
              {t("about.status_file_hint")}
            </div>
            {statusFileError && (
              <div className="text-[10px] leading-snug" style={{ color: "var(--vd-danger)" }}>
                {statusFileError}
              </div>
            )}
          </div>

          <div className="space-y-1">
            <div className="flex justify-between items-center">
              <span>{t("about.update_checks")}</span>
              <Switch label={t("about.update_checks")}
                checked={appBehavior?.update_checks_enabled ?? true}
                onToggle={() =>
                  saveAppBehavior({
                    update_checks_enabled: !(appBehavior?.update_checks_enabled ?? true),
                  })
                }
              />
            </div>
            <div className="text-[10px] leading-snug" style={{ color: "var(--vd-muted)" }}>
              {t("about.update_checks_hint")}
            </div>
          </div>

          <div className="space-y-1">
            <div className="flex justify-between items-center">
              <span>{t("about.download_limit")}</span>
              <input
                type="number"
                min={0}
                max={100000}
                step={64}
                className="vd-input mono w-24 text-right"
                aria-label={t("about.download_limit")}
                value={downloadLimit}
                onChange={(e) => setDownloadLimit(e.target.value)}
                onBlur={commitDownloadLimit}
                onKeyDown={(e) => {
                  if (e.key === "Enter") e.currentTarget.blur();
                }}
              />
            </div>
            <div className="text-[10px] leading-snug" style={{ color: "var(--vd-muted)" }}>
              {t("about.download_limit_hint")}
            </div>
          </div>

          <div className="flex justify-between items-center">
            <span>{t("about.whats_new_toggle")}</span>
            <Switch label={t("about.whats_new_toggle")}
              checked={appBehavior?.show_whats_new_on_update ?? true}
              onToggle={() =>
                saveAppBehavior({
                  show_whats_new_on_update: !(appBehavior?.show_whats_new_on_update ?? true),
                })
              }
            />
          </div>

          <div className="flex justify-between items-center">
            <span>{t("theme.label")}</span>
            <Segmented
              value={theme}
              options={[
                { value: "dark", label: t("theme.dark") },
                { value: "light", label: t("theme.light") },
              ]}
              onChange={setTheme}
            />
          </div>

          <div className="flex justify-between items-center">
            <span>{t("about.language")}</span>
            <select
              className="vd-input w-40"
              value={uiLanguage}
              onChange={(e) => {
                const value = e.target.value;
                const previous = uiLanguage;
                setUiLanguage(value);
                invoke("set_ui_language", {
                  language: value === "auto" ? null : value,
                }).catch(() => setUiLanguage(previous));
              }}
            >
              <option value="auto">{t("about.language_auto")}</option>
              <option value="en">English</option>
              <option value="ru">Русский</option>
              <option value="zh">中文</option>
              <option value="hi">हिन्दी</option>
              <option value="es">Español</option>
              <option value="fr">Français</option>
              <option value="ar">العربية</option>
              <option value="pt">Português</option>
              <option value="de">Deutsch</option>
              <option value="ja">日本語</option>
            </select>
          </div>

          <div
            className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t"
            style={{ borderColor: "var(--vd-border)" }}
          >
            <span className="mono" style={{ color: "var(--vd-muted)" }}>
              v{version} · transcribe.cpp
            </span>
            <div className="flex items-center gap-2">
              {updateStatus && (
                <span className="vd-subcard px-2 py-0.5 text-[11px]">{updateStatus}</span>
              )}
              {updateError && (
                <span className="vd-subcard px-2 py-0.5 text-[11px]" style={{ color: "var(--vd-danger)" }}>
                  {t("about.update_error", { error: updateError })}
                </span>
              )}
              {pendingUpdate ? (
                <>
                  <button type="button" className="vd-btn-cta" onClick={installUpdate} disabled={installing}>
                    {t("about.install")}
                  </button>
                  <button
                    type="button"
                    className="vd-btn"
                    onClick={() => {
                      setPendingUpdate(null);
                      setUpdateStatus("");
                    }}
                    disabled={installing}
                  >
                    {t("about.later")}
                  </button>
                </>
              ) : (
                <button type="button" className="vd-btn" onClick={checkUpdates} disabled={installing}>
                  {t("about.check_updates")}
                </button>
              )}
            </div>
          </div>
        </div>

        <div className="vd-card p-4 space-y-3">
          <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
            {t("about.diagnostics")}
          </div>

          <div className="flex justify-between items-center">
            <span>{t("about.worker")}</span>
            <span
              className="font-semibold"
              style={{ color: diagnostics?.worker_alive ? "var(--vd-success)" : "var(--vd-danger)" }}
            >
              ● {diagnostics ? (diagnostics.worker_alive ? t("about.worker_alive") : t("about.worker_dead")) : "—"}
            </span>
          </div>

          <div className="flex justify-between items-center gap-2">
            <span>{t("about.active_model")}</span>
            <span className="mono text-[11px] truncate max-w-[200px]" style={{ color: "var(--vd-muted)" }}>
              {diagnostics?.model ? diagnostics.model.split(/[\\/]/).pop() : "—"}
            </span>
          </div>

          <div className="flex justify-between items-center gap-2">
            <span>{t("about.licenses")}</span>
            <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
              GigaAM (MIT) · Whisper (Apache-2.0)
            </span>
          </div>

          <div className="flex flex-wrap gap-2 pt-2 border-t" style={{ borderColor: "var(--vd-border)" }}>
            <button type="button" className="vd-btn" onClick={refreshDiagnostics}>
              <RefreshCw size={12} />
              <span>{t("about.refresh")}</span>
            </button>
            <button type="button" className="vd-btn" onClick={() => invoke("open_logs").catch(() => {})}>
              <FolderOpen size={12} />
              <span>{t("about.open_logs")}</span>
            </button>
            <button
              type="button"
              className="vd-btn"
              onClick={() =>
                invoke("restart_engine")
                  .then(refreshDiagnostics)
                  .catch(() => {})
              }
            >
              <RotateCw size={12} />
              <span>{t("about.restart_engine")}</span>
            </button>
          </div>
        </div>
      </div>

      <div className="vd-card p-4 space-y-3 text-xs">
        <div className="flex items-center justify-between gap-2">
          <div>
            <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("about.experimental")}
            </div>
            <div className="text-[11px] mt-0.5" style={{ color: "var(--vd-muted)" }}>
              {t("about.experimental_hint")}
            </div>
          </div>
          <Switch label={t("about.experimental")}
            checked={appBehavior?.experimental_enabled ?? false}
            onToggle={() =>
              saveAppBehavior({
                experimental_enabled: !(appBehavior?.experimental_enabled ?? false),
              })
            }
          />
        </div>
        <div className="flex justify-between items-center">
          <span>{t("about.file_transcription")}</span>
          <Switch label={t("about.file_transcription")}
            checked={appBehavior?.file_transcription_enabled ?? true}
            onToggle={() =>
              saveAppBehavior({
                file_transcription_enabled: !(
                  appBehavior?.file_transcription_enabled ?? true
                ),
              })
            }
          />
        </div>
        <div className="flex justify-between items-center">
          <span>{t("about.file_save_txt")}</span>
          <Switch label={t("about.file_save_txt")}
            checked={appBehavior?.file_save_txt ?? true}
            onToggle={() =>
              saveAppBehavior({ file_save_txt: !(appBehavior?.file_save_txt ?? true) })
            }
          />
        </div>
        <div className="flex justify-between items-center">
          <span>{t("about.file_copy_text")}</span>
          <Switch label={t("about.file_copy_text")}
            checked={appBehavior?.file_copy_text ?? true}
            onToggle={() =>
              saveAppBehavior({ file_copy_text: !(appBehavior?.file_copy_text ?? true) })
            }
          />
        </div>
        {appBehavior?.experimental_enabled && (
          <>
            <div className="flex justify-between items-center">
              <span>{t("about.lazy_stream_close")}</span>
              <Switch label={t("about.lazy_stream_close")}
                checked={appBehavior?.lazy_stream_close ?? true}
                onToggle={() =>
                  saveAppBehavior({
                    lazy_stream_close: !(appBehavior?.lazy_stream_close ?? true),
                  })
                }
              />
            </div>
            <div className="flex justify-between items-center">
              <span>{t("about.stream_preview")}</span>
              <Switch label={t("about.stream_preview")}
                checked={appBehavior?.stream_preview ?? false}
                onToggle={() =>
                  saveAppBehavior({ stream_preview: !(appBehavior?.stream_preview ?? false) })
                }
              />
            </div>
            <div className="flex justify-between items-center">
              <span>{t("about.diarize_files")}</span>
              <Switch label={t("about.diarize_files")}
                checked={appBehavior?.diarize_files ?? false}
                onToggle={() =>
                  saveAppBehavior({ diarize_files: !(appBehavior?.diarize_files ?? false) })
                }
              />
            </div>
            <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
              {t("about.hint_diarize_files")}{" "}
              {diarizationReady === false
                ? t("about.diarization_missing")
                : diarizationReady
                  ? t("about.diarization_installed")
                  : ""}
            </p>
            <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
              {t("about.earshot_unavailable")}
            </p>
          </>
        )}
      </div>

      {diagnostics?.log_tail && (
        <pre
          className="vd-subcard p-3 mono text-[11px] max-h-40 overflow-auto m-0 whitespace-pre-wrap"
          style={{ color: "var(--vd-muted)" }}
        >
          {diagnostics.log_tail}
        </pre>
      )}

      <p className="text-[11.5px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("about.local_only")}
      </p>
    </div>
  );
}

export function VocabTab({ deck }: { deck: DeckState }) {
  const { t } = useTranslation();
  const { writing, saveWriting } = deck;
  const [items, setItems] = useState<import("../types").VocabSuggestion[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [aiBusy, setAiBusy] = useState(false);
  const [status, setStatus] = useState("");
  const vocabRequest = useRef(0);

  const load = (ai: boolean) => {
    const request = ++vocabRequest.current;
    if (ai) setAiBusy(true);
    else setBusy(true);
    setStatus("");
    invoke<import("../types").VocabSuggestion[]>("suggest_vocabulary", { ai })
      .then((list) => {
        if (request === vocabRequest.current) setItems(list);
      })
      .catch((e) => {
        if (request === vocabRequest.current) setStatus(String(e));
      })
      .finally(() => {
        if (request !== vocabRequest.current) return;
        if (ai) setAiBusy(false);
        else setBusy(false);
      });
  };
  useEffect(() => {
    load(false);
  }, []);

  const words = writing?.custom_words ?? [];
  const add = (word: string) => {
    if (!words.some((w) => w.toLowerCase() === word.toLowerCase())) {
      saveWriting({ custom_words: [...words, word] });
    }
    setItems((prev) => prev?.filter((i) => i.word !== word) ?? null);
  };
  const ignore = (word: string) => {
    invoke("ignore_vocabulary_word", { word }).catch(() => {});
    setItems((prev) => prev?.filter((i) => i.word !== word) ?? null);
  };
  const reasonLabel = (reason: string) =>
    t(
      reason === "acronym"
        ? "vocab.reason_acronym"
        : reason === "name"
          ? "vocab.reason_name"
          : reason === "ai"
            ? "vocab.reason_ai"
            : "vocab.reason_frequent",
    );

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-lg font-bold tracking-tight m-0">{t("nav.vocab")}</h1>
        <p className="vd-io-subtitle">{t("vocab.subtitle")}</p>
      </div>
      <WordWizard deck={deck} />
      <LearningCard />
      <div className="vd-card p-4 space-y-3 text-xs">
        <div className="flex flex-wrap gap-2">
          <button type="button" className="vd-btn" onClick={() => load(false)} disabled={busy}>
            <RefreshCw size={14} /> {t("vocab.refresh")}
          </button>
          <button type="button" className="vd-btn" onClick={() => load(true)} disabled={aiBusy}>
            <Sparkles size={14} /> {aiBusy ? t("vocab.ai_busy") : t("vocab.ai")}
          </button>
        </div>
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
          {t("vocab.hint")}
        </p>
        {status && (
          <p className="text-[10.5px] m-0" style={{ color: "var(--vd-danger)" }}>
            {status}
          </p>
        )}
        {items && items.length === 0 && (
          <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
            {t("vocab.empty")}
          </p>
        )}
        <div className="space-y-2">
          {items?.map((item) => (
            <div
              key={item.word}
              className="flex items-center justify-between gap-2 rounded-lg px-3 py-2"
              style={{ background: "var(--vd-surface-2)" }}
            >
              <div className="min-w-0">
                <div className="mono text-[12px] font-semibold truncate">{item.word}</div>
                <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                  {t("vocab.seen", { n: item.count })} · {reasonLabel(item.reason)}
                </div>
              </div>
              <div className="flex gap-1.5 shrink-0">
                <button type="button" className="vd-btn" onClick={() => add(item.word)}>
                  {t("vocab.add")}
                </button>
                <button type="button" className="vd-btn" onClick={() => ignore(item.word)}>
                  {t("vocab.ignore")}
                </button>
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}

type ChatMessage = {
  role: "user" | "assistant";
  text: string;
  sources?: import("../types").ChatSource[];
};

export function ChatTab({ deck }: { deck: DeckState }) {
  const { t } = useTranslation();
  const { history } = deck;
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const endRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [messages, busy]);

  const ask = () => {
    const question = input.trim();
    if (!question || busy) return;
    setInput("");
    setError("");
    setMessages((prev) => [...prev, { role: "user", text: question }]);
    setBusy(true);
    invoke<{ answer: string; sources: import("../types").ChatSource[] }>(
      "history_chat_ask",
      { question },
    )
      .then((reply) =>
        setMessages((prev) => [
          ...prev,
          { role: "assistant", text: reply.answer, sources: reply.sources },
        ]),
      )
      .catch((e) => setError(String(e)))
      .finally(() => setBusy(false));
  };

  const formatDate = (createdAt: string) => {
    const date = new Date(createdAt);
    return Number.isNaN(date.getTime()) ? createdAt : date.toLocaleString();
  };

  return (
    <div className="h-full flex flex-col gap-3">
      <div>
        <h1 className="text-lg font-bold tracking-tight m-0">{t("chat.title")}</h1>
        <p className="vd-io-subtitle">{t("chat.subtitle")}</p>
      </div>
      <div className="flex-1 overflow-y-auto space-y-3 pr-1">
        {messages.length === 0 && (
          <div className="vd-card p-4 text-xs" style={{ color: "var(--vd-muted)" }}>
            {t("chat.empty", { n: history.length })}
          </div>
        )}
        {messages.map((message, index) => (
          <div
            key={index}
            className={
              message.role === "user"
                ? "ms-10 rounded-xl px-3 py-2 text-xs"
                : "me-10 rounded-xl px-3 py-2 text-xs"
            }
            style={{
              background:
                message.role === "user" ? "var(--vd-accent-soft)" : "var(--vd-surface-2)",
            }}
          >
            <div className="text-[10px] uppercase tracking-wider mb-1" style={{ color: "var(--vd-muted)" }}>
              {message.role === "user" ? t("chat.you") : t("chat.assistant")}
            </div>
            <div className="whitespace-pre-wrap leading-relaxed">{message.text}</div>
            {!!message.sources?.length && (
              <div className="mt-2 space-y-1">
                <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                  {t("chat.sources")}
                </div>
                {message.sources.map((source, sourceIndex) => (
                  <div
                    key={source.entry_id}
                    className="rounded-lg px-2 py-1 text-[10.5px]"
                    style={{ background: "var(--vd-surface)" }}
                  >
                    <div className="flex justify-between gap-2" style={{ color: "var(--vd-muted)" }}>
                      <span>
                        [{sourceIndex + 1}] {formatDate(source.created_at)}
                      </span>
                    </div>
                    <div className="truncate">{source.snippet}</div>
                  </div>
                ))}
              </div>
            )}
          </div>
        ))}
        {busy && (
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("chat.thinking")}
          </div>
        )}
        {error && (
          <div className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
            {error}
          </div>
        )}
        <div ref={endRef} />
      </div>
      <div className="flex gap-2">
        <input
          className="vd-input flex-1"
          placeholder={t("chat.placeholder")}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              ask();
            }
          }}
          disabled={busy}
        />
        <button
          type="button"
          className="vd-btn-cta px-3"
          onClick={ask}
          disabled={busy}
          aria-label={t("general.send")}
        >
          <Send size={14} />
        </button>
      </div>
    </div>
  );
}
