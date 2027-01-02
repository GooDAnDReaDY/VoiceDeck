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
| GigaAM-v4-Legal (GGUF Q8_0, `axsapronov/GigaAM-v4-Legal-GGUF`) | MIT | Russian legal/court fine-tune of GigaAM v4; downloaded from Hugging Face on request. |
| Ribbon-1 Clean (GGUF Q5_K_M, `randomblock1/ribbon-1-clean-gguf`) | AGPL-3.0 (model files; base NVIDIA Parakeet TDT 0.6B v3, CC-BY-4.0) | English dictation and technical-speech fine-tune by OpenWhispr/ribbon-1; AGPL-3.0 is compatible with the project GPL-3.0 (GPLv3 section 13) and covers the model files; downloaded from Hugging Face on request. |
| Fluid Speech Pro (GGUF Q8_0, `Straylight-dev/fluid-speech-pro-gguf`) | CC-BY-4.0 (base NVIDIA Parakeet TDT 0.6B v3, CC-BY-4.0) | FluidVoice Labs fine-tune of Parakeet TDT 0.6B v3 for 25 European languages; converted from the official weights with transcribe.cpp's converter; downloaded from Hugging Face on request. |
| Qwen3-ASR-Enhanced (GGUF Q8_0, `Privoid-ai/Qwen3-ASR-Enhanced-0.6B-transcribe.cpp-GGUF`) | Apache-2.0 (base Qwen/Qwen3-ASR-0.6B, Apache-2.0) | hynt fine-tune of Qwen3-ASR 0.6B; converted from the official weights with transcribe.cpp's converter; downloaded from Hugging Face on request. |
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
| NVIDIA Nemotron-3-Diarization (Q8_0 GGUF by handy-computer) | OpenMDW-1.1 | speaker labels for transcribed files and meetings, up to 8 voices; optional component, downloaded on request |
| RUPunct_big ONNX (`IcPlus/rupunct-onnx`) | MIT | Russian punctuation and truecase restore; optional component, downloaded on request |
| mmBERT punctuation & truecase models (`ibrahima2222` small, `Horizon-Labs` base, `empiriolabsai` restoration) | Apache-2.0 | multilingual punctuation and truecase restore; optional components, downloaded on request |
| VoxLingua107 ECAPA-TDNN language detector (GGUF by handy-computer) | Apache-2.0 | spoken-language detection for automatic model choice; downloaded on request |

## Local language models (downloaded on demand)

The curated list in Components offers these models for local polishing and
assistant work. Each is downloaded from its Hugging Face repository only when
you ask for it, under the upstream license of its maker:

| Upstream license | Models |
|---|---|
| Apache-2.0 | Qwen2.5 0.5B / 1.5B / 3B / 7B Instruct; Qwen3 0.6B / 1.7B / 4B Instruct; Qwen3 4B Instruct 2507; SmolLM2 360M / 1.7B Instruct; SmolLM3 3B Instruct; Granite 3.1 2B Instruct; Granite 4.0 Micro Instruct; T-lite IT 1.0 8B; Vikhr Gemma 2B; Vikhr Qwen 2.5 1.5B; GRMR 2B; EuroLLM 1.7B Instruct; Hy-MT3 1.8B (translation); Index-Translate 2B (translation); MiniTranslator 2B (translation) |
| MIT | Phi-3.5 Mini Instruct; Phi-4 Mini Instruct |
| Qwen license | Qwen2.5 3B Instruct |
| Llama 3.2 license | Llama 3.2 1B / 3B Instruct; Vikhr Llama 3.2 1B |
| Llama 3 Community License | Saiga Llama 3 8B |
| Gemma Terms of Use | Gemma 2 2B; Gemma 3 1B / 4B Instruct |
| EXAONE AI Model License | EXAONE 3.5 2.4B Instruct |
| MiniCPM Model License | MiniCPM3 4B |
| NVIDIA Open Model License | Nemotron Mini 4B Instruct |
| LFM-Open-1.0 | LFM2 350M; LFM2 8B A1B; LFM3 1.7B |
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

<!-- BEGIN GENERATED INVENTORY: scripts/third-party-notices.py -->

## Complete dependency inventory (generated)

This section is generated by `scripts/third-party-notices.py` from
`cargo metadata --locked` and `package-lock.json`; CI fails when it is stale.
Exact versions are pinned in `src-tauri/Cargo.lock`,
`src-tauri/translate-worker/Cargo.lock` and `package-lock.json`.

### Rust crates (685)

