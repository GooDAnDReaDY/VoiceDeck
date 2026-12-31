//! TinyASR engine integration for the inference worker.
//!
//! TinyASR is a compact CPU-only recognizer (Apache-2.0) with native
//! streaming, punctuation/capitalization and word timestamps. Model files are
//! downloaded directly from Hugging Face by the model catalog; this module
//! unpacks the `.gz` files into a local cache and adapts the library to the
//! worker protocol.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use tinyasr::{Event, Models, Options, Session, Transcription, Word};

/// Local names of the shared support files stored next to the model file.
pub(crate) const VAD_STORED: &str = "tinyasr-silero_vad.onnx.gz";
pub(crate) const TINYLID_STORED: &str = "tinyasr-tinylid.bin.gz";
pub(crate) const TINYPAR_STORED: &str = "tinyasr-tinypar.tpar.gz";
const VAD_CACHE: &str = "tinyasr-silero_vad.onnx";
const TINYLID_CACHE: &str = "tinyasr-tinylid.bin";
const TINYPAR_CACHE: &str = "tinyasr-tinypar.tpar";
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
/// tinylid's VAD keeps speech windows of at least 250 ms; clips shorter than
/// that cannot produce a language decision.
const MIN_LANGUAGE_SAMPLES: usize = 4_000;
/// Streaming auto-language waits for two seconds before asking tinylid, then
/// requires two consecutive equal detections before opening a session.
pub(crate) const STREAM_LANGUAGE_MIN_SAMPLES: usize = 2 * 16_000;
pub(crate) const STREAM_LANGUAGE_STEP_SAMPLES: usize = 8_000;

/// True when the catalog marks `path` as a TinyASR model. Unknown/custom
/// files use the default transcribe.cpp engine.
pub(crate) fn is_tinyasr_path(path: &str) -> bool {
    let Some(name) = Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
    else {
        return false;
    };
    crate::models::catalog()
        .models
        .iter()
        .find(|m| m.file.local_name() == name)
        .map(|m| m.family == "tinyasr")
        .unwrap_or(false)
}

fn cache_name(stored_name: &str) -> String {
    stored_name
        .strip_suffix(".gz")
        .unwrap_or(stored_name)
        .to_string()
}

/// Cache root for unpacked TinyASR files. It lives under the app's writable
/// runtime directory (not next to the model), so a model directory on a
/// read-only share still works. The temp fallback is shared with cleanup so a
/// cache unpacked there is still removed when the model is deleted.
fn cache_root() -> PathBuf {
    crate::paths::runtime_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("voicedeck-tinyasr"))
        .join("tinyasr-cache")
}

fn cache_dir() -> Result<PathBuf, String> {
    let dir = cache_root();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(dir)
}

pub(crate) fn remove_cache_for_name(stored_name: &str) {
    let path = cache_root().join(cache_name(stored_name));
    if path.is_file() {
        let _ = std::fs::remove_file(path);
    }
}

fn cache_is_current(gz: &Path, cache: &Path) -> bool {
    let (Ok(source), Ok(cached)) = (gz.metadata(), cache.metadata()) else {
        return false;
    };
    if !cached.is_file() || cached.len() == 0 || cached.len() > MAX_UNPACKED_BYTES {
        return false;
    }
    match (source.modified(), cached.modified()) {
        (Ok(source_time), Ok(cache_time)) => cache_time >= source_time,
        _ => false,
    }
}

fn decompress_to_cache(gz: &Path, cache: &Path) -> Result<(), String> {
    if cache_is_current(gz, cache) {
        return Ok(());
    }
    let input = File::open(gz).map_err(|e| format!("open {}: {e}", gz.display()))?;
    let mut decoder = GzDecoder::new(input);
    let tmp = cache.with_extension(format!("tmp-{:016x}", rand::random::<u64>()));
    let mut unpack = || -> Result<(), String> {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("create {}: {e}", tmp.display()))?;
        let mut buf = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = decoder
                .read(&mut buf)
                .map_err(|e| format!("unpack {}: {e}", gz.display()))?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > MAX_UNPACKED_BYTES {
                return Err(format!("unpacked {} is too large", gz.display()));
            }
            out.write_all(&buf[..n])
                .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        }
        out.flush()
            .map_err(|e| format!("flush {}: {e}", tmp.display()))?;
        Ok(())
    };
    if let Err(e) = unpack() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if cache.exists() {
        let _ = std::fs::remove_file(cache);
    }
    if let Err(e) = std::fs::rename(&tmp, cache) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("finalize {}: {e}", cache.display()));
    }
    Ok(())
}

