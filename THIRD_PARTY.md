# Third-party notices

VoiceDeck itself is licensed under GPL-3.0-or-later; see [LICENSE](LICENSE).

This file is a human-readable inventory of the main third-party components.
A generated SBOM is attached to GitHub releases. Exact dependency versions are
pinned in `package-lock.json`, `src-tauri/Cargo.lock` and
`src-tauri/translate-worker/Cargo.lock`.

## Rust and frontend dependencies

| Component | License | Use |
|---|---|---|
| Tauri 2 / Wry / Tauri plugins | Apache-2.0 OR MIT | desktop shell and plugins |
| Tao | Apache-2.0 | windowing backend |
| transcribe.cpp / ggml | MIT | ASR engine |
| TinyASR | Apache-2.0 | lightweight CPU ASR engine (source vendored in `src-tauri/vendor/tinyasr` at pinned revision `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`; embedded in the inference worker; local patch and checksums in `src-tauri/vendor/tinyasr/VENDOR.md`) |
| CTranslate2 | MIT | local translation worker |
| ct2rs / ct2rs-sys | MIT | Rust bindings for the CTranslate2 translation worker |
| ruy | Apache-2.0 | CPU GEMM backend |
| sentencepiece | Apache-2.0 | MT tokenizers |
| ort / ONNX Runtime | MIT OR Apache-2.0 (ort bindings), MIT (ONNX Runtime) | text-polish inference; the ONNX Runtime library is downloaded with the polish model |
| fancy-regex | MIT | rule-based cleanup patterns |
| cpal | Apache-2.0 | microphone and system-audio capture |
| symphonia (all sub-crates) | MPL-2.0 | audio-file decoding (MP3, AAC, FLAC, WAV, MP4, OGG/Vorbis); unmodified source at <https://github.com/pdeljanov/Symphonia> |
| Silero VAD model | MIT (as distributed upstream) | voice activity detection |
| keyring / aes-gcm / argon2 | MIT OR Apache-2.0 | credential storage and sync encryption |
| ureq / rustls / ring / rustls-webpki | MIT OR Apache-2.0 (ureq), Apache-2.0 OR ISC OR MIT (rustls), Apache-2.0 AND ISC (ring), ISC (rustls-webpki) | HTTPS client and TLS for downloads, updates and LLM requests |
| webpki-roots / webpki-root-certs | CDLA-Permissive-2.0 | TLS root certificates used by rustls |
| minisign-verify | MIT | update and cleanup-index signature verification |
| serde / serde_json / regex / log / url / base64 / sha2 / rand / libc / flate2 / tar / zip / sys-locale | MIT OR Apache-2.0 (zip: MIT) | common Rust utilities |
| unicode-normalization / unicode-ident | (MIT OR Apache-2.0) AND Unicode-3.0 | Unicode normalization (also requires the Unicode-3.0 notice) |
| ICU / Unicode data (`icu_*`, `litemap`, `tinystr`, `writeable`, `zerovec`, etc.) | Unicode-3.0 | locale and URL processing (transitive) |
| libbz2-rs-sys | bzip2-1.0.6 | bzip2 decoding through `zip` (transitive) |
| windows / windows-registry / x11rb / zbus / alsa / signal-hook | MIT OR Apache-2.0 (zbus: MIT; alsa: Apache-2.0/MIT) | OS integration (Win32, X11, D-Bus, ALSA, signals) |
| cssparser / cssparser-macros / dtoa-short / selectors / option-ext | MPL-2.0 | transitive through Tauri/Wry HTML parsing and `dirs-sys`; unmodified source at the upstream repositories |
| React / Vite / Tailwind / i18next / react-i18next | MIT | UI |
| lucide-react | ISC | UI icons |
| @tauri-apps/api / @tauri-apps/plugin-dialog / @tauri-apps/plugin-process / @tauri-apps/cli | MIT OR Apache-2.0 | frontend Tauri bindings and build CLI |
| @playwright/test / TypeScript | Apache-2.0 | tests and type checking (development only) |
| lightningcss | MPL-2.0 | CSS processing through Tailwind CSS (development/build only; unmodified source at <https://github.com/parcel-bundler/lightningcss>) |

## Speech and translation models (downloaded on demand)

VoiceDeck does not bundle speech-model weights. Models are downloaded from the
URLs recorded in the model catalog, and the user is responsible for checking
the upstream license before use. TinyASR model files (including its Silero VAD
and tinylid support files) come directly from Hugging Face, not from the
project CDN.

| Model family | Upstream license | Notes |
|---|---|---|
| Whisper GGML/GGUF conversions | MIT | original OpenAI Whisper weights are MIT |
| TinyASR models (`TelegramMessenger/TinyASR`) | Apache-2.0 | INT4 Zipformer recognizers, Silero VAD (MIT), tinylid (Apache-2.0) and tinypar paragraph/line-break model (Apache-2.0), downloaded directly from Hugging Face at a pinned revision with SHA-256. Training data includes YODAS v3 (ESPnet, CC-BY-3.0). |
| GigaAM v3/v4 and Multilingual v2 GGUF conversions | MIT | VoiceDeck does not redistribute GigaAM weights; they are downloaded from Hugging Face at user request. Attribution: Sber/ai-sage and handy-computer. |
| GigaAM-Dev / GigaAM-Dev 10K GGUF (community fine-tune) | MIT | Synthetic-speech fine-tune of GigaAM v4 for IT terminology by alesha-pro; weights are downloaded from Hugging Face at user request. |
| GigaAM Multilingual v2 ru+en GGUF (community fine-tune) | MIT | Community modification by egorsok that conditions the Russian language slot on a Russian+English mix so English terms stay in Latin script; weights are downloaded from Hugging Face at user request. |
| QwenCleo-ASR 1.7B | Apache-2.0 | Egyptian Arabic / Arabic-English fine-tune of Qwen3-ASR by Mohammed Aly; GGUF by reomar15; downloaded on request. |
| ivrit.ai Whisper large-v3-turbo | Apache-2.0 | Hebrew Whisper fine-tune by ivrit.ai; GGUF by adolan; downloaded on request. |
| NB-Whisper Medium / KB-Whisper Medium | Apache-2.0 | Norwegian and Swedish Whisper medium fine-tunes by NbAiLab and KBLab; downloaded on request. |
| Underdog Bark 3.0 / Pro / Clean | CC-BY-4.0 | Conway Research Parakeet TDT fine-tunes; GGUF by joshthomasdev; downloaded on request. |
| Granite Speech 5.0 470M TurboCTC Multilingual | Apache-2.0 | IBM multilingual release; GGUF by 17slever17; downloaded on request. |
| Moonshine Base/Tiny Ukrainian | Moonshine AI Community License | Ukrainian Moonshine fine-tunes by UsefulSensors; GGUF by handy-computer; downloaded on request. |
| Whisper Large v3 Turbo RU-EN Code-Switch | Apache-2.0 | Russian-English code-switch fine-tune by coriollon; GGUF by hellohugme; downloaded on request. |
| Qwen3-ASR 0.6B zh-TW | CC-BY-SA-4.0 | Taiwan Mandarin fine-tune of Qwen3-ASR (Apache-2.0 base) by Maxkuo; GGUF by Maxkuo; downloaded on request. |
| Parakeet TDT v3 / Unified EN | CC-BY-4.0 | NVIDIA; attribution required |
| OPUS-MT (Helsinki-NLP) | CC-BY-4.0 | attribution required |
| M2M100 418M | MIT | multilingual translation |
| NLLB-200 distilled 600M | CC-BY-NC-4.0 | non-commercial use only; optional component |
| NVIDIA Sortformer streaming 4-speaker v2.1 (Q8_0 GGUF by handy-computer) | NVIDIA Open Model License | speaker labels for transcribed files; optional component, downloaded on request |
| VoxLingua107 ECAPA-TDNN language detector (GGUF by handy-computer) | Apache-2.0 | spoken-language detection for automatic model choice; downloaded on request |

## Local language models (downloaded on demand)

The curated list in Components offers these models for local polishing and
assistant work. Each is downloaded from its Hugging Face repository only when
you ask for it, under the upstream license of its maker:

| Upstream license | Models |
|---|---|
| Apache-2.0 | Qwen2.5 0.5B / 1.5B / 3B / 7B Instruct; Qwen3 0.6B / 1.7B / 4B Instruct; Qwen3 4B Instruct 2507; SmolLM2 360M / 1.7B Instruct; SmolLM3 3B Instruct; Granite 3.1 2B Instruct; Granite 4.0 Micro Instruct; T-lite IT 1.0 8B; Vikhr Gemma 2B; Vikhr Qwen 2.5 1.5B; GRMR 2B; EuroLLM 1.7B Instruct |
| MIT | Phi-3.5 Mini Instruct; Phi-4 Mini Instruct |
| Qwen license | Qwen2.5 3B Instruct |
| Llama 3.2 license | Llama 3.2 1B / 3B Instruct; Vikhr Llama 3.2 1B |
| Llama 3 Community License | Saiga Llama 3 8B |
| Gemma Terms of Use | Gemma 2 2B; Gemma 3 1B / 4B Instruct |
| EXAONE AI Model License | EXAONE 3.5 2.4B Instruct |
| MiniCPM Model License | MiniCPM3 4B |
| NVIDIA Open Model License | Nemotron Mini 4B Instruct |
| LFM-Open-1.0 | LFM2 350M; LFM2 8B A1B |
| Falcon-3.0 license | Falcon 3 3B; Falcon3 1B Instruct |
| Falcon H1 license | Falcon-H1 0.5B Instruct |

VoiceDeck's own polish models are not third-party material; the model files
and their ONNX Runtime library (MIT) are downloaded from the project CDN
(`files.voicedeck.dev/cleanup/`) on first dictation.

## Native runtime components (optional)

| Component | License | Notes |
|---|---|---|
| NVIDIA CUDA runtime (cudart/cublas/cublasLt) | NVIDIA CUDA Toolkit EULA | installed only on user request |
| Vulkan loader | Apache-2.0 | usually provided by the GPU driver |
| Microsoft Visual C++ runtime DLLs | Microsoft distributable terms | base Windows installer |
| llama.cpp `llama-server` (b13047) | MIT | local assistant/post-processing runtime, downloaded on request |
| CTranslate2 MT worker | MIT | standalone worker installed from Components |

## Runtime asset manifest

The generated SBOM covers the source checkout. Assets downloaded at runtime are
listed here so the public release documentation covers them as well. They are
served from the project CDN (`files.voicedeck.dev/components-v1/`), named
`<package>__<file>__<sha256>` so every release pins immutable bytes (legacy
unversioned objects stay for older clients):

| Package | Contents | License |
|---|---|---|
| `cuda-backend`, `cuda-runtime` | CUDA backend module and CUDA runtime DLLs | MIT (ggml module) / NVIDIA EULA (runtime) |
| `vulkan-backend`, `vulkan-loader` | Vulkan backend module and loader | MIT / Apache-2.0 |
| `mt-worker` | CTranslate2 worker executable (Windows, Linux, macOS) | MIT |
| `mt-opus-ru-en` | OPUS-MT ru→en model | CC-BY-4.0 |
| `mt-m2m100` | M2M100 418M int8 model | MIT |
| `mt-nllb` | NLLB-200 600M int8 model | CC-BY-NC-4.0 |
| `silero-vad` | Silero VAD model | MIT |

The speaker-label and language-identification models above come directly
from Hugging Face and are not part of that release.

## Model attribution

When redistributing model files, keep the license and attribution files from
the upstream repository. NLLB is not suitable for commercial redistribution.
