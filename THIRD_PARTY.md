# Third-party notices

VoiceDeck itself is licensed under GPL-3.0-or-later; see [LICENSE](LICENSE).

This file is a human-readable inventory of the main third-party components.
A generated SBOM is attached to GitHub releases. Exact dependency versions are
pinned in `package-lock.json`, `src-tauri/Cargo.lock` and
`src-tauri/translate-worker/Cargo.lock`.

## Rust and frontend dependencies

| Component | License | Use |
|---|---|---|
| Tauri 2 / Wry / Tao | MIT OR Apache-2.0 | desktop shell |
| transcribe.cpp / ggml | MIT | ASR engine |
| CTranslate2 | MIT | local translation worker |
| ruy | Apache-2.0 | CPU GEMM backend |
| sentencepiece | Apache-2.0 | MT tokenizers |
| Silero VAD model | MIT (as distributed upstream) | voice activity detection |
| keyring / aes-gcm / argon2 | MIT OR Apache-2.0 | credential storage and sync encryption |
| React / Vite / Tailwind / i18next | MIT | UI |

## Speech and translation models (downloaded on demand)

VoiceDeck does not bundle speech-model weights. Models are downloaded from the
URLs recorded in the model catalog, and the user is responsible for checking
the upstream license before use.

| Model family | Upstream license | Notes |
|---|---|---|
| Whisper GGML/GGUF conversions | MIT | original OpenAI Whisper weights are MIT |
| GigaAM v3/v4 and Multilingual v2 GGUF conversions | MIT | VoiceDeck does not redistribute GigaAM weights; they are downloaded from Hugging Face at user request. Attribution: Sber/ai-sage and handy-computer. |
| GigaAM-Dev / GigaAM-Dev 10K GGUF (community fine-tune) | MIT | Synthetic-speech fine-tune of GigaAM v4 for IT terminology by alesha-pro; weights are downloaded from Hugging Face at user request. |
| GigaAM Multilingual v2 ru+en GGUF (community fine-tune) | MIT | Community modification by egorsok that conditions the Russian language slot on a Russian+English mix so English terms stay in Latin script; weights are downloaded from Hugging Face at user request. |
| QwenCleo-ASR 1.7B | Apache-2.0 | Egyptian Arabic / Arabic-English fine-tune of Qwen3-ASR by Mohammed Aly; GGUF by reomar15; downloaded on request. |
| ivrit.ai Whisper large-v3-turbo | Apache-2.0 | Hebrew Whisper fine-tune by ivrit.ai; GGUF by adolan; downloaded on request. |
| NB-Whisper Medium / KB-Whisper Medium | Apache-2.0 | Norwegian and Swedish Whisper medium fine-tunes by NbAiLab and KBLab; downloaded on request. |
| Underdog Bark 3.0 / Pro / Clean | CC-BY-4.0 | Conway Research Parakeet TDT fine-tunes; GGUF by joshthomasdev; downloaded on request. |
| Granite Speech 5.0 470M TurboCTC Multilingual | Apache-2.0 | IBM multilingual release; GGUF by 17slever17; downloaded on request. |
| Parakeet TDT v3 / Unified EN | CC-BY-4.0 | NVIDIA; attribution required |
| OPUS-MT (Helsinki-NLP) | CC-BY-4.0 | attribution required |
| M2M100 418M | MIT | multilingual translation |
| NLLB-200 distilled 600M | CC-BY-NC-4.0 | non-commercial use only; optional component |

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
listed here so the public release documentation covers them as well:

| Release tag | Contents | License |
|---|---|---|
| `components-cuda-v1` | CUDA backend module and CUDA runtime DLLs | MIT (ggml module) / NVIDIA EULA (runtime) |
| `components-vulkan-v1` | Vulkan backend module and loader | MIT / Apache-2.0 |
| `components-mt-worker-v1` | CTranslate2 worker executable | MIT |
| `components-mt-opus-v1` | OPUS-MT ru→en model | CC-BY-4.0 |
| `components-mt-m2m100-v1` | M2M100 418M int8 model | MIT |
| `components-mt-nllb-v1` | NLLB-200 600M int8 model | CC-BY-NC-4.0 |
| `components-models-v1` | Silero VAD model | MIT |

## Model attribution

When redistributing model files, keep the license and attribution files from
the upstream repository. NLLB is not suitable for commercial redistribution.