fn render_words(words: &[Word]) -> String {
    let mut out = String::new();
    for word in words {
        let text = word.text.as_str();
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() && !word.join {
            out.push(' ');
        }
        out.push_str(text);
    }
    out.trim().to_string()
}

fn word_stamps(words: &[Word]) -> Vec<crate::timestamps::WordStamp> {
    words
        .iter()
        .filter_map(|word| {
            let text = word.text.trim();
            if text.is_empty() {
                return None;
            }
            let start = (word.start.max(0.0) as f64 * 1000.0).round() as u64;
            let end = (word.end.max(word.start).max(0.0) as f64 * 1000.0).round() as u64;
            Some(crate::timestamps::WordStamp {
                start_ms: start,
                end_ms: end.max(start),
                text: text.to_string(),
            })
        })
        .collect()
}

fn match_language(langs: &[String], requested: &str) -> Option<String> {
    let normalized = requested.trim().replace('_', "-").to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if let Some(existing) = langs
        .iter()
        .find(|code| code.replace('_', "-").to_ascii_lowercase() == normalized)
    {
        return Some(existing.clone());
    }
    let base = normalized.split('-').next()?;
    langs
        .iter()
        .find(|code| {
            let candidate = code.replace('_', "-").to_ascii_lowercase();
            candidate == normalized || candidate.split('-').next() == Some(base)
        })
        .cloned()
}

/// Loaded TinyASR models (read-only; sessions borrow them).
pub(crate) struct Engine {
    models: Models,
    lid: Option<tinyasr::lid::Model>,
    langs: Vec<String>,
    /// Optional tinypar paragraph/line-break model bytes. Batch transcription
    /// enables it; native streaming disables it because its end-of-session
    /// Replace would rewrite text already typed into the field.
    para: Option<Vec<u8>>,
}

impl Engine {
    /// Load `<model>.tzf.gz` and its sibling VAD/tinylid files. The `.gz`
    /// files were verified by the catalog loader; unpacked caches live under
    /// the app runtime directory and are reused while current.
    pub(crate) fn load(model_path: &Path) -> Result<Self, String> {
        let dir = model_path
            .parent()
            .ok_or_else(|| "TinyASR model path has no parent directory".to_string())?;
        let model_name = model_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "TinyASR model file name is invalid".to_string())?;
        let cache_dir = cache_dir()?;
        let tzf_cache = cache_dir.join(cache_name(model_name));
        decompress_to_cache(model_path, &tzf_cache)?;

        let vad_gz = dir.join(VAD_STORED);
        if !vad_gz.is_file() {
            return Err(format!(
                "TinyASR support file is missing: {VAD_STORED}; reinstall the model"
            ));
        }
        let vad_cache = cache_dir.join(VAD_CACHE);
        decompress_to_cache(&vad_gz, &vad_cache)?;
        let vad_bytes =
            std::fs::read(&vad_cache).map_err(|e| format!("read {}: {e}", vad_cache.display()))?;