| Crate | Version | License |
|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| adler32furious | 0.1.3 | MIT OR Apache-2.0 |
| aead | 0.5.2 | MIT OR Apache-2.0 |
| aes | 0.8.4 | MIT OR Apache-2.0 |
| aes | 0.9.4 | MIT OR Apache-2.0 |
| aes-gcm | 0.10.3 | Apache-2.0 OR MIT |
| ahash | 0.8.17 | MIT OR Apache-2.0 |
| aho-corasick | 1.1.5 | Unlicense OR MIT |
| alloc-no-stdlib | 3.0.0 | BSD-3-Clause |
| alloc-stdlib | 0.3.0 | BSD-3-Clause |
| alsa | 0.9.1 | Apache-2.0/MIT |
| alsa-sys | 0.3.1 | MIT |
| android_system_properties | 0.1.7 | MIT OR Apache-2.0 |
| anyhow | 1.0.106 | MIT OR Apache-2.0 |
| apple-native-keyring-store | 1.0.3 | MIT OR Apache-2.0 |
| argon2 | 0.6.0 | MIT OR Apache-2.0 |
| async-broadcast | 0.7.2 | MIT OR Apache-2.0 |
| async-channel | 2.5.0 | Apache-2.0 OR MIT |
| async-executor | 1.14.1 | Apache-2.0 OR MIT |
| async-io | 2.7.0 | Apache-2.0 OR MIT |
| async-lock | 3.5.0 | Apache-2.0 OR MIT |
| async-process | 2.6.0 | Apache-2.0 OR MIT |
| async-recursion | 1.2.0 | MIT OR Apache-2.0 |
| async-signal | 0.2.15 | Apache-2.0 OR MIT |
| async-task | 4.8.0 | Apache-2.0 OR MIT |
| async-trait | 0.1.96 | MIT OR Apache-2.0 |
| atk | 0.19.0 | MIT |
| atk-sys | 0.19.0 | MIT |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT |
| auto-launch | 0.6.1 | MIT |
| autocfg | 1.5.2 | Apache-2.0 OR MIT |
| aws-lc-rs | 1.20.0 | ISC AND (Apache-2.0 OR ISC) |
| aws-lc-sys | 0.48.0 | ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) |
| base64 | 0.13.1 | MIT/Apache-2.0 |
| base64 | 0.21.7 | MIT OR Apache-2.0 |
| base64 | 0.22.1 | MIT OR Apache-2.0 |
| base64 | 0.23.1 | MIT OR Apache-2.0 |
| base64ct | 1.8.3 | Apache-2.0 OR MIT |
| bindgen | 0.72.1 | BSD-3-Clause |
| bit-set | 0.11.1 | Apache-2.0 OR MIT |
| bit-set | 0.8.0 | Apache-2.0 OR MIT |
| bit-vec | 0.10.2 | Apache-2.0 OR MIT |
| bit-vec | 0.8.0 | Apache-2.0 OR MIT |
| bitflags | 1.3.2 | MIT/Apache-2.0 |
| bitflags | 2.13.4 | MIT OR Apache-2.0 |
| blake2 | 0.11.0 | MIT OR Apache-2.0 |
| block-buffer | 0.12.3 | MIT OR Apache-2.0 |
| block-padding | 0.4.2 | MIT OR Apache-2.0 |
| block2 | 0.6.2 | MIT |
| blocking | 1.7.0 | Apache-2.0 OR MIT |
| brotli | 9.1.6 | BSD-3-Clause AND MIT |
| brotli-decompressor | 6.4.3 | BSD-3-Clause/MIT |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| byteorder | 1.5.1 | Unlicense OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| bytes | 1.12.2 | MIT |
| bzip2 | 0.6.1 | MIT OR Apache-2.0 |
| cairo-rs | 0.22.11 | MIT |
| cairo-sys-rs | 0.22.9 | MIT |
| camino | 1.2.6 | MIT OR Apache-2.0 |
| cargo-platform | 0.3.5 | MIT OR Apache-2.0 |
| cargo_metadata | 0.23.1 | MIT |
| cargo_toml | 1.0.1 | Apache-2.0 OR MIT |
| castaway | 0.2.4 | MIT |
| cbc | 0.2.1 | MIT OR Apache-2.0 |
| cc | 1.17.0 | MIT OR Apache-2.0 |
| cesu8 | 1.1.0 | Apache-2.0/MIT |
| cexpr | 0.6.0 | Apache-2.0/MIT |
| cfb | 0.14.0 | MIT |
| cfg-expr | 0.20.11 | MIT OR Apache-2.0 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| cfg_aliases | 0.2.2 | MIT |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 |
| cipher | 0.4.4 | MIT OR Apache-2.0 |
| cipher | 0.5.3 | MIT OR Apache-2.0 |
| clang-sys | 1.9.1 | Apache-2.0 |
| cmake | 0.1.58 | MIT OR Apache-2.0 |
| cmov | 0.5.4 | Apache-2.0 OR MIT |
| codespan-reporting | 0.13.1 | Apache-2.0 |
| combine | 4.6.10 | MIT |
| compact_str | 0.9.1 | MIT |
| concurrent-queue | 2.5.0 | Apache-2.0 OR MIT |
| const-oid | 0.10.3 | Apache-2.0 OR MIT |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| cookie | 0.18.4 | MIT OR Apache-2.0 |
| core-foundation | 0.10.1 | MIT OR Apache-2.0 |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 |
| coreaudio-rs | 0.11.3 | MIT/Apache-2.0 |
| coreaudio-sys | 0.2.18 | MIT |
| cpal | 0.15.3 | Apache-2.0 |
| cpubits | 0.1.1 | MIT OR Apache-2.0 |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| crossbeam-channel | 0.5.17 | MIT OR Apache-2.0 |
| crossbeam-deque | 0.8.8 | MIT OR Apache-2.0 |
| crossbeam-epoch | 0.9.21 | MIT OR Apache-2.0 |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 |
| cssparser | 0.38.0 | MPL-2.0 |
| cssparser-macros | 0.7.1 | MPL-2.0 |
| ct2rs | 0.11.5 | MIT |
| ct2rs-sys | 0.11.5 | MIT |
| ctor | 1.0.15 | Apache-2.0 OR MIT |
| ctr | 0.9.2 | MIT OR Apache-2.0 |
| ctutils | 0.4.9 | Apache-2.0 OR MIT |
| cxx | 1.0.206 | MIT OR Apache-2.0 |
| cxx-build | 1.0.206 | MIT OR Apache-2.0 |
| cxxbridge-flags | 1.0.206 | MIT OR Apache-2.0 |
| cxxbridge-macro | 1.0.206 | MIT OR Apache-2.0 |
| daachorse | 3.0.3 | MIT OR Apache-2.0 |
| darling | 0.20.11 | MIT |
| darling | 0.24.1 | MIT |
| darling_core | 0.20.11 | MIT |
| darling_core | 0.24.1 | MIT |
| darling_macro | 0.20.11 | MIT |
| darling_macro | 0.24.1 | MIT |
| dary_heap | 0.3.9 | MIT OR Apache-2.0 |
| dasp_sample | 0.11.0 | MIT OR Apache-2.0 |
| dbus | 0.9.12 | Apache-2.0/MIT |
| deflate64 | 0.1.12 | MIT |
| deranged | 0.5.9 | MIT OR Apache-2.0 |
| derive_builder | 0.20.2 | MIT OR Apache-2.0 |
| derive_builder_core | 0.20.2 | MIT OR Apache-2.0 |
| derive_builder_macro | 0.20.2 | MIT OR Apache-2.0 |
| derive_more | 2.1.1 | MIT |
| derive_more-impl | 2.1.1 | MIT |
| digest | 0.11.3 | MIT OR Apache-2.0 |
| dirs | 6.0.0 | MIT OR Apache-2.0 |
| dirs | 7.0.0 | MIT OR Apache-2.0 |
| dirs-sys | 0.5.0 | MIT OR Apache-2.0 |
| dispatch2 | 0.3.1 | Zlib OR Apache-2.0 OR MIT |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 |
| dlopen2 | 0.8.2 | MIT |
| dlopen2_derive | 0.4.3 | MIT |
| dom_query | 0.30.1 | MIT |
| dpi | 0.1.2 | Apache-2.0 AND MIT |
| dtoa | 1.0.11 | MIT OR Apache-2.0 |
| dtoa-short | 0.3.5 | MPL-2.0 |
| dunce | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 |
| either | 1.19.0 | MIT OR Apache-2.0 |
| embed-resource | 3.0.12 | MIT |
| embed_plist | 1.2.2 | MIT OR Apache-2.0 |
| endi | 1.1.1 | MIT |
| enumflags2 | 0.7.12 | MIT OR Apache-2.0 |
| enumflags2_derive | 0.7.12 | MIT OR Apache-2.0 |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| erased-serde | 0.4.12 | MIT OR Apache-2.0 |
| errno | 0.3.15 | MIT OR Apache-2.0 |
| esaxx-rs | 0.1.10 | Apache-2.0 |
| event-listener | 5.4.2 | Apache-2.0 OR MIT |
| event-listener-strategy | 0.5.4 | Apache-2.0 OR MIT |
| extended | 0.1.0 | MIT |
| fancy-regex | 0.17.0 | MIT |
| fancy-regex | 0.21.0 | MIT |
| fastrand | 2.5.0 | Apache-2.0 OR MIT |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| field-offset | 0.3.8 | MIT OR Apache-2.0 |
| filetime | 0.2.30 | MIT/Apache-2.0 |
| find-msvc-tools | 0.1.19 | MIT OR Apache-2.0 |
| flate2 | 1.2.0 | MIT OR Apache-2.0 |
| fnv | 1.0.7 | Apache-2.0 / MIT |
| foldhash | 0.2.0 | Zlib |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 |
| futures-core | 0.3.34 | MIT OR Apache-2.0 |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 |
| futures-io | 0.3.34 | MIT OR Apache-2.0 |
| futures-lite | 2.7.0 | Apache-2.0 OR MIT |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 |
| futures-task | 0.3.34 | MIT OR Apache-2.0 |
| futures-util | 0.3.34 | MIT OR Apache-2.0 |
| gdk | 0.19.0 | MIT |
| gdk-pixbuf | 0.22.11 | MIT |
| gdk-pixbuf-sys | 0.22.9 | MIT |
| gdk-sys | 0.19.0 | MIT |
| gdkwayland-sys | 0.19.0 | MIT |
| gdkx11 | 0.19.0 | MIT |
| gdkx11-sys | 0.19.0 | MIT |
| generic-array | 0.14.7 | MIT |
| gethostname | 1.1.0 | Apache-2.0 |
| getrandom | 0.2.17 | MIT OR Apache-2.0 |
| getrandom | 0.3.4 | MIT OR Apache-2.0 |
| getrandom | 0.4.4 | MIT OR Apache-2.0 |
| ghash | 0.5.1 | Apache-2.0 OR MIT |
| gio | 0.22.11 | MIT |
| gio-sys | 0.22.11 | MIT |
| glib | 0.22.11 | MIT |
| glib-macros | 0.22.11 | MIT |
| glib-sys | 0.22.11 | MIT |
| glob | 0.3.4 | MIT OR Apache-2.0 |
| global-hotkey | 0.8.0 | Apache-2.0 OR MIT |
| gobject-sys | 0.22.9 | MIT |
| gtk | 0.19.0 | MIT |
| gtk-sys | 0.19.0 | MIT |
| gtk3-macros | 0.19.0 | MIT |
| hashbrown | 0.12.3 | MIT OR Apache-2.0 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| heck | 0.5.0 | MIT OR Apache-2.0 |
| hermit-abi | 0.5.3 | MIT OR Apache-2.0 |
| hex | 0.4.3 | MIT OR Apache-2.0 |
| hkdf | 0.13.0 | MIT OR Apache-2.0 |
| hmac | 0.13.0 | MIT OR Apache-2.0 |
| html5ever | 0.40.1 | MIT OR Apache-2.0 |
| http | 1.6.0 | MIT OR Apache-2.0 |
| http-body | 1.1.0 | MIT |
| http-body-util | 0.1.5 | MIT |
| httparse | 1.10.1 | MIT OR Apache-2.0 |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 |
| hyper | 1.13.1 | MIT |
| hyper-rustls | 0.27.11 | Apache-2.0 OR ISC OR MIT |
| hyper-util | 0.1.23 | MIT |
| ico | 0.6.0 | MIT |
| icu_collections | 2.4.0 | Unicode-3.0 |
| icu_locale_core | 2.4.0 | Unicode-3.0 |
| icu_normalizer | 2.4.0 | Unicode-3.0 |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 |
| icu_properties | 2.4.0 | Unicode-3.0 |
| icu_properties_data | 2.4.0 | Unicode-3.0 |
| icu_provider | 2.4.0 | Unicode-3.0 |
| ident_case | 1.0.1 | MIT/Apache-2.0 |
| idna | 1.1.0 | MIT OR Apache-2.0 |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT |
| image | 0.25.10 | MIT OR Apache-2.0 |
| indexmap | 1.9.3 | Apache-2.0 OR MIT |
| indexmap | 2.15.0 | Apache-2.0 OR MIT |
| infer | 0.22.0 | MIT |
| inout | 0.1.4 | MIT OR Apache-2.0 |
| inout | 0.2.6 | MIT OR Apache-2.0 |
| ipnet | 2.12.3 | MIT OR Apache-2.0 |
| itertools | 0.13.0 | MIT OR Apache-2.0 |
| itertools | 0.14.0 | MIT OR Apache-2.0 |
| itertools | 0.15.0 | MIT OR Apache-2.0 |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| javascriptcore-rs | 2.1.0 | MIT |
| javascriptcore-rs-sys | 2.1.0 | MIT |
| jni | 0.21.1 | MIT/Apache-2.0 |
| jni | 0.22.5 | MIT OR Apache-2.0 |
| jni-macros | 0.22.5 | MIT OR Apache-2.0 |
| jni-sys | 0.3.1 | MIT OR Apache-2.0 |
| jni-sys | 0.4.1 | MIT OR Apache-2.0 |
| jni-sys-macros | 0.4.1 | MIT OR Apache-2.0 |
| jobserver | 0.1.36 | MIT OR Apache-2.0 |
| js-sys | 0.3.109 | MIT OR Apache-2.0 |
| json-patch | 5.0.0 | MIT/Apache-2.0 |
| jsonptr | 0.8.2 | MIT OR Apache-2.0 |
| keyboard-types | 0.7.0 | MIT OR Apache-2.0 |
| keyboard-types | 0.8.3 | MIT OR Apache-2.0 |
| keyring | 4.2.0 | MIT OR Apache-2.0 |
| keyring-core | 1.1.1 | MIT OR Apache-2.0 |
| lazy_static | 1.5.1 | MIT OR Apache-2.0 |
| libappindicator | 0.10.0 | Apache-2.0 OR MIT |
| libappindicator-sys | 0.10.0 | Apache-2.0 OR MIT |
| libbz2-rs-sys | 0.2.8 | bzip2-1.0.6 |
| libc | 0.2.192 | MIT OR Apache-2.0 |
| libdbus-sys | 0.2.7 | Apache-2.0/MIT |
| libloading | 0.8.9 | ISC |
| libloading | 0.9.1 | ISC |
| libredox | 0.1.25 | MIT |
| link-cplusplus | 1.0.12 | MIT OR Apache-2.0 |
| link-section | 0.19.5 | Apache-2.0 OR MIT |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| litemap | 0.8.3 | Unicode-3.0 |
| lock_api | 0.4.14 | MIT OR Apache-2.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| lzma-rust2 | 0.26.1 | Apache-2.0 |
| mac-notification-sys | 0.6.16 | MIT/Apache-2.0 |
| mach2 | 0.4.3 | BSD-2-Clause OR MIT OR Apache-2.0 |
| macro_rules_attribute | 0.2.3 | Apache-2.0 OR MIT OR Zlib |
| macro_rules_attribute-proc_macro | 0.2.3 | Apache-2.0 OR MIT OR Zlib |
| markup5ever | 0.40.0 | MIT OR Apache-2.0 |
| matrixmultiply | 0.3.11 | MIT/Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| memoffset | 0.9.1 | MIT |
| mime | 0.3.18 | MIT OR Apache-2.0 |
| minimal-lexical | 0.2.1 | MIT/Apache-2.0 |
| minisign-verify | 0.3.2 | MIT |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| mio | 1.2.6 | MIT |
| monostate | 0.1.18 | MIT OR Apache-2.0 |
| monostate-impl | 0.1.18 | MIT OR Apache-2.0 |
| moxcms | 0.8.2 | BSD-3-Clause OR Apache-2.0 |
| muda | 0.22.3 | Apache-2.0 OR MIT |
| ndarray | 0.17.2 | MIT OR Apache-2.0 |
| ndk | 0.8.0 | MIT OR Apache-2.0 |
| ndk | 0.9.0 | MIT OR Apache-2.0 |
| ndk-context | 0.1.1 | MIT OR Apache-2.0 |
| ndk-sys | 0.5.0+25.2.9519653 | MIT OR Apache-2.0 |
| ndk-sys | 0.6.0+11769913 | MIT OR Apache-2.0 |
| new_debug_unreachable | 1.0.6 | MIT |
| nix | 0.31.4 | MIT |
| nix | 0.32.0 | MIT |
| nom | 7.1.3 | MIT |
| notify-rust | 4.19.1 | MIT OR Apache-2.0 |
| num | 0.4.3 | MIT OR Apache-2.0 |
| num-bigint | 0.4.8 | MIT OR Apache-2.0 |
| num-complex | 0.4.6 | MIT OR Apache-2.0 |
| num-conv | 0.2.2 | MIT OR Apache-2.0 |
| num-derive | 0.4.2 | MIT OR Apache-2.0 |
| num-integer | 0.1.47 | MIT OR Apache-2.0 |
| num-iter | 0.1.46 | MIT OR Apache-2.0 |
| num-rational | 0.4.2 | MIT OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| num_enum | 0.7.7 | BSD-3-Clause OR MIT OR Apache-2.0 |
| num_enum_derive | 0.7.7 | BSD-3-Clause OR MIT OR Apache-2.0 |
| objc2 | 0.6.5 | MIT |
| objc2-app-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-cloud-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-data | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-graphics | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-image | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-location | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-text | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-core-video | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-encode | 4.1.0 | MIT |
| objc2-exception-helper | 0.1.1 | Zlib OR Apache-2.0 OR MIT |
| objc2-foundation | 0.3.2 | MIT |
| objc2-io-surface | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-osa-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-quartz-core | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-security | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-service-management | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-ui-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-uniform-type-identifiers | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-user-notifications | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| objc2-web-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| oboe | 0.6.1 | Apache-2.0 |
| oboe-sys | 0.6.1 | Apache-2.0 |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| opaque-debug | 0.3.1 | MIT OR Apache-2.0 |
| openssl-probe | 0.2.2 | MIT OR Apache-2.0 |
| option-ext | 0.2.0 | MPL-2.0 |
| ordered-stream | 0.2.1 | MIT OR Apache-2.0 |
| ort | 2.0.0-rc.15 | MIT OR Apache-2.0 |
| ort-sys | 2.0.0-rc.15 | MIT OR Apache-2.0 |
| os_info | 3.15.0 | MIT |
| osakit | 0.3.1 | MIT OR Apache-2.0 |
| pango | 0.22.9 | MIT |
| pango-sys | 0.22.11 | MIT |
| parking | 2.2.1 | Apache-2.0 OR MIT |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 |
| password-hash | 0.6.1 | MIT OR Apache-2.0 |
| paste | 1.0.15 | MIT OR Apache-2.0 |
| pastey | 0.2.4 | MIT OR Apache-2.0 |
| pbkdf2 | 0.13.0 | MIT OR Apache-2.0 |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 |
| phc | 0.6.1 | Apache-2.0 OR MIT |
| phf | 0.14.0 | MIT |
| phf_codegen | 0.14.0 | MIT |
| phf_generator | 0.14.0 | MIT |
| phf_macros | 0.14.0 | MIT |
| phf_shared | 0.14.0 | MIT |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT |
| piper | 0.2.5 | MIT OR Apache-2.0 |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 |
| plist | 1.11.1 | MIT |
| png | 0.18.1 | MIT OR Apache-2.0 |
| polling | 3.12.0 | Apache-2.0 OR MIT |
| polyval | 0.6.2 | Apache-2.0 OR MIT |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT |
| portable-atomic-util | 0.2.8 | Apache-2.0 OR MIT |
| potential_utf | 0.1.6 | Unicode-3.0 |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 |
| ppmd-rust | 1.6.0 | CC0-1.0 OR MIT-0 |
| ppv-lite86 | 0.2.21 | MIT OR Apache-2.0 |
| precomputed-hash | 0.1.1 | MIT |
| primal-check | 0.3.4 | MIT OR Apache-2.0 |
| proc-macro-crate | 3.5.0 | MIT OR Apache-2.0 |
| proc-macro2 | 1.0.113 | MIT OR Apache-2.0 |
| prost | 0.14.6 | Apache-2.0 |
| prost-derive | 0.14.6 | Apache-2.0 |
| pxfm | 0.2.5 | BSD-3-Clause OR Apache-2.0 |
| quick-xml | 0.43.0 | MIT |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| r-efi | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| rand | 0.10.5 | MIT OR Apache-2.0 |
| rand | 0.8.8 | MIT OR Apache-2.0 |
| rand | 0.9.5 | MIT OR Apache-2.0 |
| rand_chacha | 0.3.1 | MIT OR Apache-2.0 |
| rand_chacha | 0.9.0 | MIT OR Apache-2.0 |
| rand_core | 0.10.1 | MIT OR Apache-2.0 |
| rand_core | 0.6.4 | MIT OR Apache-2.0 |
| rand_core | 0.9.5 | MIT OR Apache-2.0 |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib |
| rawpointer | 0.2.1 | MIT/Apache-2.0 |
| rayon | 1.12.0 | MIT OR Apache-2.0 |
| rayon-cond | 0.4.0 | Apache-2.0/MIT |
| rayon-core | 1.13.0 | MIT OR Apache-2.0 |
| redox_syscall | 0.5.18 | MIT |
| redox_users | 0.5.3 | MIT |
| regex | 1.13.2 | MIT OR Apache-2.0 |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-lite | 0.1.9 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| reqwest | 0.13.6 | MIT OR Apache-2.0 |
| rfd | 0.18.0 | MIT |
| ring | 0.17.14 | Apache-2.0 AND ISC |
| rustc-hash | 2.1.5 | Apache-2.0 OR MIT |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 |
| rustfft | 6.4.1 | MIT OR Apache-2.0 |
| rustix | 1.1.7 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| rustls | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| rustls-native-certs | 0.8.5 | Apache-2.0 OR ISC OR MIT |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 |
| rustls-platform-verifier | 0.7.1 | MIT OR Apache-2.0 |
| rustls-platform-verifier-android | 0.2.0 | MIT OR Apache-2.0 |
| rustls-webpki | 0.103.17 | ISC |
| rustversion | 1.0.23 | MIT OR Apache-2.0 |
| ryu | 1.0.24 | Apache-2.0 OR BSL-1.0 |
| same-file | 1.0.6 | Unlicense/MIT |
| schannel | 0.1.31 | MIT |
| schemars | 0.8.22 | MIT |
| schemars_derive | 0.8.22 | MIT |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 |
| scratch | 1.0.9 | MIT OR Apache-2.0 |
| secret-service | 5.2.0 | MIT OR Apache-2.0 |
| security-framework | 3.7.0 | MIT OR Apache-2.0 |
| security-framework-sys | 2.17.0 | MIT OR Apache-2.0 |
| selectors | 0.41.0 | MPL-2.0 |
| semver | 1.0.28 | MIT OR Apache-2.0 |
| sentencepiece | 0.14.0 | MIT OR Apache-2.0 |
| sentencepiece-sys | 0.14.0 | Apache-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde-untagged | 0.1.9 | MIT OR Apache-2.0 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive_internals | 0.29.1 | MIT OR Apache-2.0 |
| serde_json | 1.0.158 | MIT OR Apache-2.0 |
| serde_repr | 0.1.21 | MIT OR Apache-2.0 |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 |
| serde_with | 3.25.0 | MIT OR Apache-2.0 |
| serde_with_macros | 3.25.0 | MIT OR Apache-2.0 |
| serialize-to-javascript | 0.1.2 | MIT OR Apache-2.0 |
| serialize-to-javascript-impl | 0.1.2 | MIT OR Apache-2.0 |
| servo_arc | 0.5.0 | MIT OR Apache-2.0 |
| sha1 | 0.11.0 | MIT OR Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 |
| shlex | 1.3.0 | MIT OR Apache-2.0 |
| shlex | 2.0.1 | MIT OR Apache-2.0 |
| signal-hook | 0.4.7 | MIT OR Apache-2.0 |
| signal-hook-registry | 1.4.9 | MIT OR Apache-2.0 |
| simd-adler32 | 0.3.10 | MIT |
| simd_cesu8 | 1.2.1 | Apache-2.0 OR MIT |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 |
| siphasher | 1.0.6 | MIT OR Apache-2.0 |
| sirocco | 0.4.3 | MIT OR Apache-2.0 |
| slab | 0.4.12 | MIT |
| smallvec | 1.16.8 | MIT OR Apache-2.0 |
| smappservice-rs | 0.1.3 | MIT |
| socket2 | 0.6.7 | MIT OR Apache-2.0 |
| soup3 | 0.9.0 | MIT |
| soup3-sys | 0.9.0 | MIT |
| spm_precompiled | 0.1.4 | Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 |
| static_vcruntime | 3.0.0 | MIT OR Apache-2.0 OR Zlib |
| strength_reduce | 0.2.4 | MIT OR Apache-2.0 |
| string_cache | 0.11.0 | MIT OR Apache-2.0 |
| string_cache_codegen | 0.11.2 | MIT OR Apache-2.0 |
| strsim | 0.11.1 | MIT |
| subtle | 2.6.1 | BSD-3-Clause |
| swift-rs | 1.0.9 | MIT OR Apache-2.0 |
| symphonia | 0.6.1 | MPL-2.0 |
| symphonia-bundle-flac | 0.6.1 | MPL-2.0 |
| symphonia-bundle-mp3 | 0.6.1 | MPL-2.0 |
| symphonia-codec-aac | 0.6.1 | MPL-2.0 |
| symphonia-codec-adpcm | 0.6.1 | MPL-2.0 |
| symphonia-codec-pcm | 0.6.1 | MPL-2.0 |
| symphonia-codec-vorbis | 0.6.1 | MPL-2.0 |
| symphonia-common | 0.6.1 | MPL-2.0 |
| symphonia-core | 0.6.1 | MPL-2.0 |
| symphonia-format-isomp4 | 0.6.1 | MPL-2.0 |
| symphonia-format-mkv | 0.6.1 | MPL-2.0 |
| symphonia-format-ogg | 0.6.1 | MPL-2.0 |
| symphonia-format-riff | 0.6.1 | MPL-2.0 |
| symphonia-metadata | 0.6.1 | MPL-2.0 |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.15 | MIT OR Apache-2.0 |
| sync_wrapper | 1.0.3 | Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| sys-locale | 0.3.2 | MIT OR Apache-2.0 |
| system-configuration | 0.8.0 | MIT OR Apache-2.0 |
| system-configuration-sys | 0.6.0 | MIT OR Apache-2.0 |
| system-deps | 7.0.8 | MIT OR Apache-2.0 |
| system-deps | 9.0.1 | MIT OR Apache-2.0 |
| tao | 0.38.1 | Apache-2.0 |
| tao-macros | 0.1.4 | MIT OR Apache-2.0 |
| tar | 0.4.47 | MIT OR Apache-2.0 |
| target-lexicon | 0.13.5 | Apache-2.0 WITH LLVM-exception |
| tauri | 2.13.1 | Apache-2.0 OR MIT |
| tauri-build | 2.8.1 | Apache-2.0 OR MIT |
| tauri-codegen | 2.8.1 | Apache-2.0 OR MIT |
| tauri-macros | 2.8.1 | Apache-2.0 OR MIT |
| tauri-plugin | 2.8.1 | Apache-2.0 OR MIT |
| tauri-plugin-autostart | 2.7.0 | Apache-2.0 OR MIT |
| tauri-plugin-dialog | 2.9.0 | Apache-2.0 OR MIT |
| tauri-plugin-fs | 2.8.0 | Apache-2.0 OR MIT |
| tauri-plugin-global-shortcut | 2.4.1 | Apache-2.0 OR MIT |
| tauri-plugin-notification | 2.8.1 | Apache-2.0 OR MIT |
| tauri-plugin-process | 2.4.0 | Apache-2.0 OR MIT |
| tauri-plugin-single-instance | 2.5.5 | Apache-2.0 OR MIT |
| tauri-plugin-updater | 2.14.1 | Apache-2.0 OR MIT |
| tauri-runtime | 2.13.1 | Apache-2.0 OR MIT |
| tauri-runtime-wry | 2.14.0 | Apache-2.0 OR MIT |
| tauri-utils | 2.11.1 | Apache-2.0 OR MIT |
| tauri-winres | 0.3.7 | MIT |
| tauri-winrt-notification | 0.8.1 | MIT OR Apache-2.0 |
| tempfile | 3.27.0 | MIT OR Apache-2.0 |
| tendril | 0.5.1 | MIT OR Apache-2.0 |
| termcolor | 1.4.1 | Unlicense OR MIT |
| thiserror | 1.0.69 | MIT OR Apache-2.0 |
| thiserror | 2.0.32 | MIT OR Apache-2.0 |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.32 | MIT OR Apache-2.0 |
| time | 0.3.55 | MIT OR Apache-2.0 |
| time-core | 0.1.9 | MIT OR Apache-2.0 |
| time-macros | 0.2.32 | MIT OR Apache-2.0 |
| tinystr | 0.8.5 | Unicode-3.0 |
| tinyvec | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| tokenizers | 0.23.2 | Apache-2.0 |
| tokio | 1.55.1 | MIT |
| tokio-rustls | 0.26.6 | MIT OR Apache-2.0 |
| tokio-util | 0.7.20 | MIT |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_edit | 0.25.22+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 |
| tower | 0.5.3 | MIT |
| tower-http | 0.7.1 | MIT |
| tower-layer | 0.3.3 | MIT |
| tower-service | 0.3.3 | MIT |
| tracing | 0.1.45 | MIT |
| tracing-attributes | 0.1.32 | MIT |
| tracing-core | 0.1.37 | MIT |
| transcribe-cpp | 0.6.0 | MIT |
| transcribe-cpp-sys | 0.6.0 | MIT |
| transcribe-cpp-types | 0.6.0 | MIT |
| transpose | 0.2.3 | MIT OR Apache-2.0 |
| tray-icon | 0.27.0 | MIT OR Apache-2.0 |
| try-lock | 0.2.5 | MIT |
| typed-path | 0.13.0 | MIT OR Apache-2.0 |
| typeid | 1.0.3 | MIT OR Apache-2.0 |
| typenum | 1.20.1 | MIT OR Apache-2.0 |
| uds_windows | 1.2.1 | MIT |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-normalization | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-normalization-alignments | 0.1.12 | MIT/Apache-2.0 |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 |
| unicode_categories | 0.1.1 | MIT OR Apache-2.0 |
| universal-hash | 0.5.1 | MIT OR Apache-2.0 |
| untrusted | 0.9.0 | ISC |
| ureq | 3.6.1 | MIT OR Apache-2.0 |
| ureq-proto | 0.7.3 | MIT OR Apache-2.0 |
| url | 2.5.9 | MIT OR Apache-2.0 |
| urlpattern | 0.6.0 | MIT |
| utf8-zero | 0.8.1 | MIT OR Apache-2.0 |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT |
| utf_types | 1.0.0 | Apache-2.0 OR MIT |
| uuid | 1.30.1 | Apache-2.0 OR MIT |
| version-compare | 0.2.2 | MIT |
| version_check | 0.9.5 | MIT/Apache-2.0 |
| vswhom | 0.1.0 | MIT |
| vswhom-sys | 0.1.3 | MIT |
| walkdir | 2.5.1 | Unlicense/MIT |
| want | 0.3.2 | MIT |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| wasip2 | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| wasm-bindgen | 0.2.132 | MIT OR Apache-2.0 |
| wasm-bindgen-futures | 0.4.82 | MIT OR Apache-2.0 |
| wasm-bindgen-macro | 0.2.132 | MIT OR Apache-2.0 |
| wasm-bindgen-macro-support | 0.2.132 | MIT OR Apache-2.0 |
| wasm-bindgen-shared | 0.2.132 | MIT OR Apache-2.0 |
| wasm-streams | 0.5.0 | MIT OR Apache-2.0 |
| web-sys | 0.3.109 | MIT OR Apache-2.0 |
| web-time | 1.1.0 | MIT OR Apache-2.0 |
| web_atoms | 0.3.0 | MIT OR Apache-2.0 |
| webkit2gtk | 3.1.0 | MIT |
| webkit2gtk-sys | 3.1.0 | MIT |
| webpki-root-certs | 1.0.12 | CDLA-Permissive-2.0 |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 |
| webview2-com | 0.39.1 | MIT |
| webview2-com-macros | 0.8.1 | MIT |
| webview2-com-sys | 0.39.1 | MIT |
| winapi | 0.3.9 | MIT/Apache-2.0 |
| winapi-i686-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 |
| winapi-util | 0.1.11 | Unlicense OR MIT |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 |
| window-vibrancy | 0.8.1 | Apache-2.0 OR MIT |
| windows | 0.54.0 | MIT OR Apache-2.0 |
| windows | 0.62.2 | MIT OR Apache-2.0 |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 |
| windows-core | 0.54.0 | MIT OR Apache-2.0 |
| windows-core | 0.62.2 | MIT OR Apache-2.0 |
| windows-future | 0.3.2 | MIT OR Apache-2.0 |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 |
| windows-link | 0.100.0 | MIT OR Apache-2.0 |
| windows-link | 0.101.0 | MIT OR Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-native-keyring-store | 1.1.0 | MIT OR Apache-2.0 |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 |
| windows-registry | 0.101.0 | MIT OR Apache-2.0 |
| windows-registry | 0.6.1 | MIT OR Apache-2.0 |
| windows-result | 0.1.2 | MIT OR Apache-2.0 |
| windows-result | 0.101.0 | MIT OR Apache-2.0 |
| windows-result | 0.4.1 | MIT OR Apache-2.0 |
| windows-strings | 0.101.0 | MIT OR Apache-2.0 |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 |
| windows-sys | 0.45.0 | MIT OR Apache-2.0 |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| windows-targets | 0.42.2 | MIT OR Apache-2.0 |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 |
| windows-version | 0.1.7 | MIT OR Apache-2.0 |
| windows_aarch64_gnullvm | 0.42.2 | MIT OR Apache-2.0 |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 |
| windows_aarch64_msvc | 0.42.2 | MIT OR Apache-2.0 |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 |
| windows_i686_gnu | 0.42.2 | MIT OR Apache-2.0 |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 |
| windows_i686_msvc | 0.42.2 | MIT OR Apache-2.0 |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_gnu | 0.42.2 | MIT OR Apache-2.0 |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_gnullvm | 0.42.2 | MIT OR Apache-2.0 |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_msvc | 0.42.2 | MIT OR Apache-2.0 |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 |
| winnow | 1.0.5 | MIT |
| winreg | 0.56.0 | MIT |
| wit-bindgen | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| writeable | 0.6.4 | Unicode-3.0 |
| wry | 0.58.3 | Apache-2.0 OR MIT |
| x11 | 2.21.0 | MIT |
| x11-dl | 2.21.0 | MIT |
| x11rb | 0.13.2 | MIT OR Apache-2.0 |
| x11rb-protocol | 0.13.2 | MIT OR Apache-2.0 |
| xattr | 1.7.0 | MIT OR Apache-2.0 |
| xkeysym | 0.2.1 | MIT OR Apache-2.0 OR Zlib |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zbus | 5.19.3 | MIT |
| zbus | 6.12.0 | MIT |
| zbus-secret-service-keyring-store | 1.0.1 | MIT OR Apache-2.0 |
| zbus_macros | 5.19.3 | MIT |
| zbus_macros | 6.12.0 | MIT |
| zbus_names | 4.3.5 | MIT |
| zbus_utils | 6.3.0 | MIT |
| zcheapstr | 1.4.0 | MIT |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT |
| zerotrie | 0.2.5 | Unicode-3.0 |
| zerovec | 0.11.9 | Unicode-3.0 |
| zerovec-derive | 0.11.7 | Unicode-3.0 |
| zip | 9.10.1 | MIT |
| zlib-rs | 0.6.10 | Zlib |
| zmij | 1.0.23 | MIT |
| zocket | 0.3.0 | MIT |
| zopfli | 0.8.4 | Apache-2.0 |
| zoter | 0.3.1 | MIT |
| zruntime | 0.3.1 | MIT |
| zstd | 0.14.6 | BSD-3-Clause |
| zstd-safe | 8.5.0 | BSD-3-Clause |
| zstd-sys | 2.2.1+zstd.1.6.0 | BSD-3-Clause AND BSD-2-Clause |
| zvariant | 5.15.3 | MIT |
| zvariant_derive | 5.15.1 | MIT |
| zvariant_utils | 4.2.2 | MIT |