        let mut models = Models::load_file(&tzf_cache, &vad_cache)
            .map_err(|e| format!("load TinyASR model: {e}"))?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 8);
        models.set_threads(threads);

        let lid_gz = dir.join(TINYLID_STORED);
        let lid = if lid_gz.is_file() {
            let lid_cache = cache_dir.join(TINYLID_CACHE);
            match decompress_to_cache(&lid_gz, &lid_cache)
                .and_then(|()| std::fs::read(&lid_cache).map_err(|e| e.to_string()))
                .and_then(|bytes| {
                    let mut lid = tinyasr::lid::Model::from_bytes(&bytes)
                        .map_err(|e| format!("load TinyASR tinylid: {e}"))?;
                    lid.set_vad(&vad_bytes)
                        .map_err(|e| format!("TinyASR tinylid VAD: {e}"))?;
                    Ok(lid)
                }) {
                Ok(lid) => Some(lid),
                Err(e) => {
                    log::warn!("TinyASR language detector unavailable: {e}");
                    None
                }
            }
        } else {
            None
        };
        let para_gz = dir.join(TINYPAR_STORED);
        let para = if para_gz.is_file() {
            let para_cache = cache_dir.join(TINYPAR_CACHE);
            match decompress_to_cache(&para_gz, &para_cache)
                .and_then(|()| std::fs::read(&para_cache).map_err(|e| e.to_string()))
            {
                Ok(bytes) if !bytes.is_empty() => Some(bytes),
                Ok(_) => None,
                Err(e) => {
                    log::warn!("TinyASR tinypar unavailable: {e}");
                    None
                }
            }
        } else {
            None
        };
        let langs: Vec<String> = models.langs().into_iter().map(str::to_string).collect();
        if langs.is_empty() {
            return Err("TinyASR model reports no languages".into());
        }
        log::info!(
            "TinyASR loaded: {} language(s), {} thread(s), tinylid={}, tinypar={}",
            langs.len(),
            threads,
            lid.is_some(),
            para.is_some()
        );
        Ok(Self {
            models,
            lid,
            langs,
            para,
        })
    }

    /// Enable or disable tinypar for the next batch/streaming operation.
    /// Streaming must keep it off so `Event::Replace` at finish cannot rewrite
    /// already typed text; batch transcription enables it.
    pub(crate) fn set_para_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let para = self.para.clone();
        self.models
            .set_para(if enabled { para.as_deref() } else { None })
            .map_err(|e| format!("TinyASR tinypar: {e}"))
    }

    pub(crate) fn has_language_detector(&self) -> bool {
        self.lid.is_some()
    }

    /// Detect the spoken language among this model's languages, returning
    /// tinylid's confidence score alongside the code.
    pub(crate) fn detect_language_scored(&self, pcm: &[f32]) -> Option<(String, f32)> {
        // tinylid only uses the first 30 seconds; do not run VAD/copy over a
        // long meeting or file buffer.
        let pcm = &pcm[..pcm.len().min(30 * 16_000)];
        if pcm.len() < MIN_LANGUAGE_SAMPLES {
            return None;
        }
        let lid = self.lid.as_ref()?;
        let candidates: Vec<&str> = self.langs.iter().map(String::as_str).collect();
        lid.detect(pcm, &candidates)
    }

    /// Detect the spoken language among this model's languages.
    pub(crate) fn detect_language(&self, pcm: &[f32]) -> Option<String> {
        self.detect_language_scored(pcm).map(|(lang, _)| lang)
    }

    /// Match a requested language against the model's advertised codes.
    pub(crate) fn match_model_language(&self, requested: &str) -> Option<String> {
        match_language(&self.langs, requested)
    }

    /// Explicit language, otherwise tinylid's answer, otherwise the model's
    /// first language (warm-up and very short clips). An unsupported explicit
    /// language from the global setting falls back instead of failing every
    /// request.
    pub(crate) fn resolve_language(&self, requested: Option<&str>, pcm: &[f32]) -> String {
        if let Some(lang) = requested
            .map(str::trim)
            .filter(|lang| !lang.is_empty() && !lang.eq_ignore_ascii_case("auto"))
        {
            if let Some(matched) = match_language(&self.langs, lang) {
                return matched;
            }
            log::warn!(
                "TinyASR: requested language {lang:?} is not supported by this model; using automatic detection"
            );
        }
        self.detect_language(pcm)
            .or_else(|| self.langs.first().cloned())
            .unwrap_or_else(|| "en".to_string())
    }

    fn context_phrases(vocabulary: &[String]) -> Vec<&str> {
        let phrases: Vec<&str> = vocabulary
            .iter()
            .map(String::as_str)
            .filter(|phrase| !phrase.trim().is_empty())
            .take(64)
            .collect();
        if vocabulary.len() > phrases.len() {
            log::info!(
                "TinyASR context: using the first {} of {} dictionary term(s)",
                phrases.len(),
                vocabulary.len()
            );
        }
        phrases
    }

    pub(crate) fn transcribe(
        &mut self,
        pcm: &[f32],
        language: Option<&str>,
        vocabulary: &[String],
    ) -> Result<(String, Vec<crate::timestamps::WordStamp>), String> {
        self.set_para_enabled(true)?;
        let lang = self.resolve_language(language, pcm);
        let mut transcription = Transcription::new(&self.models, &lang, tinyasr::DEFAULT_BEAM)
            .map_err(|e| format!("TinyASR: {e}"))?;
        let phrases = Self::context_phrases(vocabulary);
        if !phrases.is_empty() {
            transcription.set_context_phrases(&phrases, 0.0);
        }
        transcription.push(pcm);
        transcription.finish();
        let mut words = Vec::new();
        for mut piece in transcription {
            words.append(&mut piece);
        }
        Ok((render_words(&words), word_stamps(&words)))
    }

    pub(crate) fn stream_session(
        &self,
        language: &str,
        vocabulary: &[String],
    ) -> Result<Session<'_>, String> {
        let mut session = Session::new(&self.models, language, Options::default())
            .map_err(|e| format!("TinyASR: {e}"))?;
        let phrases = Self::context_phrases(vocabulary);
        if !phrases.is_empty() {
            session.set_context_phrases(&phrases, 0.0);
        }
        Ok(session)
    }
}