### npm packages (125)

| Package | Version | License |
|---|---|---|
| @emnapi/core | 1.11.3 | MIT |
| @emnapi/runtime | 1.11.3 | MIT |
| @emnapi/wasi-threads | 1.2.3 | MIT |
| @jridgewell/gen-mapping | 0.3.13 | MIT |
| @jridgewell/remapping | 2.3.5 | MIT |
| @jridgewell/resolve-uri | 3.1.3 | MIT |
| @jridgewell/sourcemap-codec | 1.6.0 | MIT |
| @jridgewell/trace-mapping | 0.3.31 | MIT |
| @napi-rs/wasm-runtime | 1.2.2 | MIT |
| @oxc-project/types | 0.164.0 | MIT |
| @playwright/test | 1.66.1 | Apache-2.0 |
| @rolldown/binding-android-arm-eabi | 1.6.0 | MIT |
| @rolldown/binding-android-arm64 | 1.6.0 | MIT |
| @rolldown/binding-darwin-arm64 | 1.6.0 | MIT |
| @rolldown/binding-darwin-x64 | 1.6.0 | MIT |
| @rolldown/binding-freebsd-x64 | 1.6.0 | MIT |
| @rolldown/binding-linux-arm-gnueabihf | 1.6.0 | MIT |
| @rolldown/binding-linux-arm64-gnu | 1.6.0 | MIT |
| @rolldown/binding-linux-arm64-musl | 1.6.0 | MIT |
| @rolldown/binding-linux-ppc64-gnu | 1.6.0 | MIT |
| @rolldown/binding-linux-s390x-gnu | 1.6.0 | MIT |
| @rolldown/binding-linux-x64-gnu | 1.6.0 | MIT |
| @rolldown/binding-linux-x64-musl | 1.6.0 | MIT |
| @rolldown/binding-openharmony-arm64 | 1.6.0 | MIT |
| @rolldown/binding-wasm32-wasi | 1.6.0 | MIT |
| @rolldown/binding-win32-arm64-msvc | 1.6.0 | MIT |
| @rolldown/binding-win32-x64-msvc | 1.6.0 | MIT |
| @rolldown/pluginutils | 1.1.2 | MIT |
| @tailwindcss/node | 4.3.5 | MIT |
| @tailwindcss/oxide | 4.3.5 | MIT |
| @tailwindcss/oxide-android-arm64 | 4.3.5 | MIT |
| @tailwindcss/oxide-darwin-arm64 | 4.3.5 | MIT |
| @tailwindcss/oxide-darwin-x64 | 4.3.5 | MIT |
| @tailwindcss/oxide-freebsd-x64 | 4.3.5 | MIT |
| @tailwindcss/oxide-linux-arm-gnueabihf | 4.3.5 | MIT |
| @tailwindcss/oxide-linux-arm64-gnu | 4.3.5 | MIT |
| @tailwindcss/oxide-linux-arm64-musl | 4.3.5 | MIT |
| @tailwindcss/oxide-linux-x64-gnu | 4.3.5 | MIT |
| @tailwindcss/oxide-linux-x64-musl | 4.3.5 | MIT |
| @tailwindcss/oxide-wasm32-wasi | 4.3.5 | MIT |
| @tailwindcss/oxide-win32-arm64-msvc | 4.3.5 | MIT |
| @tailwindcss/oxide-win32-x64-msvc | 4.3.5 | MIT |
| @tailwindcss/vite | 4.3.5 | MIT |
| @tauri-apps/api | 2.13.0 | Apache-2.0 OR MIT |
| @tauri-apps/cli | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-darwin-arm64 | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-darwin-x64 | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-linux-arm-gnueabihf | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-linux-arm64-gnu | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-linux-arm64-musl | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-linux-riscv64-gnu | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-linux-x64-gnu | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-linux-x64-musl | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-win32-arm64-msvc | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-win32-ia32-msvc | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/cli-win32-x64-msvc | 2.13.1 | Apache-2.0 OR MIT |
| @tauri-apps/plugin-dialog | 2.9.0 | MIT OR Apache-2.0 |
| @tauri-apps/plugin-process | 2.4.0 | MIT OR Apache-2.0 |
| @tybys/wasm-util | 0.10.3 | MIT |
| @types/react | 19.3.4 | MIT |
| @types/react-dom | 19.3.0 | MIT |
| @typescript/typescript-aix-ppc64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-android-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-darwin-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-darwin-x64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-freebsd-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-freebsd-x64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-arm | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-loong64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-mips64el | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-ppc64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-riscv64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-s390x | 7.1.2 | Apache-2.0 |
| @typescript/typescript-linux-x64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-netbsd-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-netbsd-x64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-openbsd-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-openbsd-x64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-sunos-x64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-win32-arm64 | 7.1.2 | Apache-2.0 |
| @typescript/typescript-win32-x64 | 7.1.2 | Apache-2.0 |
| @vitejs/plugin-react | 6.4.0 | MIT |
| csstype | 3.2.4 | MIT |
| detect-libc | 2.1.2 | Apache-2.0 |
| enhanced-resolve | 5.29.0 | MIT |
| fdir | 6.5.0 | MIT |
| fsevents | 2.3.3 | MIT |
| graceful-fs | 4.2.12 | BlueOak-1.0.0 |
| html-parse-stringify | 4.0.1 | MIT |
| i18next | 27.2.17 | MIT |
| jiti | 2.7.0 | MIT |
| lightningcss | 1.33.0 | MPL-2.0 |
| lightningcss-android-arm64 | 1.33.0 | MPL-2.0 |
| lightningcss-darwin-arm64 | 1.33.0 | MPL-2.0 |
| lightningcss-darwin-x64 | 1.33.0 | MPL-2.0 |
| lightningcss-freebsd-x64 | 1.33.0 | MPL-2.0 |
| lightningcss-linux-arm-gnueabihf | 1.33.0 | MPL-2.0 |
| lightningcss-linux-arm64-gnu | 1.33.0 | MPL-2.0 |
| lightningcss-linux-arm64-musl | 1.33.0 | MPL-2.0 |
| lightningcss-linux-x64-gnu | 1.33.0 | MPL-2.0 |
| lightningcss-linux-x64-musl | 1.33.0 | MPL-2.0 |
| lightningcss-win32-arm64-msvc | 1.33.0 | MPL-2.0 |
| lightningcss-win32-x64-msvc | 1.33.0 | MPL-2.0 |
| lucide-react | 1.98.0 | ISC |
| magic-string | 1.5.4 | MIT |
| nanoid | 3.3.20 | MIT |
| napi-windows-process-start-time | 0.1.0 | MIT |
| picocolors | 1.1.1 | ISC |
| picomatch | 4.0.7 | MIT |
| playwright | 1.66.1 | Apache-2.0 |
| playwright-core | 1.66.1 | Apache-2.0 |
| postcss | 8.5.35 | MIT |
| react | 19.3.1 | MIT |
| react-dom | 19.3.1 | MIT |
| react-i18next | 18.0.6 | MIT |
| rolldown | 1.6.0 | MIT |
| scheduler | 0.28.0 | MIT |
| source-map-js | 1.3.0 | BSD-3-Clause |
| tailwindcss | 4.3.5 | MIT |
| tapable | 2.3.6 | MIT |
| tinyglobby | 0.2.17 | MIT |
| tslib | 2.8.1 | 0BSD |
| typescript | 7.1.2 | Apache-2.0 |
| vite | 8.4.6 | MIT |

<!-- END GENERATED INVENTORY -->