/// Streaming language gate: a single 0.5 s tinylid prediction is unstable
/// for Russian/Ukrainian, so require two consecutive equal non-empty
/// detections before locking the session language.
#[derive(Default)]
pub(crate) struct LanguageGate {
    last: Option<String>,
}

impl LanguageGate {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Feed one detection result. Returns the language once it has been seen
    /// twice in a row.
    pub(crate) fn observe(&mut self, detected: Option<(String, f32)>) -> Option<String> {
        let (lang, _score) = detected?;
        if self.last.as_deref() == Some(lang.as_str()) {
            return Some(lang);
        }
        self.last = Some(lang);
        None
    }
}

/// Streaming event accumulator: committed words plus the open/tail partial.
#[derive(Default)]
pub(crate) struct StreamAccumulator {
    committed: Vec<Word>,
    tentative: Vec<Word>,
}

impl StreamAccumulator {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn apply(&mut self, events: Vec<Event>) -> (String, String) {
        for event in events {
            match event {
                Event::Commit(words) => {
                    self.committed.extend(words);
                    self.tentative.clear();
                }
                Event::Replace(words) => {
                    self.committed = words;
                    self.tentative.clear();
                }
                Event::Partial { open, tail } => {
                    self.tentative = open;
                    self.tentative.extend(tail);
                }
                Event::Eou { .. } => {}
            }
        }
        (render_words(&self.committed), render_words(&self.tentative))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f32, end: f32, join: bool) -> Word {
        Word {
            text: text.to_string(),
            start,
            end,
            join,
        }
    }

    #[test]
    fn matches_languages_and_regions() {
        let langs = vec!["en".to_string(), "ru".to_string(), "uk".to_string()];
        assert_eq!(match_language(&langs, "RU").as_deref(), Some("ru"));
        assert_eq!(match_language(&langs, "ru-RU").as_deref(), Some("ru"));
        assert_eq!(match_language(&langs, "uk_UA").as_deref(), Some("uk"));
        assert_eq!(match_language(&langs, "de"), None);
        assert_eq!(match_language(&langs, ""), None);
        // Base language requests match script/region variants like tinylid does.
        let variants = vec![
            "en".to_string(),
            "uz-Cyrl".to_string(),
            "sr_Latn".to_string(),
        ];
        assert_eq!(match_language(&variants, "uz").as_deref(), Some("uz-Cyrl"));
        assert_eq!(match_language(&variants, "sr").as_deref(), Some("sr_Latn"));
        assert_eq!(
            match_language(&variants, "sr-latn").as_deref(),
            Some("sr_Latn")
        );
    }

    #[test]
    fn language_gate_requires_two_consecutive_equal_detections() {
        let mut gate = LanguageGate::new();
        assert_eq!(gate.observe(Some(("uk".into(), 0.3))), None);
        assert_eq!(gate.observe(Some(("ru".into(), 0.1))), None);
        assert_eq!(gate.observe(Some(("ru".into(), 0.1))), Some("ru".into()));
        // A missing detection does not erase the previous vote.
        assert_eq!(gate.observe(None), None);
        assert_eq!(gate.observe(Some(("ru".into(), 0.2))), Some("ru".into()));
    }

    #[test]
    fn cache_is_current_reuses_only_newer_valid_cache() {
        use std::time::{Duration, SystemTime};
        let root = std::env::temp_dir().join(format!("vd-tinyasr-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let gz = root.join("model.tzf.gz");
        let cache = root.join("model.tzf");
        std::fs::write(&gz, b"x").unwrap();
        assert!(!cache_is_current(&gz, &cache));
        std::fs::write(&cache, b"unpacked").unwrap();
        let now = SystemTime::now();
        let source = OpenOptions::new().write(true).open(&gz).unwrap();
        source.set_modified(now - Duration::from_secs(10)).unwrap();
        let cached = OpenOptions::new().write(true).open(&cache).unwrap();
        cached.set_modified(now - Duration::from_secs(5)).unwrap();
        assert!(cache_is_current(&gz, &cache));
        source.set_modified(now + Duration::from_secs(5)).unwrap();
        assert!(!cache_is_current(&gz, &cache));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_tinyasr_paths_from_catalog() {
        assert!(is_tinyasr_path("/models/tinyasr-en-ru-uk.tzf.gz"));
        assert!(!is_tinyasr_path("/models/gigaam-v4-e2e-rnnt-Q5_K_M.gguf"));
        assert!(!is_tinyasr_path("/models/unknown.tzf.gz"));
    }

    #[test]
    fn words_render_with_join_and_timestamps() {
        let words = vec![
            word("Hello", 0.0, 0.4, false),
            word(",", 0.4, 0.4, true),
            word("world", 0.4, 0.9, false),
        ];
        assert_eq!(render_words(&words), "Hello, world");
        let stamps = word_stamps(&words);
        assert_eq!(stamps.len(), 3);
        assert_eq!(stamps[0].start_ms, 0);
        assert_eq!(stamps[2].end_ms, 900);
    }

    #[test]
    fn accumulator_tracks_commit_partial_and_replace() {
        let mut acc = StreamAccumulator::new();
        let (committed, tentative) = acc.apply(vec![Event::Partial {
            open: vec![word("Hel", 0.0, 0.2, false)],
            tail: vec![],
        }]);
        assert_eq!(committed, "");
        assert_eq!(tentative, "Hel");

        let (committed, tentative) = acc.apply(vec![
            Event::Commit(vec![word("Hello", 0.0, 0.4, false)]),
            Event::Partial {
                open: vec![word("wor", 0.4, 0.6, false)],
                tail: vec![],
            },
        ]);
        assert_eq!(committed, "Hello");
        assert_eq!(tentative, "wor");

        let (committed, tentative) = acc.apply(vec![Event::Replace(vec![
            word("Hello", 0.0, 0.4, false),
            word("world", 0.4, 0.9, false),
        ])]);
        assert_eq!(committed, "Hello world");
        assert_eq!(tentative, "");
    }

    #[test]
    #[ignore = "requires TINYASR_TEST_MODEL_DIR with downloaded Hugging Face files"]
    fn loads_real_model_and_handles_silence() {
        let dir = std::path::PathBuf::from(
            std::env::var("TINYASR_TEST_MODEL_DIR").expect("set TINYASR_TEST_MODEL_DIR"),
        );
        let model = dir.join("tinyasr-en-ru-uk.tzf.gz");
        let mut engine = Engine::load(&model).expect("load TinyASR");
        if dir.join(TINYPAR_STORED).is_file() {
            assert!(engine.para.is_some(), "tinypar file should load");
        }
        let langs = engine.langs.clone();
        assert!(langs.iter().any(|l| l == "ru"), "languages: {langs:?}");
        assert!(langs.iter().any(|l| l == "en"), "languages: {langs:?}");
        assert!(langs.iter().any(|l| l == "uk"), "languages: {langs:?}");
        let (text, _words) = engine
            .transcribe(&vec![0.0f32; 16_000], Some("ru"), &[])
            .expect("silent transcription");
        assert!(text.is_empty(), "silence produced {text:?}");
        engine
            .set_para_enabled(false)
            .expect("disable tinypar for streaming");
        let mut session = engine.stream_session("ru", &[]).expect("stream session");
        let events = session.push(&vec![0.0f32; 8_000]);
        let mut acc = StreamAccumulator::new();
        let _ = acc.apply(events);
        let (committed, _tentative) = acc.apply(session.finish());
        assert!(committed.is_empty());
    }
}
