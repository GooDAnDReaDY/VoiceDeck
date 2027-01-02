//! On-demand local LLM runtime for the assistant and post-processing.
//!
//! The runtime is a pinned llama.cpp `llama-server` build downloaded from the
//! official ggml-org release. Models are curated GGUF files downloaded from
//! Hugging Face. Nothing is bundled in the installer.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::hash::sha256_file;

/// The runtime carries a Vulkan-capable llama-server: the same archive
/// works CPU-only when no GPU driver is present, and offloads every layer
/// when the compute settings ask for a GPU. The tag bump forces a
/// reinstall of the older CPU-only archive. Linux changes its asset
/// independently from Windows, so the tags are kept separate there.
#[cfg(windows)]
const RUNTIME_TAG: &str = "b13047-vulkan";
#[cfg(target_os = "linux")]
const RUNTIME_TAG: &str = "b13047-vulkan-linux";
#[cfg(target_os = "macos")]
const RUNTIME_TAG: &str = "b13047-metal-macos";
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
const RUNTIME_TAG: &str = "unsupported";

/// Serializes start finalization, stop and removal so a stop cannot land
/// between the ownership re-check and the published endpoint (audit L10).
static LOCAL_LLM_OP: Mutex<()> = Mutex::new(());
const RUNTIME_MARKER: &str = "runtime.json";

struct RuntimeAsset {
    url: &'static str,
    sha256: &'static str,
    size: u64,
    archive: &'static str,
}

fn runtime_asset() -> Option<RuntimeAsset> {
    #[cfg(windows)]
    {
        Some(RuntimeAsset {
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13047/llama-b13047-bin-win-vulkan-x64.zip",
            sha256: "c9612fcf6c8ef4f7c641c3c4a1da34e0b96291f1c90bd972e61b312e74eb023d",
            size: 38_685_366,
            archive: "llama-runtime.zip",
        })
    }
    #[cfg(target_os = "linux")]
    {
        Some(RuntimeAsset {
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13047/llama-b13047-bin-ubuntu-vulkan-x64.tar.gz",
            sha256: "f165d9ec87f0669d84c2b6dbda8bf03d1f327db87d9b7716f3f71c57043578b2",
            size: 36_596_263,
            archive: "llama-runtime.tar.gz",
        })
    }
    #[cfg(target_os = "macos")]
    {
        // macOS arm64 build with Metal; the archive ships relative dylib
        // symlinks that the safe tar extraction accepts.
        Some(RuntimeAsset {
            url: "https://github.com/ggml-org/llama.cpp/releases/download/b13047/llama-b13047-bin-macos-arm64.tar.gz",
            sha256: "9a60e6c44ff8d720f115aae2d1a6fe3f285d17d00a7cb509420e9988a79cd259",
            size: 17_197_066,
            archive: "llama-runtime.tar.gz",
        })
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

struct ModelDef {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    license: &'static str,
    params: &'static str,
    size: u64,
    sha256: &'static str,
    url: &'static str,
    filename: &'static str,
    /// Cleanup quality per language, 1-10. Hand-rated from public
    /// benchmarks and day-to-day use; (language, score), best first.
    ratings: &'static [(&'static str, u8)],
}

const MODELS: &[ModelDef] = &[
    ModelDef {
        id: "qwen2.5-1.5b",
        name: "Qwen2.5 1.5B Instruct",
        description: "Fast, lightweight assistant for rewriting, summaries and fixes.",
        license: "Apache-2.0",
        params: "1.5B",
        size: 1_117_320_736,
        sha256: "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
        url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/dd26da440ef0330c47919d1ecae0966d24022222/qwen2.5-1.5b-instruct-q4_k_m.gguf",
        filename: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        ratings: &[("ru", 5), ("en", 6)],
    },
    ModelDef {
        id: "qwen2.5-3b",
        name: "Qwen2.5 3B Instruct",
        description: "Balanced quality and speed for everyday assistant work.",
        license: "Qwen license",
        params: "3B",
        size: 1_929_903_264,
        sha256: "9c9f56a391a3abbd5b89d0245bf6106081bcc3173119d4229235dd9d23253f94",
        url: "https://huggingface.co/bartowski/Qwen2.5-3B-Instruct-GGUF/resolve/254600e47ea694216f6108325376ce5b35d456a1/Qwen2.5-3B-Instruct-Q4_K_M.gguf",
        filename: "Qwen2.5-3B-Instruct-Q4_K_M.gguf",
        ratings: &[("ru", 6), ("en", 7)],
    },
    ModelDef {
        id: "phi-3.5-mini",
        name: "Phi-3.5 Mini Instruct",
        description: "Strong English reasoning and summaries; modest memory footprint.",
        license: "MIT",
        params: "3.8B",
        size: 1_955_477_280,
        sha256: "5e005a663fc15ee51c9aea089fbd63a557458b020ee799e369d17da273a8b855",
        url: "https://huggingface.co/bartowski/Phi-3.5-mini-instruct-GGUF/resolve/6d70da17e749a471ccb62ade694486011a75cda3/Phi-3.5-mini-instruct-Q3_K_M.gguf",
        filename: "Phi-3.5-mini-instruct-Q3_K_M.gguf",
        ratings: &[("en", 8), ("ru", 3)],
    },
    ModelDef {
        id: "llama-3.2-3b",
        name: "Llama 3.2 3B Instruct",
        description: "General assistant model with good instruction following.",
        license: "Llama 3.2",
        params: "3B",
        size: 1_687_159_520,
        sha256: "9c7df2ad763afa3ea861a655b0b6f53ccf4764d0f16f256676146e508fe6fed9",
        url: "https://huggingface.co/mradermacher/Llama-3.2-3B-Instruct-GGUF/resolve/54938ade4efd30b6ffa3315ea4d740d2c5fa799e/Llama-3.2-3B-Instruct.Q3_K_M.gguf",
        filename: "Llama-3.2-3B-Instruct.Q3_K_M.gguf",
        ratings: &[("en", 7), ("ru", 4)],
    },
    ModelDef {
        id: "qwen3-1.7b",
        name: "Qwen3 1.7B Instruct",
        description: "Fast Apache-2.0 assistant with solid multilingual cleanup quality.",
        license: "Apache-2.0",
        params: "1.7B",
        size: 1_282_439_584,
        sha256: "72c5c3cb38fa32d5256e2fe30d03e7a64c6c79e668ad84057e3bd66e250b24fb",
        url: "https://huggingface.co/bartowski/Qwen_Qwen3-1.7B-GGUF/resolve/dcb19155b962dbb6389f4691a982043a8e651022/Qwen_Qwen3-1.7B-Q4_K_M.gguf",
        filename: "Qwen_Qwen3-1.7B-Q4_K_M.gguf",
        ratings: &[("en", 7), ("ru", 6)],
    },
    ModelDef {
        id: "gemma-3-1b",
        name: "Gemma 3 1B Instruct",
        description: "Smallest curated model; quick fixes and summaries on modest machines.",
        license: "Gemma Terms of Use",
        params: "1B",
        size: 806_058_240,
        sha256: "8ccc5cd1f1b3602548715ae25a66ed73fd5dc68a210412eea643eb20eb75a135",
        url: "https://huggingface.co/ggml-org/gemma-3-1b-it-GGUF/resolve/f9c28bcd85737ffc5aef028638d3341d49869c27/gemma-3-1b-it-Q4_K_M.gguf",
        filename: "gemma-3-1b-it-Q4_K_M.gguf",
        ratings: &[("en", 6), ("ru", 5)],
    },
    ModelDef {
        id: "llama-3.2-1b",
        name: "Llama 3.2 1B Instruct",
        description: "Compact English-first assistant for light rewrites.",
        license: "Llama 3.2",
        params: "1B",
        size: 807_694_464,
        sha256: "6f85a640a97cf2bf5b8e764087b1e83da0fdb51d7c9fab7d0fece9385611df83",
        url: "https://huggingface.co/bartowski/Llama-3.2-1B-Instruct-GGUF/resolve/067b946cf014b7c697f3654f621d577a3e3afd1c/Llama-3.2-1B-Instruct-Q4_K_M.gguf",
        filename: "Llama-3.2-1B-Instruct-Q4_K_M.gguf",
        ratings: &[("en", 6), ("ru", 3)],
    },
    ModelDef {
        id: "qwen3-4b",
        name: "Qwen3 4B Instruct",
        description: "Strongest Apache-2.0 cleanup quality below the 7B tier; needs more RAM.",
        license: "Apache-2.0",
        params: "4B",
        size: 2_075_618_240,
        sha256: "29183d72b1b4e9666287d82acb9aea189512c99cb3bf6d9c77c4a43ebcb30414",
        url: "https://huggingface.co/bartowski/Qwen_Qwen3-4B-GGUF/resolve/cb76885dc66d50759b207c5a48c4e78dfa00c638/Qwen_Qwen3-4B-Q3_K_M.gguf",
        filename: "Qwen_Qwen3-4B-Q3_K_M.gguf",
        ratings: &[("en", 8), ("ru", 7)],
    },
    ModelDef {
        id: "qwen3-4b-2507",
        name: "Qwen3 4B Instruct 2507",
        description: "Best multilingual quality in the 2-5B tier; strong Russian cleanup (July 2025 refresh).",
        license: "Apache-2.0",
        params: "4B",
        size: 2_075_618_016,
        sha256: "35295e9a0a42eff5ebc592412c754991c0b6cc36bf4f282b2a491b211476752d",
        url: "https://huggingface.co/bartowski/Qwen_Qwen3-4B-Instruct-2507-GGUF/resolve/ae44f08e1392f39c0e474af10c3ff8355c8b6688/Qwen_Qwen3-4B-Instruct-2507-Q3_K_M.gguf",
        filename: "Qwen_Qwen3-4B-Instruct-2507-Q3_K_M.gguf",
        ratings: &[("en", 8), ("ru", 7)],
    },
    ModelDef {
        id: "gemma-3-4b",
        name: "Gemma 3 4B Instruct",
        description: "Google's 140-language model; careful with grammar and punctuation across languages.",
        license: "Gemma Terms of Use",
        params: "4B",
        size: 2_098_324_064,
        sha256: "13c19172a872a170fc4bda9400e233f47a132c5e67af0d734abcefea07745c64",
        url: "https://huggingface.co/mradermacher/gemma-3-4b-it-GGUF/resolve/e56c13477dcc8df696d26d2b62e44dc81dd423db/gemma-3-4b-it.Q3_K_M.gguf",
        filename: "gemma-3-4b-it.Q3_K_M.gguf",
        ratings: &[("en", 8), ("ru", 6)],
    },
    ModelDef {
        id: "phi-4-mini",
        name: "Phi-4 Mini Instruct",
        description: "MIT-licensed 3.8B model with strong instruction following for rewrites and fixes.",
        license: "MIT",
        params: "3.8B",
        size: 2_491_874_272,
        sha256: "88c00229914083cd112853aab84ed51b87bdf6b9ce42f532d8c85c7c63b1730a",
        url: "https://huggingface.co/unsloth/Phi-4-mini-instruct-GGUF/resolve/78eb92a46fc37e6b524df991ed9aca9bc6aa7b80/Phi-4-mini-instruct-Q4_K_M.gguf",
        filename: "Phi-4-mini-instruct-Q4_K_M.gguf",
        ratings: &[("en", 8), ("ru", 4)],
    },
    ModelDef {
        id: "smollm3-3b",
        name: "SmolLM3 3B Instruct",
        description: "HuggingFace's July 2025 3B model; fast bilingual-friendly cleanup on modest machines.",
        license: "Apache-2.0",
        params: "3B",
        size: 1_915_306_528,
        sha256: "4de907d2d388a5508fb7cb443a06effe14cce3518b0a78d3bdd9e74d9edce989",
        url: "https://huggingface.co/unsloth/SmolLM3-3B-GGUF/resolve/a7bc17204c8a326d6bd6e466e076959eddae2025/SmolLM3-3B-Q4_K_M.gguf",
        filename: "SmolLM3-3B-Q4_K_M.gguf",
        ratings: &[("en", 7), ("ru", 5)],
    },
    ModelDef {
        id: "granite-4-micro",
        name: "Granite 4.0 Micro Instruct",
        description: "IBM's October 2025 efficiency-focused 3B model; concise, low-RAM cleanup.",
        license: "Apache-2.0",
        params: "3B",
        size: 2_099_502_496,
        sha256: "bd9d7b4795b9dc44e3e81aeae93bb5d8e6b891b7e823be5bf9910ed3ac060baf",
        url: "https://huggingface.co/bartowski/ibm-granite_granite-4.0-micro-GGUF/resolve/b3bc81cc649daab3d7c43bbdc8ff6eb3df1aec2f/ibm-granite_granite-4.0-micro-Q4_K_M.gguf",
        filename: "ibm-granite_granite-4.0-micro-Q4_K_M.gguf",
        ratings: &[("en", 7), ("ru", 3)],
    },
    ModelDef {
        id: "gemma-2-2b",
        name: "Gemma 2 2B Instruct (text)",
        description: "Text-tuned 2B: keeps headings, splits paragraphs and fixes punctuation without inventing content; the lightest reliable cleanup pick.",
        license: "Gemma Terms of Use",
        params: "2B",
        size: 1_708_582_752,
        sha256: "e0aee85060f168f0f2d8473d7ea41ce2f3230c1bc1374847505ea599288a7787",
        url: "https://huggingface.co/bartowski/gemma-2-2b-it-GGUF/resolve/855f67caed130e1befc571b52bd181be2e858883/gemma-2-2b-it-Q4_K_M.gguf",
        filename: "gemma-2-2b-it-Q4_K_M.gguf",
        ratings: &[("en", 6), ("ru", 4)],
    },
    ModelDef {
        id: "exaone-2.4b",
        name: "EXAONE 3.5 2.4B Instruct (text)",
        description: "LG's text-centered bilingual model: precise wording in English and Korean, careful with mixed-language dictation notes.",
        license: "EXAONE AI Model License",
        params: "2.4B",
        size: 1_644_918_272,
        sha256: "1660a3794acc33437137faab5cb3fb2b2c4191d0a4ec991d4c31a7197cb2cdbf",
        url: "https://huggingface.co/LGAI-EXAONE/EXAONE-3.5-2.4B-Instruct-GGUF/resolve/142acae803a41c206e8d0fa978c6102c748911bb/EXAONE-3.5-2.4B-Instruct-Q4_K_M.gguf",
        filename: "EXAONE-3.5-2.4B-Instruct-Q4_K_M.gguf",
        ratings: &[("en", 6), ("ru", 2)],
    },
    ModelDef {
        id: "granite-31-2b",
        name: "Granite 3.1 2B Instruct (text)",
        description: "IBM enterprise text model: literal, conservative edits; ideal when the transcript must be cleaned but never paraphrased.",
        license: "Apache-2.0",
        params: "2B",
        size: 1_545_295_424,
        sha256: "774269c82fde2720ea18dcf457fb5bd028fe096139a0735f4ad59c0a270cfc9c",
        url: "https://huggingface.co/bartowski/granite-3.1-2b-instruct-GGUF/resolve/e47b8b46c04cede00f9e19d5a846551b14b2efce/granite-3.1-2b-instruct-Q4_K_M.gguf",
        filename: "granite-3.1-2b-instruct-Q4_K_M.gguf",
        ratings: &[("en", 7), ("ru", 3)],
    },
    ModelDef {
        id: "minicpm3-4b",
        name: "MiniCPM3 4B (text)",
        description: "Text-strong 4B writer: well-structured lists and long-sentence rewrites; the best editing feel below the 5B mark.",
        license: "MiniCPM Model License",
        params: "4B",
        size: 2_022_062_048,
        sha256: "48a24e128f945958db2cbc6803f81aeb339ef37ae2dfead3d4a47dff26251943",
        url: "https://huggingface.co/mradermacher/MiniCPM3-4B-GGUF/resolve/cfa7256f59949d62a5c38f7335e7ccbde3f89578/MiniCPM3-4B.Q3_K_M.gguf",
        filename: "MiniCPM3-4B.Q3_K_M.gguf",
        ratings: &[("en", 7), ("ru", 4)],
    },
    ModelDef {
        id: "nemotron-mini-4b",
        name: "Nemotron Mini 4B Instruct (text)",
        description: "NVIDIA's instruction-following model: strong adherence to edit instructions, preserves the speaker's meaning under rewrites.",
        license: "NVIDIA Open Model License",
        params: "4B",
        size: 2_297_240_864,
        sha256: "bf370797092b3b2d8560a7e263d4c939084e1c14fbc355a57da8a844b4321ee4",
        url: "https://huggingface.co/mradermacher/Nemotron-Mini-4B-Instruct-GGUF/resolve/3879731f7b24359a7084beb526a6623f5922da64/Nemotron-Mini-4B-Instruct.Q3_K_M.gguf",
        filename: "Nemotron-Mini-4B-Instruct.Q3_K_M.gguf",
        ratings: &[("en", 7), ("ru", 3)],
    },
    ModelDef {
        id: "grmr-2b-instruct",
        name: "GRMR 2B (grammar specialist)",
        description: "Purpose-built grammar correction fine-tune of Gemma 2. Fixes grammar, punctuation and spelling with minimal edits.",
        license: "Apache-2.0",
        params: "~2B",
        size: 1_708_582_560,
        sha256: "6695dd2808852b6de40ddec7ee97732c1aac14e832935d16d33e8b72c77e0397",
        url: "https://huggingface.co/bartowski/GRMR-2B-Instruct-GGUF/resolve/3a94491033578f586d9561b7ed9dfb38631a4c59/GRMR-2B-Instruct-Q4_K_M.gguf",
        filename: "GRMR-2B-Instruct-Q4_K_M.gguf",
        ratings: &[("en", 9), ("ru", 3)],
    },
    ModelDef {
        id: "lfm2-8b-a1b",
        name: "LFM2 8B A1B (MoE, fast)",
        description: "Liquid AI mixture-of-experts: 8B total / 1.5B active parameters — close to 3B speed with 8B quality. Strong cleanup and rewriting.",
        license: "LFM-Open-1.0",
        params: "~8B (1.5B active)",
        size: 5_044_779_712,
        sha256: "d2185b22630fc68043dac7182f12e86e5ad14990229a90b6c9ad3f4421ddaf82",
        url: "https://huggingface.co/LiquidAI/LFM2-8B-A1B-GGUF/resolve/145e98524a2ed11d35a45e0080febcee063749b6/LFM2-8B-A1B-Q4_K_M.gguf",
        filename: "LFM2-8B-A1B-Q4_K_M.gguf",
        ratings: &[("en", 8), ("ru", 4)],
    },
    ModelDef {
        id: "lfm3-1.7b",
        name: "LFM3 1.7B Instruct",
        description: "Fast Liquid AI model with broad language coverage; quick cleanup and rewriting on modest machines.",
        license: "LFM-Open-1.0",
        params: "1.7B",
        size: 1_099_627_808,
        sha256: "3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4",
        url: "https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/resolve/cd0c74c575b5c416f3011b5b4c298077f26ca8c2/LFM3-1.7B-Q4_K_M.gguf",
        filename: "LFM3-1.7B-Q4_K_M.gguf",
        ratings: &[("en", 6), ("ru", 4)],
    },
    ModelDef {
        id: "falcon3-3b",
        name: "Falcon 3 3B (TII)",
        description: "TII Falcon3 — different architecture for diverse cleanup quality. Strong instruction following.",
        license: "Falcon-3.0",
        params: "~3B",
        size: 1_673_220_352,
        sha256: "a34e02edea04abb57fb58091beebccfae3b46c10d6f143bbfbf69bd0f19c0d41",
        url: "https://huggingface.co/bartowski/Falcon3-3B-Instruct-GGUF/resolve/1053f43c269a0b2c9d8ed304b94c2f727bb649ad/Falcon3-3B-Instruct-Q3_K_M.gguf",
        filename: "Falcon3-3B-Instruct-Q3_K_M.gguf",
        ratings: &[("en", 7), ("ru", 3)],
    },
    ModelDef {
        id: "qwen2.5-7b",
        name: "Qwen2.5 7B Instruct",
        description: "Best local quality for long rewrites and nuanced summaries; needs more RAM.",
        license: "Apache-2.0",
        params: "7B",
        size: 3_808_391_872,
        sha256: "6738a2d4f9b280c55b2a19a7ab27334a75d2cafc6ef82a11a075f4b5613eb736",
        url: "https://huggingface.co/bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/8911e8a47f92bac19d6f5c64a2e2095bd2f7d031/Qwen2.5-7B-Instruct-Q3_K_M.gguf",
        filename: "Qwen2.5-7B-Instruct-Q3_K_M.gguf",
        ratings: &[("en", 8), ("ru", 7)],
    },
    ModelDef {
        id: "t-lite-8b",
        name: "T-lite IT 1.0 (8B)",
        description: "Russian-first assistant tuned from Qwen2.5 8B; the strongest local cleanup for Russian texts.",
        license: "Apache-2.0",
        params: "8B",
        size: 3_806_592_608,
        sha256: "776150201de98a21eb5f6d647b09536e952287cbe3db2e631b797e51bde9a555",
        url: "https://huggingface.co/mradermacher/T-lite-it-1.0-GGUF/resolve/6420ffa62eac0fc2197ceba5324aeca9df985db9/T-lite-it-1.0.Q3_K_M.gguf",
        filename: "T-lite-it-1.0.Q3_K_M.gguf",
        ratings: &[("ru", 9), ("en", 6)],
    },
    ModelDef {
        id: "saiga-llama3-8b",
        name: "Saiga Llama 3 8B",
        description: "Russian chat fine-tune of Llama 3 8B; strong editing of long Russian texts.",
        license: "Llama 3 Community",
        params: "8B",
        size: 4_018_918_752,
        sha256: "1280df8d8b523a48bc458784c17fde352fd9c7644cc5fc17ec471a7d4739a6b1",
        url: "https://huggingface.co/mradermacher/saiga_llama3_8b-GGUF/resolve/db94ac865660ecb80dc854c806aafc8741078483/saiga_llama3_8b.Q3_K_M.gguf",
        filename: "saiga_llama3_8b.Q3_K_M.gguf",
        ratings: &[("ru", 8), ("en", 6)],
    },
    ModelDef {
        id: "vikhr-gemma-2b",
        name: "Vikhr Gemma 2B (RU)",
        description: "Russian-tuned Gemma 2; compact quality cleanup for Russian and English.",
        license: "Apache-2.0",
        params: "2.6B",
        size: 1_708_582_848,
        sha256: "e8ae6ac82f6c7b120cd2b5a1fd3b185bb20fc37cc517eb42b14fad75a6b963cd",
        url: "https://huggingface.co/Vikhrmodels/Vikhr-Gemma-2B-instruct-GGUF/resolve/a6692ebe86866fccec82b59ab1b32e44880f7eec/Vikhr-Gemma-2B-instruct-Q4_K_M.gguf",
        filename: "Vikhr-Gemma-2B-instruct-Q4_K_M.gguf",
        ratings: &[("ru", 7), ("en", 6)],
    },
    ModelDef {
        id: "vikhr-llama-1b",
        name: "Vikhr Llama 3.2 1B (RU)",
        description: "Russian-tuned Llama 3.2 1B; light cleanup on modest machines.",
        license: "Llama 3.2",
        params: "1B",
        size: 807_694_432,
        sha256: "a85c0ef4b6476ff5fcf2c961226234ab7008d17087c2152416e61a9b7e74b32d",
        url: "https://huggingface.co/Vikhrmodels/Vikhr-Llama-3.2-1B-instruct-GGUF/resolve/dd9d8ec10bf0eb62019b4347ad7f48687b14ab75/Vikhr-Llama-3.2-1B-Q4_K_M.gguf",
        filename: "Vikhr-Llama-3.2-1B-Q4_K_M.gguf",
        ratings: &[("ru", 7), ("en", 6)],
    },
    ModelDef {
        id: "qwen3-0.6b",
        name: "Qwen3 0.6B",
        description: "The smallest modern multilingual model; instant cleanup on any machine.",
        license: "Apache-2.0",
        params: "0.6B",
        size: 639_446_688,
        sha256: "9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031",
        url: "https://huggingface.co/Qwen/Qwen3-0.6B-GGUF/resolve/23749fefcc72300e3a2ad315e1317431b06b590a/Qwen3-0.6B-Q8_0.gguf",
        filename: "Qwen3-0.6B-Q8_0.gguf",
        ratings: &[("en", 6), ("ru", 5)],
    },
    ModelDef {
        id: "qwen2.5-0.5b",
        name: "Qwen2.5 0.5B Instruct",
        description: "Half-gigabyte assistant for quick punctuation and filler fixes.",
        license: "Apache-2.0",
        params: "0.5B",
        size: 491_400_032,
        sha256: "74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db",
        url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q4_k_m.gguf",
        filename: "qwen2.5-0.5b-instruct-q4_k_m.gguf",
        ratings: &[("en", 5), ("ru", 4)],
    },
    ModelDef {
        id: "falcon-h1-0.5b",
        name: "Falcon-H1 0.5B Instruct",
        description: "Hybrid Mamba-attention model: very light, fast and multilingual.",
        license: "Falcon H1",
        params: "0.5B",
        size: 314_806_560,
        sha256: "138a37a94b9e313af4e22d4af46b8119b76a31afdd61cabbeae7010ae45d2ac6",
        url: "https://huggingface.co/tiiuae/Falcon-H1-0.5B-Instruct-GGUF/resolve/9bf0c2d4391cf4850aa62bfee1d8fe71afba8be2/Falcon-H1-0.5B-Instruct-Q4_K_M.gguf",
        filename: "Falcon-H1-0.5B-Instruct-Q4_K_M.gguf",
        ratings: &[("en", 5), ("ru", 3)],
    },
    ModelDef {
        id: "eurllm-1.7b",
        name: "EuroLLM 1.7B Instruct",
        description: "Multilingual European model with solid Russian support.",
        license: "Apache-2.0",
        params: "1.7B",
        size: 1_045_157_088,
        sha256: "1cade17f491ea46a686dbee51fbd52442e0f001f102380c3b9d66b4a77f84093",
        url: "https://huggingface.co/mradermacher/EuroLLM-1.7B-Instruct-GGUF/resolve/2951f08f66429c934c8b01a94347161362430808/EuroLLM-1.7B-Instruct.Q4_K_M.gguf",
        filename: "EuroLLM-1.7B-Instruct.Q4_K_M.gguf",
        ratings: &[("ru", 6), ("en", 5)],
    },
    ModelDef {
        id: "vikhr-qwen-1.5b",
        name: "Vikhr Qwen 2.5 1.5B (RU)",
        description: "Russian-tuned Qwen 2.5 1.5B; the best Russian quality under 1 GB.",
        license: "Apache-2.0",
        params: "1.5B",
        size: 985_700_992,
        sha256: "d82b16244a33dbbde4742e38e42b2b3d74dd883f4b8ff4ae53eca29aabf60662",
        url: "https://huggingface.co/Vikhrmodels/Vikhr-Qwen-2.5-1.5B-Instruct-GGUF/resolve/f3d0a36f09a910b9f50ae1bf388d147aca0b75d4/Vikhr-Qwen-2.5-1.5b-Instruct-Q4_K_M.gguf",
        filename: "Vikhr-Qwen-2.5-1.5b-Instruct-Q4_K_M.gguf",
        ratings: &[("ru", 7), ("en", 6)],
    },
    ModelDef {
        id: "falcon3-1b",
        name: "Falcon3 1B Instruct",
        description: "English-first lightweight assistant with strong instruction following.",
        license: "Falcon3",
        params: "1B",
        size: 1_057_044_608,
        sha256: "54a4d303f5fb238db640433a61a600e308bfbb40cca2d7b451092e247df46616",
        url: "https://huggingface.co/tiiuae/Falcon3-1B-Instruct-GGUF/resolve/fc404df7cfbd32eaefbcbeb2079aba684e894d39/Falcon3-1B-Instruct-q4_k_m.gguf",
        filename: "Falcon3-1B-Instruct-q4_k_m.gguf",
        ratings: &[("en", 6), ("ru", 3)],
    },
    ModelDef {
        id: "smollm2-1.7b",
        name: "SmolLM2 1.7B Instruct",
        description: "Compact English editor with good rewriting quality per gigabyte.",
        license: "Apache-2.0",
        params: "1.7B",
        size: 1_055_609_536,
        sha256: "decd2598bc2c8ed08c19adc3c8fdd461ee19ed5708679d1c54ef54a5a30d4f33",
        url: "https://huggingface.co/HuggingFaceTB/SmolLM2-1.7B-Instruct-GGUF/resolve/2d4a76a30b4af41ecd395c35725ac11688d4cfe4/smollm2-1.7b-instruct-q4_k_m.gguf",
        filename: "smollm2-1.7b-instruct-q4_k_m.gguf",
        ratings: &[("en", 7), ("ru", 3)],
    },
    ModelDef {
        id: "smollm2-360m",
        name: "SmolLM2 360M Instruct",
        description: "The lightest English editor here: a quarter of a gigabyte, instant on any CPU.",
        license: "Apache-2.0",
        params: "0.36B",
        size: 270_590_880,
        sha256: "2fa3f013dcdd7b99f9b237717fa0b12d75bbb89984cc1274be1471a465bac9c2",
        url: "https://huggingface.co/bartowski/SmolLM2-360M-Instruct-GGUF/resolve/7be6f65f1db715fe5dc5a4634c0d459b4eed42ec/SmolLM2-360M-Instruct-Q4_K_M.gguf",
        filename: "SmolLM2-360M-Instruct-Q4_K_M.gguf",
        ratings: &[("en", 5), ("ru", 2)],
    },
    ModelDef {
        id: "lfm2-350m",
        name: "LFM2 350M",
        description: "Tiny multilingual Liquid model; the lowest memory footprint of the catalog.",
        license: "LFM Open",
        params: "0.35B",
        size: 254_958_528,
        sha256: "78ed4f5583424adfb1bad52332ea19f18307f87188defb4c222ab7ed329c3cc6",
        url: "https://huggingface.co/LiquidAI/LFM2-350M-GGUF/resolve/8fdc9d526b7ed346b19257551b05816c7912ecc2/LFM2-350M-Q4_K_M-hip-optimized.gguf",
        filename: "LFM2-350M-Q4_K_M-hip-optimized.gguf",
        ratings: &[("en", 4), ("ru", 2)],
    },
    ModelDef {
        id: "hy-mt3-1.8b",
        name: "Hy-MT3 1.8B (translation)",
        description: "Tencent Hunyuan translation model for 102 languages; strong Russian and English. Used only for translation.",
        license: "Apache-2.0",
        params: "1.8B",
        size: 1_348_432_160,
        sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
        url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
        filename: "Hy-MT3-1.8B-Q4_K_M.gguf",
        ratings: &[],
    },
    ModelDef {
        id: "index-translate-2b",
        name: "Index-Translate 2B (translation)",
        description: "Baidu Index translation model for 150 languages with terminology and style control. Used only for translation.",
        license: "Apache-2.0",
        params: "2B",
        size: 1_312_164_352,
        sha256: "044b313d29342bd3b2c77cbb64023ca0d209bd9b3247763f9d162767ef2d746a",
        url: "https://huggingface.co/IndexTeam/Index-Translate-2B-GGUF/resolve/3a0eca6ce931d88d00614d427ab3ed8ff0743902/Index-Translate-2B.Q4_K_M.gguf",
        filename: "Index-Translate-2B.Q4_K_M.gguf",
        ratings: &[],
    },
    ModelDef {
        id: "minitranslator-2b",
        name: "MiniTranslator 2B (translation)",
        description: "Compact 22-language translator on MiniCPM5, including Russian, English and Ukrainian. Used only for translation.",
        license: "Apache-2.0",
        params: "2B",
        size: 1_561_318_176,
        sha256: "e7ebfd5120803c59163ed0cb44725c1e43e97be8434b031474c36ef32a867114",
        url: "https://huggingface.co/Caldalis/MiniTranslator-2B-GGUF/resolve/9651d6ea24e6f26fea451a893510f3cd346c96fd/MiniTranslator-2B-Q4_K_M.gguf",
        filename: "MiniTranslator-2B-Q4_K_M.gguf",
        ratings: &[],
    },
];

/// Translation-only local models (#748): the picker shows them only for
/// translation and they are never auto-selected for polishing.
pub(crate) const TRANSLATOR_MODEL_IDS: &[&str] =
    &["hy-mt3-1.8b", "index-translate-2b", "minitranslator-2b"];

pub(crate) fn is_translator_model(id: &str) -> bool {
    TRANSLATOR_MODEL_IDS.contains(&id)
}

/// GPU layers for the built-in llama.cpp server: `-ngl 99` puts every
/// layer on the GPU, 0 keeps the server on the CPU. "auto" offloads when a
/// usable GPU driver is present.
fn server_ngl(backend: Option<&str>, gpu_available: bool) -> i32 {
    match backend {
        Some("cpu") => 0,
        Some("vulkan") | Some("cuda") => 99,
        _ if gpu_available => 99,
        _ => 0,
    }
}

/// Rough memory a running model needs at a 4k context: the weights on
/// disk plus llama.cpp's context and compute buffers. An estimate for the
/// UI, not a guarantee.
fn ram_estimate(size: u64) -> u64 {
    size + 600 * 1024 * 1024
}

/// The smallest installed curated model, so the polish quick-switch can
/// work on first enable. None when nothing is installed.
pub(crate) fn smallest_installed_model() -> Option<String> {
    let root = root().ok()?;
    let mut installed: Vec<(&ModelDef, u64)> = MODELS
        .iter()
        .filter(|def| !is_translator_model(def.id) && model_path(&root, def).is_file())
        .map(|def| (def, def.size))
        .collect();
    installed.sort_by_key(|(_, size)| *size);
    installed.first().map(|(def, _)| def.id.to_string())
}

#[cfg(test)]
mod slm_catalog_tests {
    use super::{ram_estimate, MODELS};

    #[test]
    fn every_model_is_rated_for_ru_and_en() {
        for def in MODELS {
            if super::is_translator_model(def.id) {
                assert!(def.ratings.is_empty(), "{} is translate-only", def.id);
                continue;
            }
            for lang in ["ru", "en"] {
                let score = def
                    .ratings
                    .iter()
                    .find(|(l, _)| *l == lang)
                    .map(|(_, v)| *v)
                    .unwrap_or(0);
                assert!((1..=10).contains(&score), "{} missing {}", def.id, lang);
            }
        }
    }

    #[test]
    fn translation_models_offer_only_translation() {
        for id in super::TRANSLATOR_MODEL_IDS {
            let def = super::model(id).expect("translator entry");
            assert_eq!(def.use_cases(), &["translate"], "{id}");
            assert!(def.ratings.is_empty(), "{id}");
        }
        assert!(super::model("lfm3-1.7b")
            .unwrap()
            .use_cases()
            .contains(&"polish"));
    }

    #[test]
    fn the_ngl_policy_follows_the_compute_settings() {
        use super::server_ngl;
        // Explicit choices win.
        assert_eq!(server_ngl(Some("vulkan"), false), 99);
        assert_eq!(server_ngl(Some("cuda"), false), 99);
        assert_eq!(server_ngl(Some("cpu"), true), 0);
        // Auto offloads only when a GPU driver is present.
        assert_eq!(server_ngl(Some("auto"), true), 99);
        assert_eq!(server_ngl(Some("auto"), false), 0);
        assert_eq!(server_ngl(None, false), 0);
    }

    #[test]
    fn the_ram_estimate_covers_the_weights_plus_context() {
        for def in MODELS {
            assert!(ram_estimate(def.size) > def.size);
            assert!(ram_estimate(def.size) < def.size + 1024 * 1024 * 1024);
        }
    }
}

impl ModelDef {
    /// Curated categories for the AI-processing model picker. Every LLM can
    /// polish; a larger model rated well in both Russian and English can also
    /// translate and produce a bilingual answer.
    pub fn use_cases(&self) -> &'static [&'static str] {
        if is_translator_model(self.id) {
            return &["translate"];
        }
        let strong = self.size >= 1_000_000_000
            && self.ratings.iter().filter(|(_, score)| *score >= 6).count() >= 2;
        if strong {
            &["polish", "translate", "bilingual"]
        } else {
            &["polish"]
        }
    }
}

fn model(id: &str) -> Option<&'static ModelDef> {
    MODELS.iter().find(|m| m.id == id)
}

struct LlmChild {
    attempt: u64,
    child: Child,
}

/// Live endpoint + bearer key of the built-in llama.cpp server. Read by
/// the built-in post-processing provider (llm.rs); cleared by clear_state.
pub(crate) static LIVE_SERVER: std::sync::Mutex<Option<(String, String)>> =
    std::sync::Mutex::new(None);

/// True when settings point at the currently running built-in server.
pub(crate) fn is_live_endpoint(settings: &crate::settings::Settings) -> bool {
    let Some((endpoint, _)) = live_server() else {
        return false;
    };
    settings.postprocess_provider.as_deref() == Some("custom")
        && settings.postprocess_url.as_deref() == Some(endpoint.as_str())
}

pub(crate) fn set_live_server(v: Option<(String, String)>) {
    if let Ok(mut g) = LIVE_SERVER.lock() {
        *g = v;
    }
}

pub(crate) fn live_server() -> Option<(String, String)> {
    LIVE_SERVER.lock().ok().and_then(|g| g.clone())
}

/// Start the built-in cleanup server on demand (tray actions). Returns
/// Ok when the configured provider does not use the local server.
pub(crate) fn ensure_started(app: &tauri::AppHandle) -> Result<(), String> {
    if live_server().is_some() {
        return Ok(());
    }
    let s = crate::settings::load(app);
    if s.postprocess_provider.as_deref() != Some("voicedeck-local") {
        return Ok(());
    }
    let Some(id) = s.local_llm_model.clone() else {
        return Err("Локальная модель очистки не выбрана в Студии".into());
    };
    start_blocking(app, &id).map(|_| ())
}

#[derive(Default)]
pub struct LocalLlmManager {
    child: Mutex<Option<LlmChild>>,
    /// Serializes process ownership: a stale readiness loop must never stop a
    /// child that belongs to a newer start attempt.
    attempt: AtomicU64,
    endpoint: Mutex<String>,
    /// Bearer token of the running loopback server, stored in the OS
    /// credential store for the "custom" provider while it runs.
    api_key: Mutex<Option<String>>,
    active_model: Mutex<Option<String>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    progress: Mutex<HashMap<String, u64>>,
    warmup: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Serialize, Clone)]
pub struct LocalLlmModelStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub license: String,
    pub params: String,
    pub size_bytes: u64,
    /// Estimated memory while the model runs (weights + context overhead).
    pub ram_bytes: u64,
    pub ratings: Vec<(String, u8)>,
    pub use_cases: Vec<String>,
    pub installed: bool,
    pub downloading: bool,
    pub downloaded_bytes: u64,
}

#[derive(Serialize, Clone)]
pub struct LocalLlmStatus {
    pub supported: bool,
    pub runtime_version: String,
    pub runtime_installed: bool,
    pub running: bool,
    pub endpoint: String,
    pub active_model: Option<String>,
    pub models: Vec<LocalLlmModelStatus>,
}

/// Root of the local LLM data (`runtime/llm`). Also resolved by `doctor`,
/// which runs before Tauri and has no app handle.
pub(crate) fn root() -> Result<PathBuf, String> {
    crate::paths::runtime_dir()
        .map(|p| p.join("llm"))
        .ok_or_else(|| "platform data directory is not available".to_string())
}

/// The llama.cpp runtime directory inside `root`.
pub(crate) fn runtime_dir(root: &Path) -> PathBuf {
    root.join("runtime")
}

fn models_dir(root: &Path) -> PathBuf {
    root.join("models")
}

fn find_file(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(root).ok()?;
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.file_name().and_then(|n| n.to_str()) == Some(name) {
            return Some(path);
        }
        if path.is_dir() {
            dirs.push(path);
        }
    }
    for dir in dirs {
        if let Some(found) = find_file(&dir, name, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn server_path(root: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let name = "llama-server.exe";
    #[cfg(not(windows))]
    let name = "llama-server";
    find_file(&runtime_dir(root), name, 4)
}

fn server_in(dir: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let name = "llama-server.exe";
    #[cfg(not(windows))]
    let name = "llama-server";
    find_file(dir, name, 4)
}

/// A runtime is usable only when the executable, its DLLs and the pinned
/// version marker are all present. A half-extracted directory is repaired by
/// reinstalling instead of being accepted because `llama-server` exists.
fn runtime_ready(root: &Path) -> bool {
    runtime_ready_dir(&runtime_dir(root))
}

/// The runtime is usable only when it is present *and* passes verification
/// (server hash, file manifest, no extra files). A directory that exists but
/// fails verification must be reinstalled, not accepted (#695).
fn runtime_usable(root: &Path) -> bool {
    runtime_ready(root) && verify_runtime_dir(&runtime_dir(root)).is_ok()
}

fn runtime_ready_dir(dest: &Path) -> bool {
    let Some(server) = server_in(dest) else {
        return false;
    };
    if !server.is_file() {
        return false;
    }
    let marker = dest.join(RUNTIME_MARKER);
    let marker_ok = std::fs::read_to_string(marker)
        .map(|body| body.contains(RUNTIME_TAG))
        .unwrap_or(false);
    if !marker_ok {
        return false;
    }
    #[cfg(windows)]
    {
        let dir = server.parent().unwrap_or(dest);
        let dlls = ["ggml.dll", "ggml-base.dll"];
        if !dlls.iter().all(|name| dir.join(name).is_file()) {
            return false;
        }
    }
    true
}

/// Hash cache keyed by the file path and its (size, mtime) so repeated
/// starts do not re-hash large runtime files unless one changed (audit L4).
type RuntimeHashCache = std::collections::HashMap<PathBuf, (u64, u128, String)>;

static RUNTIME_HASH_CACHE: Mutex<Option<RuntimeHashCache>> = Mutex::new(None);

/// SHA-256 of one runtime file, cached while its path, size and mtime stay
/// the same.
fn cached_file_hash(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    if let Ok(cache) = RUNTIME_HASH_CACHE.lock() {
        if let Some((len, mt, hash)) = cache.as_ref().and_then(|c| c.get(path)) {
            if *len == meta.len() && *mt == mtime {
                return Ok(hash.clone());
            }
        }
    }
    let hash = sha256_file(path)?;
    if let Ok(mut cache) = RUNTIME_HASH_CACHE.lock() {
        cache
            .get_or_insert_with(Default::default)
            .insert(path.to_path_buf(), (meta.len(), mtime, hash.clone()));
    }
    Ok(hash)
}

/// Relative paths recorded in a runtime manifest use `/` separators on every
/// platform. Convert them back before joining them to a local directory.
fn manifest_rel_to_path(rel: &str) -> PathBuf {
    PathBuf::from(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

fn relative_manifest_path(root: &Path, path: &Path) -> Result<String, String> {
    Ok(path
        .strip_prefix(root)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .replace('\\', "/"))
}

/// Hash every file of a runtime directory (relative path -> sha256), skipping
/// the version marker itself. Symlinks are recorded as their relative target
/// and checked separately, so a manifest never silently follows a link out of
/// the runtime directory. One manifest covers the server and every library it
/// loads.
fn runtime_file_manifest(dir: &Path) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let canonical_root =
        std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    fn walk(
        root: &Path,
        canonical_root: &Path,
        dir: &Path,
        out: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                let target = std::fs::read_link(&path).map_err(|e| e.to_string())?;
                validate_relative_path(&target)?;
                let resolved = std::fs::canonicalize(&path)
                    .map_err(|e| format!("invalid runtime symlink {}: {e}", path.display()))?;
                if !resolved.starts_with(canonical_root) || !resolved.is_file() {
                    return Err(format!(
                        "runtime symlink escapes its directory or is not a file: {}",
                        path.display()
                    ));
                }
                let rel = relative_manifest_path(root, &path)?;
                out.insert(
                    rel,
                    serde_json::json!({
                        "symlink": target.to_string_lossy().replace('\\', "/")
                    }),
                );
            } else if file_type.is_dir() {
                walk(root, canonical_root, &path, out)?;
            } else if file_type.is_file() {
                if path.file_name().and_then(|n| n.to_str()) == Some(RUNTIME_MARKER) {
                    continue;
                }
                let rel = relative_manifest_path(root, &path)?;
                out.insert(rel, serde_json::Value::String(cached_file_hash(&path)?));
            } else {
                return Err(format!(
                    "special file in runtime directory is not allowed: {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }
    let mut out = serde_json::Map::new();
    walk(dir, &canonical_root, dir, &mut out)?;
    Ok(out)
}

/// Compare every file recorded at install time with the file on disk.
fn verify_runtime_files(
    dir: &Path,
    files: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    let canonical_root = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    for (rel, want) in files {
        let path = dir.join(manifest_rel_to_path(rel));
        if let Some(link) = want.as_object() {
            let Some(target) = link.get("symlink").and_then(|v| v.as_str()) else {
                return Err(format!(
                    "local LLM runtime was modified ({rel} has an invalid manifest entry); reinstall it in Components"
                ));
            };
            let meta = std::fs::symlink_metadata(&path).map_err(|_| {
                format!(
                    "local LLM runtime was modified ({rel} is missing); reinstall it in Components"
                )
            })?;
            if !meta.file_type().is_symlink() {
                return Err(format!(
                    "local LLM runtime was modified ({rel} is no longer a symlink); reinstall it in Components"
                ));
            }
            let got = std::fs::read_link(&path).map_err(|_| {
                format!("local LLM runtime was modified ({rel} link is unreadable); reinstall it in Components")
            })?;
            if got != manifest_rel_to_path(target) {
                return Err(format!(
                    "local LLM runtime was modified ({rel} symlink target changed); reinstall it in Components"
                ));
            }
            let resolved = std::fs::canonicalize(&path).map_err(|_| {
                format!("local LLM runtime was modified ({rel} symlink is broken); reinstall it in Components")
            })?;
            if !resolved.starts_with(&canonical_root) || !resolved.is_file() {
                return Err(format!(
                    "local LLM runtime was modified ({rel} symlink escapes its directory); reinstall it in Components"
                ));
            }
            continue;
        }
        let Some(want) = want.as_str() else {
            continue;
        };
        let meta = std::fs::symlink_metadata(&path).map_err(|_| {
            format!("local LLM runtime was modified ({rel} is missing); reinstall it in Components")
        })?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!(
                "local LLM runtime was modified ({rel} is not a regular file); reinstall it in Components"
            ));
        }
        let got = cached_file_hash(&path).map_err(|_| {
            format!("local LLM runtime was modified ({rel} is missing); reinstall it in Components")
        })?;
        if !got.eq_ignore_ascii_case(want) {
            return Err(format!(
                "local LLM runtime was modified ({rel} hash mismatch); reinstall it in Components"
            ));
        }
    }
    // Reject extra files too: a dropped DLL/plugin next to the verified
    // runtime could otherwise be loaded even though every listed hash matches.
    let current = runtime_file_manifest(dir)?;
    let extra: Vec<&String> = current
        .keys()
        .filter(|rel| rel.as_str() != RUNTIME_MARKER && !files.contains_key(*rel))
        .collect();
    if !extra.is_empty() {
        let names = extra
            .iter()
            .map(|name| name.as_str())
            .take(5)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "local LLM runtime contains unexpected file(s): {names}; reinstall it in Components"
        ));
    }
    Ok(())
}

/// Verify the installed llama-server binary against the hash and file
/// manifest recorded at install time. Never fall back to TOFU: a missing or
/// damaged marker must be treated as untrusted and repaired by reinstalling.
fn verify_runtime_dir(dest: &Path) -> Result<(), String> {
    let server = server_in(dest).ok_or_else(|| "local LLM runtime is not installed".to_string())?;
    let hash = cached_file_hash(&server)?;
    let marker_path = dest.join(RUNTIME_MARKER);
    let marker: serde_json::Value = std::fs::read_to_string(&marker_path)
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
        .ok_or_else(|| {
            "local LLM runtime marker is missing or invalid; reinstall it in Components".to_string()
        })?;
    if marker.get("version").and_then(|v| v.as_str()) != Some(RUNTIME_TAG) {
        return Err(
            "local LLM runtime version marker is invalid; reinstall it in Components".into(),
        );
    }
    let want = marker
        .get("server_sha256")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            "local LLM runtime marker has no server hash; reinstall it in Components".to_string()
        })?;
    if !want.eq_ignore_ascii_case(&hash) {
        return Err(
            "local LLM runtime was modified (server hash mismatch); reinstall it in Components"
                .into(),
        );
    }
    // A marker without the file manifest cannot vouch for the files next to
    // it: deleting the manifest from runtime.json used to trigger a one-time
    // trust-on-first-use heal (#695), which let a replaced file through
    // (#621). The marker is now mandatory in full; the runtime is reinstalled
    // from the pinned archive instead.
    let files = marker
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or_else(|| {
            "local LLM runtime marker has no file manifest; reinstall it in Components".to_string()
        })?;
    verify_runtime_files(dest, files)?;
    Ok(())
}

fn verify_runtime_server(root: &Path) -> Result<(), String> {
    verify_runtime_dir(&runtime_dir(root))
}

fn unique_sibling(dest: &Path, prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{prefix}-{}-{nanos}", std::process::id()))
}

/// True when the built-in local server can serve the selected model: the
/// runtime and the GGUF file are both installed. The server itself is
/// started lazily by the capture warm-up.
pub(crate) fn ready_for(settings: &crate::settings::Settings) -> bool {
    let Some(id) = settings.local_llm_model.as_deref() else {
        return false;
    };
    let Some(def) = model(id) else {
        return false;
    };
    let Ok(root) = root() else {
        return false;
    };
    runtime_ready(&root) && model_path(&root, def).is_file()
}

fn model_path(root: &Path, def: &ModelDef) -> PathBuf {
    models_dir(root).join(def.filename)
}

fn set_progress(app: &tauri::AppHandle, id: &str, done: u64, total: u64) {
    let mgr = app.state::<LocalLlmManager>();
    if let Ok(mut p) = mgr.progress.lock() {
        p.insert(id.to_string(), done);
    }
    let _ = app.emit(
        "local-llm-progress",
        serde_json::json!({"id": id, "downloaded": done, "total": total}),
    );
}

fn download(
    app: &tauri::AppHandle,
    id: &str,
    url: &str,
    dest: &Path,
    size: u64,
    sha256: &str,
    cancel: &AtomicBool,
    total: u64,
) -> Result<(), String> {
    let partial = dest.with_extension("partial");
    let backup = dest.with_extension("old");
    // A crash between the backup rename and the verified rename leaves the
    // only working copy in .old; restore it before considering a download.
    if !dest.is_file() && backup.is_file() {
        let _ = std::fs::rename(&backup, dest);
    }
    if dest.is_file() {
        if let Ok(meta) = std::fs::metadata(dest) {
            if meta.len() == size {
                if let Ok(hash) = sha256_file(dest) {
                    if hash == sha256 {
                        let _ = std::fs::remove_file(&partial);
                        let _ = std::fs::remove_file(&backup);
                        set_progress(app, id, total, total);
                        return Ok(());
                    }
                }
            }
        }
    }
    // Keep the previous file until the new one is verified, so a failed or
    // corrupt download cannot leave the app without a working model.
    let had_dest = dest.is_file();
    if had_dest {
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(dest, &backup).map_err(|e| format!("backup {id}: {e}"))?;
    }
    match download_into(app, id, url, dest, size, sha256, cancel, total) {
        Ok(()) => {
            if had_dest {
                let _ = std::fs::remove_file(&backup);
            }
            Ok(())
        }
        Err(e) => {
            if had_dest && !dest.is_file() {
                let _ = std::fs::rename(&backup, dest);
            }
            Err(e)
        }
    }
}

/// A partial at or beyond the expected size is stale; a shorter one resumes.
fn resume_start(partial_len: u64, size: u64) -> u64 {
    if partial_len >= size {
        0
    } else {
        partial_len
    }
}

/// A server that ignores the Range header answers 200; start over then.
fn effective_start(requested: u64, status: u16) -> u64 {
    if requested > 0 && status == 200 {
        0
    } else {
        requested
    }
}

fn download_into(
    app: &tauri::AppHandle,
    id: &str,
    url: &str,
    dest: &Path,
    size: u64,
    sha256: &str,
    cancel: &AtomicBool,
    total: u64,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    let partial = dest.with_extension("partial");
    let partial_len = if partial.exists() {
        std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };
    let mut start = resume_start(partial_len, size);
    if start == 0 && partial_len > 0 {
        let _ = std::fs::remove_file(&partial);
    }
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build(),
    );
    let download_settings = crate::settings::load(app);
    let target_url = crate::settings::hf_url(&download_settings, url);
    let mut throttle = crate::download_throttle::Throttle::from_settings(&download_settings);
    // A resume only appends when the server confirms the offset and the
    // pinned total; a 416 or a shifted Content-Range restarts the file from
    // zero once (#733).
    let mut restarted = false;
    let resp = loop {
        let (resp, _) = crate::egress::request_with_safe_redirects(
            &agent,
            &target_url,
            crate::egress::Mode::ModelDownload,
            false,
            Some(start),
        )
        .map_err(|e| format!("download {id}: {e}"))?;
        let status = resp.status().as_u16();
        if status == 416 {
            if start > 0 && !restarted {
                log::warn!("download {id}: 416 for offset {start}; restarting from zero");
                let _ = std::fs::remove_file(&partial);
                start = 0;
                restarted = true;
                continue;
            }
            return Err(format!("{id}: HTTP {status}"));
        }
        if status != 200 && status != 206 {
            return Err(format!("{id}: HTTP {status}"));
        }
        if start > 0 && status == 206 {
            let header = resp
                .headers()
                .get("content-range")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("");
            if !crate::runtime_packages::content_range_matches(header, start, size) {
                if !restarted {
                    log::warn!(
                        "download {id}: unexpected Content-Range '{header}' for offset {start}; restarting"
                    );
                    let _ = std::fs::remove_file(&partial);
                    start = 0;
                    restarted = true;
                    continue;
                }
                return Err(format!("{id}: unexpected Content-Range '{header}'"));
            }
        }
        start = effective_start(start, status);
        break resp;
    };
    use std::io::Read as _;
    let mut reader = resp.into_body().into_reader();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(start == 0)
        .open(&partial)
        .map_err(|e| format!("open partial: {e}"))?;
    use std::io::{Seek, Write};
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start))
            .map_err(|e| format!("seek: {e}"))?;
    }
    set_progress(app, id, start.min(total), total);
    let mut buf = [0u8; 128 * 1024];
    let mut written = start;
    let mut next = written.saturating_add(2_000_000);
    loop {
        if cancel.load(Ordering::Relaxed) {
            // Keep the partial: the next attempt resumes from here.
            return Err("cancelled".into());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("write: {e}"))?;
        written += n as u64;
        if written > size.saturating_add(1024 * 1024) {
            let _ = std::fs::remove_file(&partial);
            return Err(format!("{id}: download exceeds the expected size"));
        }
        if let Some(limit) = throttle.as_mut() {
            limit.throttle(n as u64);
        }
        if written >= next {
            next = written.saturating_add(2_000_000);
            set_progress(app, id, written.min(total), total);
        }
    }
    drop(file);
    if written < size {
        // Incomplete: keep the partial for the next attempt.
        return Err(format!("{id}: downloaded {written} of {size} bytes"));
    }
    let hash = sha256_file(&partial)?;
    if hash != sha256 {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("{id}: sha256 mismatch"));
    }
    std::fs::rename(&partial, dest).map_err(|e| format!("finalize: {e}"))?;
    set_progress(app, id, total, total);
    Ok(())
}

/// Validate one archive member path before creating any directory or file.
fn validate_relative_path(rel: &Path) -> Result<(), String> {
    if rel.as_os_str().is_empty() {
        return Err("archive entry has an empty path".into());
    }
    for component in rel.components() {
        match component {
            std::path::Component::Normal(_) | std::path::Component::CurDir => {}
            _ => {
                return Err(format!(
                    "unsafe path in archive (traversal or absolute path): {}",
                    rel.display()
                ));
            }
        }
    }
    Ok(())
}

/// Validate the extracted tree. Regular files and directories are allowed;
/// symlinks are allowed only when their canonical target is a regular file
/// inside the same tree. Anything else (escaping links, link cycles, special
/// files) rejects the whole archive.
fn ensure_safe_tree(root: &Path) -> Result<(), String> {
    let canonical_root = std::fs::canonicalize(root).map_err(|e| format!("canonical root: {e}"))?;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("read dir: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("read entry: {e}"))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("stat: {e}"))?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                let resolved = std::fs::canonicalize(&path)
                    .map_err(|e| format!("invalid symlink in archive {}: {e}", path.display()))?;
                if !resolved.starts_with(&canonical_root) || !resolved.is_file() {
                    return Err(format!(
                        "symlink in archive escapes the runtime directory: {}",
                        path.display()
                    ));
                }
            } else if file_type.is_dir() {
                stack.push(path);
            } else if !file_type.is_file() {
                return Err(format!(
                    "special file in archive is not allowed: {}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

fn create_archive_file(out: &Path, archive_path: &str) -> Result<File, String> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        if let Ok(meta) = std::fs::symlink_metadata(parent) {
            if meta.file_type().is_symlink() {
                return Err(format!("symlink parent in archive: {}", archive_path));
            }
        }
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
        .map_err(|e| format!("create {}: {e}", out.display()))
}

#[cfg(unix)]
fn set_entry_mode(path: &Path, mode: Option<u32>) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(mode) = mode {
        let mut permissions = std::fs::metadata(path)
            .map_err(|e| format!("stat {}: {e}", path.display()))?
            .permissions();
        // Never preserve setuid/setgid/sticky bits from extracted archives.
        permissions.set_mode(mode & 0o777);
        std::fs::set_permissions(path, permissions)
            .map_err(|e| format!("chmod {}: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_entry_mode(_path: &Path, _mode: Option<u32>) -> Result<(), String> {
    Ok(())
}

fn extract_zip_archive(file: File, dest: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("zip: {e}"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let raw_name = entry
            .name()
            .map_err(|e| format!("zip name: {e}"))?
            .to_string();
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("unsafe path in zip archive: {raw_name}"))?;
        validate_relative_path(&rel)?;
        let mode = entry.unix_mode();
        if let Some(mode) = mode {
            let kind = mode & 0o170000;
            if kind == 0o120000 {
                return Err(format!("symlink in zip archive is not allowed: {raw_name}"));
            }
            if kind != 0 && kind != 0o100000 && kind != 0o040000 {
                return Err(format!(
                    "special file in zip archive is not allowed: {raw_name}"
                ));
            }
        }
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| format!("mkdir: {e}"))?;
            continue;
        }
        let mut f = create_archive_file(&out, &raw_name)?;
        std::io::copy(&mut entry, &mut f).map_err(|e| format!("extract {raw_name}: {e}"))?;
        set_entry_mode(&out, mode)?;
    }
    ensure_safe_tree(dest)
}

fn extract_tar_archive(file: File, dest: &Path) -> Result<(), String> {
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    // Symlinks are created only after all regular files, so an archive cannot
    // route a later write through a link. The official llama.cpp Linux
    // archive ships relative library aliases such as libllama.so -> libllama.so.1.
    let mut symlinks: Vec<(PathBuf, PathBuf, String)> = Vec::new();
    for entry in archive.entries().map_err(|e| format!("tar: {e}"))? {
        let mut entry = entry.map_err(|e| format!("tar entry: {e}"))?;
        let entry_type = entry.header().entry_type();
        let path = entry
            .path()
            .map_err(|e| format!("tar path: {e}"))?
            .into_owned();
        let raw_name = path.display().to_string();
        if entry_type.is_symlink() {
            validate_relative_path(&path)?;
            let target = entry
                .link_name()
                .map_err(|e| format!("tar link name: {e}"))?
                .ok_or_else(|| format!("tar symlink without target: {raw_name}"))?
                .into_owned();
            validate_relative_path(&target)?;
            symlinks.push((path, target, raw_name));
            continue;
        }
        if !(entry_type.is_file() || entry_type.is_dir()) {
            return Err(format!(
                "unsupported tar entry type (hardlink/special) rejected: {raw_name}"
            ));
        }
        validate_relative_path(&path)?;
        let out = dest.join(&path);
        if entry_type.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| format!("mkdir: {e}"))?;
            continue;
        }
        let mode = entry.header().mode().ok();
        let mut f = create_archive_file(&out, &raw_name)?;
        std::io::copy(&mut entry, &mut f).map_err(|e| format!("extract {raw_name}: {e}"))?;
        drop(f);
        set_entry_mode(&out, mode)?;
    }
    #[cfg(unix)]
    for (rel, target, raw_name) in symlinks {
        let out = dest.join(&rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
            if std::fs::symlink_metadata(parent)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                return Err(format!("symlink parent in archive: {raw_name}"));
            }
        }
        std::os::unix::fs::symlink(&target, &out)
            .map_err(|e| format!("create symlink {raw_name}: {e}"))?;
    }
    #[cfg(not(unix))]
    if !symlinks.is_empty() {
        return Err("symlink in tar archive is not allowed on this platform".into());
    }
    let _ = symlinks;
    ensure_safe_tree(dest)
}

/// Extract an archive into a fresh staging directory. Every member path is
/// validated before writing; links/special files and traversal are rejected,
/// and a failed extraction removes all partially written files.
fn extract_runtime(archive: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("runtime dir: {e}"))?;
    let result = (|| -> Result<(), String> {
        let file = File::open(archive).map_err(|e| format!("open archive: {e}"))?;
        let name = archive
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.ends_with(".zip") {
            extract_zip_archive(file, dest)
        } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
            extract_tar_archive(file, dest)
        } else {
            Err(format!(
                "unsupported runtime archive type: {}",
                archive.display()
            ))
        }
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(dest);
        return Err(error);
    }
    Ok(())
}

fn install_runtime_blocking(app: &tauri::AppHandle) -> Result<(), String> {
    let asset =
        runtime_asset().ok_or_else(|| "local LLM runtime is not supported here".to_string())?;
    let root = root()?;
    let dest = runtime_dir(&root);
    if runtime_usable(&root) {
        return Ok(());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mgr = app.state::<LocalLlmManager>();
        let mut c = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
        if c.contains_key("runtime") {
            return Err("runtime download already running".into());
        }
        c.insert("runtime".into(), Arc::clone(&cancel));
    }
    let result = (|| {
        let archive = root.join(asset.archive);
        download(
            app,
            "runtime",
            asset.url,
            &archive,
            asset.size,
            asset.sha256,
            &cancel,
            asset.size,
        )?;
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        // Extract into a staging directory and publish it only after the
        // executable, DLLs and marker all validate. An interrupted install
        // leaves the previous runtime intact instead of a half-written one.
        let staging = unique_sibling(&dest, "llama-extract");
        let _ = std::fs::remove_dir_all(&staging);
        extract_runtime(&archive, &staging)?;
        if cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err("cancelled".into());
        }
        let server = server_in(&staging)
            .ok_or_else(|| "llama runtime archive has no server binary".to_string())?;
        // Record the server and every DLL it loads, so a later replacement of
        // any runtime file is rejected at start, not just a missing file.
        let files = runtime_file_manifest(&staging)?;
        let server_rel = server
            .strip_prefix(&staging)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let server_sha256 = match files
            .get(&server_rel)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(hash) => hash.to_string(),
            None => sha256_file(&server)?,
        };
        let marker = staging.join(RUNTIME_MARKER);
        let marker_body = serde_json::json!({
            "version": RUNTIME_TAG,
            "server_sha256": server_sha256,
            "files": files,
        });
        std::fs::write(&marker, marker_body.to_string()).map_err(|e| format!("marker: {e}"))?;
        if !runtime_ready_dir(&staging) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err("llama runtime archive is incomplete".into());
        }
        let backup = unique_sibling(&dest, "llama-old");
        let had_old = dest.exists();
        if had_old {
            std::fs::rename(&dest, &backup).map_err(|e| format!("move old runtime: {e}"))?;
        }
        if let Err(e) = std::fs::rename(&staging, &dest) {
            if had_old {
                let _ = std::fs::rename(&backup, &dest);
            }
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("publish runtime: {e}"));
        }
        if had_old {
            let _ = std::fs::remove_dir_all(&backup);
        }
        let _ = std::fs::remove_file(&archive);
        if !runtime_usable(&root) {
            return Err("llama runtime did not validate after install".into());
        }
        Ok(())
    })();
    if let Ok(mut c) = app.state::<LocalLlmManager>().cancels.lock() {
        c.remove("runtime");
    }
    let _ = app.emit("local-llm-refresh", ());
    result
}

fn install_model_blocking(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let def = model(id).ok_or_else(|| format!("unknown local LLM model: {id}"))?;
    let root = root()?;
    let dest = model_path(&root, def);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mgr = app.state::<LocalLlmManager>();
        let mut c = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
        if c.contains_key(def.id) {
            return Err("model download already running".into());
        }
        c.insert(def.id.into(), Arc::clone(&cancel));
    }
    let result = download(
        app, def.id, def.url, &dest, def.size, def.sha256, &cancel, def.size,
    );
    if let Ok(mut c) = app.state::<LocalLlmManager>().cancels.lock() {
        c.remove(def.id);
    }
    if let Ok(mut p) = app.state::<LocalLlmManager>().progress.lock() {
        p.remove(def.id);
    }
    let _ = app.emit("local-llm-refresh", ());
    result
}

/// Start the last local model in the background when the saved primary
/// endpoint is still a loopback address. Selecting a remote provider keeps
/// the saved model but suppresses autostart.
pub fn autostart(app: tauri::AppHandle) {
    let s = crate::settings::load(&app);
    let Some(id) = s.local_llm_model.clone() else {
        return;
    };
    let url = s.postprocess_url.clone().unwrap_or_default();
    // Shared policy instead of a raw prefix match: it parses the URL and only
    // accepts real loopback hosts (audit 0.1.113). The built-in provider is
    // always loopback, so it autostarts without a configured URL.
    if s.postprocess_provider.as_deref() != Some("voicedeck-local")
        && (!url.starts_with("http://") || !crate::postprocess::endpoint_allows_key(&url))
    {
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = start_blocking(&app, &id) {
            log::warn!("local llm autostart failed: {e}");
        }
    });
}

/// Best-effort start of the built-in llama.cpp server while a dictation
/// is being recorded, so cleanup starts immediately after the release.
/// The model was explicitly installed and selected by the user, so this
/// path is not Studio-gated (same policy as autostart).
pub(crate) fn warm_start(app: &tauri::AppHandle) {
    let s = crate::settings::load(app);
    if !s.cleanup_warmup_enabled() {
        return;
    }
    // A user who selected a remote provider must not be silently switched
    // back to the local llama-server by background cleanup warmup.
    let local_provider = s.postprocess_provider.as_deref() == Some("voicedeck-local")
        || crate::postprocess::provider_needs_local(&s);
    if !local_provider {
        return;
    }
    let Some(id) = s.local_llm_model.clone() else {
        return;
    };
    if live_server().is_some() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = app.state::<LocalLlmManager>().warmup.lock() {
        if slot.as_ref().is_some_and(|old| old.load(Ordering::Relaxed)) {
            return;
        }
        *slot = Some(Arc::clone(&cancel));
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = start_blocking_cancellable(&app2, &id, Some(Arc::clone(&cancel)));
        if let Err(e) = result {
            log::debug!("cleanup warmup skipped: {e}");
        }
        if let Ok(mut slot) = app2.state::<LocalLlmManager>().warmup.lock() {
            if slot
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &cancel))
            {
                *slot = None;
            }
        }
    });
}

/// Cancel an in-flight recording warmup when the user aborts the session.
pub(crate) fn cancel_warm_start(app: &tauri::AppHandle) {
    if let Ok(slot) = app.state::<LocalLlmManager>().warmup.lock() {
        if let Some(cancel) = slot.as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub fn status(app: &tauri::AppHandle) -> LocalLlmStatus {
    let mgr = app.state::<LocalLlmManager>();
    let root = root().ok();
    let runtime_installed = root.as_deref().and_then(server_path).is_some();
    // A crashed llama-server used to keep the "running" badge forever. The
    // reap is bound to the attempt that was actually inspected: a new launch
    // may take the slot between the check and the removal.
    let dead_attempt = {
        let mut guard = mgr.child.lock().ok();
        match guard.as_mut().and_then(|c| c.as_mut()) {
            Some(llm_child) => match llm_child.child.try_wait() {
                Ok(Some(_)) => Some(llm_child.attempt),
                _ => None,
            },
            None => None,
        }
    };
    if let Some(dead) = dead_attempt {
        if let Ok(_op) = LOCAL_LLM_OP.lock() {
            let (take_dead, clear_owner) = {
                let mut slot = mgr.child.lock().ok();
                let slot_attempt = slot
                    .as_ref()
                    .and_then(|s| s.as_ref().map(|child| child.attempt));
                let decision =
                    reap_decision(slot_attempt, mgr.attempt.load(Ordering::SeqCst), dead);
                if decision.0 {
                    if let Some(slot) = slot.as_mut() {
                        slot.take();
                    }
                }
                decision
            };
            if clear_owner {
                // Do not call clear_state here: it writes settings, and this
                // path runs on the UI thread. Keep the user's selected model
                // for autostart while clearing the dead server's address.
                set_live_server(None);
                if let Ok(mut e) = mgr.endpoint.lock() {
                    e.clear();
                }
                if let Ok(mut k) = mgr.api_key.lock() {
                    k.take();
                }
                if let Ok(mut m) = mgr.active_model.lock() {
                    *m = None;
                }
                let _ = app.emit("local-llm-refresh", ());
            } else if take_dead {
                let _ = app.emit("local-llm-refresh", ());
            }
        }
    }
    let running = mgr.child.lock().map(|g| g.is_some()).unwrap_or(false);
    let endpoint = mgr
        .endpoint
        .lock()
        .ok()
        .map(|e| e.clone())
        .unwrap_or_default();
    let active_model = mgr.active_model.lock().ok().and_then(|m| m.clone());
    let models = MODELS
        .iter()
        .map(|def| {
            let installed = root
                .as_deref()
                .map(|r| model_path(r, def).is_file())
                .unwrap_or(false);
            let downloading = mgr
                .cancels
                .lock()
                .ok()
                .map(|c| c.contains_key(def.id))
                .unwrap_or(false);
            let downloaded_bytes = mgr
                .progress
                .lock()
                .ok()
                .and_then(|p| p.get(def.id).copied())
                .unwrap_or(0);
            LocalLlmModelStatus {
                id: def.id.into(),
                name: def.name.into(),
                description: def.description.into(),
                license: def.license.into(),
                params: def.params.into(),
                size_bytes: def.size,
                ram_bytes: ram_estimate(def.size),
                ratings: def
                    .ratings
                    .iter()
                    .map(|(lang, score)| ((*lang).to_string(), *score))
                    .collect(),
                use_cases: def
                    .use_cases()
                    .iter()
                    .map(|case| (*case).to_string())
                    .collect(),
                installed,
                downloading,
                downloaded_bytes,
            }
        })
        .collect();
    LocalLlmStatus {
        supported: runtime_asset().is_some(),
        runtime_version: RUNTIME_TAG.into(),
        runtime_installed,
        running,
        endpoint,
        active_model,
        models,
    }
}

#[tauri::command]
pub fn list_local_llm(app: tauri::AppHandle) -> LocalLlmStatus {
    status(&app)
}

#[tauri::command]
pub fn install_local_llm_runtime(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let app2 = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = install_runtime_blocking(&app2) {
            log::error!("local llm runtime: {e}");
            let _ = app2.emit(
                "local-llm-error",
                serde_json::json!({"id": "runtime", "msg": e}),
            );
        }
    });
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn install_local_llm_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    if model(&id).is_none() {
        return Err("unknown local LLM model".into());
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = install_model_blocking(&app2, &id) {
            log::error!("local llm model {id}: {e}");
            let _ = app2.emit("local-llm-error", serde_json::json!({"id": id, "msg": e}));
        }
    });
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn cancel_local_llm_download(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let mgr = app.state::<LocalLlmManager>();
    let c = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
    match c.get(&id) {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        }
        None => Err("not downloading".into()),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn remove_local_llm_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let mgr = app.state::<LocalLlmManager>();
    // Cancel an in-flight download first: otherwise the worker can finish
    // after deletion and rename `.partial` into the removed model path.
    if let Ok(cancels) = mgr.cancels.lock() {
        if let Some(flag) = cancels.get(&id) {
            flag.store(true, Ordering::Relaxed);
        }
    }
    for _ in 0..100 {
        let still_downloading = mgr
            .cancels
            .lock()
            .map(|cancels| cancels.contains_key(&id))
            .unwrap_or(false);
        if !still_downloading {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _op = LOCAL_LLM_OP
        .lock()
        .map_err(|_| "local LLM operation lock poisoned")?;
    let running = mgr
        .child
        .lock()
        .map(|child| child.is_some())
        .unwrap_or(false);
    let active = mgr.active_model.lock().ok().and_then(|m| m.clone());
    if running && active.as_deref() == Some(id.as_str()) {
        return Err("stop the local LLM before removing its active model".into());
    }
    let def = model(&id).ok_or_else(|| "unknown local LLM model".to_string())?;
    let root = root()?;
    let path = model_path(&root, def);
    for candidate in [
        path.clone(),
        path.with_extension("partial"),
        path.with_extension("old"),
    ] {
        if candidate.exists() {
            std::fs::remove_file(&candidate)
                .map_err(|e| format!("remove model {}: {e}", candidate.display()))?;
        }
    }
    if let Ok(mut slot) = mgr.active_model.lock() {
        if slot.as_deref() == Some(id.as_str()) {
            *slot = None;
        }
    }
    if let Err(e) = crate::settings::update(&app, |s| {
        if s.local_llm_model.as_deref() == Some(id.as_str()) {
            s.local_llm_model = None;
        }
    }) {
        log::warn!("local llm: could not clear removed model from settings: {e}");
    }
    let _ = app.emit("settings-changed", ());
    let _ = app.emit("local-llm-refresh", ());
    Ok(())
}

fn take_child(app: &tauri::AppHandle) -> Option<LlmChild> {
    app.state::<LocalLlmManager>()
        .child
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
}

fn clear_state(app: &tauri::AppHandle) {
    set_live_server(None);
    let mgr = app.state::<LocalLlmManager>();
    let stopped_endpoint = mgr
        .endpoint
        .lock()
        .ok()
        .map(|endpoint| endpoint.clone())
        .filter(|endpoint| !endpoint.is_empty());
    if let Ok(mut e) = mgr.endpoint.lock() {
        e.clear();
    }
    if let Ok(mut k) = mgr.api_key.lock() {
        k.take();
    }
    if let Ok(mut m) = mgr.active_model.lock() {
        *m = None;
    }
    let s = crate::settings::load(app);
    if let Some(endpoint) = stopped_endpoint {
        if s.postprocess_provider.as_deref() == Some("custom")
            && s.postprocess_url.as_deref() == Some(endpoint.as_str())
        {
            if let Err(e) = crate::settings::update(app, |st| {
                st.postprocess_provider = Some("voicedeck-local".into());
                st.postprocess_url = None;
                st.postprocess_model = None;
            }) {
                log::warn!("local llm: could not restore local provider: {e}");
            }
        }
    }
    if s.local_llm_model.is_some() {
        if let Err(e) = crate::settings::update(app, |st| st.local_llm_model = None) {
            log::warn!("local llm: could not clear active model: {e}");
        }
    }
    let _ = app.emit("local-llm-refresh", ());
}

pub(crate) fn stop_blocking(app: &tauri::AppHandle) {
    let mgr = app.state::<LocalLlmManager>();
    let _op = match LOCAL_LLM_OP.lock() {
        Ok(op) => op,
        Err(_) => return,
    };
    // Invalidate every in-flight readiness loop before touching the child.
    mgr.attempt.fetch_add(1, Ordering::SeqCst);
    if let Some(mut owned) = take_child(app) {
        let _ = owned.child.kill();
        let _ = owned.child.wait();
    }
    clear_state(app);
}

/// Stop only the child owned by `attempt`; a newer start is left untouched.
fn stop_attempt(app: &tauri::AppHandle, attempt: u64) {
    let mgr = app.state::<LocalLlmManager>();
    let Ok(_op) = LOCAL_LLM_OP.lock() else {
        return;
    };
    let owned = {
        let mut slot = match mgr.child.lock() {
            Ok(slot) => slot,
            Err(_) => return,
        };
        if slot.as_ref().map(|c| c.attempt) != Some(attempt) {
            return;
        }
        slot.take()
    };
    if let Some(mut owned) = owned {
        let _ = owned.child.kill();
        let _ = owned.child.wait();
    }
    clear_state(app);
}

#[tauri::command]
pub fn stop_local_llm(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    crate::require_studio(&window)?;
    stop_blocking(&app);
    Ok(())
}

/// Whether the start with `attempt` still owns the launch and may publish
/// its endpoint. Shared by the final owner check and the readiness loop.
/// Whether this start may kill the child in the slot: only a launch with
/// an older attempt number. A newer start owns the slot and its process.
fn may_replace_child(slot_attempt: Option<u64>, attempt: u64) -> bool {
    slot_attempt.map(|a| a < attempt).unwrap_or(true)
}

fn start_may_publish(slot_attempt: Option<u64>, attempt_counter: u64, attempt: u64) -> bool {
    slot_attempt == Some(attempt) && attempt_counter == attempt
}

/// What a status reap may touch: `(take the child, clear endpoint/state)`.
/// Both are tied to the attempt whose process was inspected, so a newer
/// launch that took the slot in between keeps its process and address.
fn reap_decision(slot_attempt: Option<u64>, attempt_counter: u64, dead: u64) -> (bool, bool) {
    (slot_attempt == Some(dead), attempt_counter == dead)
}

fn server_model_id(port: u16, api_key: &str) -> Option<String> {
    let url = format!("http://127.0.0.1:{port}/v1/models");
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(3)))
            .build(),
    );
    let mut resp = agent
        .get(&url)
        .header("Authorization", &format!("Bearer {api_key}"))
        .call()
        .ok()?;
    let raw = resp.body_mut().read_to_string().ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value["data"][0]["id"].as_str().map(str::to_string)
}

/// Library search path for the downloaded llama-server: its own runtime
/// directory first. Inside an AppImage the process inherits the AppImage's
/// bundled older libraries (OpenSSL/libstdc++); prepending the runtime dir to
/// that path makes llama-server mix AppImage libcrypto with system libssl and
/// fail to start, so AppImage launches use only the runtime directory.
#[cfg(target_os = "linux")]
fn server_library_path(runtime_dir: &std::path::Path) -> std::ffi::OsString {
    let mut paths = vec![runtime_dir.to_path_buf()];
    if std::env::var_os("APPDIR").is_none() {
        if let Some(old) = std::env::var_os("LD_LIBRARY_PATH") {
            paths.extend(std::env::split_paths(&old));
        }
    }
    std::env::join_paths(paths).unwrap_or_else(|_| runtime_dir.as_os_str().to_os_string())
}

/// macOS uses DYLD_LIBRARY_PATH for the same purpose: the downloaded runtime
/// carries libllama/libggml dylibs next to llama-server.
#[cfg(target_os = "macos")]
fn server_library_path(runtime_dir: &std::path::Path) -> std::ffi::OsString {
    let mut paths = vec![runtime_dir.to_path_buf()];
    if let Some(old) = std::env::var_os("DYLD_LIBRARY_PATH") {
        paths.extend(std::env::split_paths(&old));
    }
    std::env::join_paths(paths).unwrap_or_else(|_| runtime_dir.as_os_str().to_os_string())
}

/// Whether the bundled llama.cpp server can read the bearer key from a
/// file instead of the command line (command lines are readable by other
/// local processes). Detected once per runtime install; without it the
/// argv token is a documented limitation (audit M1).
fn server_supports_api_key_file(server: &std::path::Path) -> bool {
    static SUPPORTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTS.get_or_init(|| {
        let mut cmd = Command::new(server);
        cmd.arg("--help");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(target_os = "linux")]
        if let Some(parent) = server.parent() {
            cmd.env("LD_LIBRARY_PATH", server_library_path(parent));
        }
        #[cfg(target_os = "macos")]
        if let Some(parent) = server.parent() {
            cmd.env("DYLD_LIBRARY_PATH", server_library_path(parent));
        }
        matches!(
            cmd.output(),
            Ok(out) if String::from_utf8_lossy(&out.stdout).contains("--api-key-file")
        )
    })
}

/// Deletes the temporary key file when the start attempt ends.
struct KeyFileGuard(std::path::PathBuf);

impl Drop for KeyFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Whether the installed llama.cpp runtime carries a GPU backend and the
/// system has a usable GPU device. The app's ASR backend may be compiled
/// CPU-only (or its module may not be installed), while the llama.cpp runtime
/// is a separate Vulkan-enabled binary; offload follows the runtime files.
fn runtime_gpu_available(server: &Path) -> bool {
    let Some(dir) = server.parent() else {
        return false;
    };
    // The installed llama.cpp runtime carries a Vulkan module on Windows and
    // Linux; the macOS archive ships a Metal module.
    #[cfg(target_os = "macos")]
    {
        return std::fs::read_dir(dir)
            .map(|entries| {
                entries.flatten().any(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("libggml-metal")
                })
            })
            .unwrap_or(false);
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = dir;
        return false;
    }
    #[cfg(any(windows, target_os = "linux"))]
    {
        #[cfg(windows)]
        let module = dir.join("ggml-vulkan.dll");
        #[cfg(target_os = "linux")]
        let module = dir.join("libggml-vulkan.so");
        if !module.is_file() || !crate::vulkan_system_present() {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            // Without a DRM render node Mesa's lavapipe software Vulkan may exist;
            // offloading to the CPU emulator is slower than plain llama CPU.
            let has_render_node = std::fs::read_dir("/dev/dri")
                .map(|entries| {
                    entries
                        .flatten()
                        .any(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
                })
                .unwrap_or(false);
            if !has_render_node {
                return false;
            }
        }
        true
    }
}

fn start_blocking(app: &tauri::AppHandle, id: &str) -> Result<String, String> {
    start_blocking_cancellable(app, id, None)
}

fn start_blocking_cancellable(
    app: &tauri::AppHandle,
    id: &str,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<String, String> {
    let def = model(id).ok_or_else(|| "unknown local LLM model".to_string())?;
    let root = root()?;
    let server = server_path(&root).ok_or_else(|| {
        "local LLM runtime is not installed; install it in Components".to_string()
    })?;
    verify_runtime_server(&root)?;
    let model_file = model_path(&root, def);
    if !model_file.is_file() {
        return Err("local LLM model is not installed".into());
    }
    let attempt = {
        // The ownership change is serialized with the publication of a
        // finishing start (which holds the same lock across its final
        // owner check and its endpoint write): a newer start can never
        // bump the attempt counter between those two.
        let _op = LOCAL_LLM_OP
            .lock()
            .map_err(|_| "local LLM operation lock poisoned")?;
        let mgr = app.state::<LocalLlmManager>();
        mgr.attempt.fetch_add(1, Ordering::SeqCst) + 1
    };
    // A loopback HTTP server must not be usable by other local processes or
    // web pages: every request (including our readiness probe) needs this
    // bearer token, and the bundled web UI is disabled (audit 0.1.113).
    let api_key = {
        use rand::RngCore;
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let key_file = if server_supports_api_key_file(&server) {
        let path = std::env::temp_dir().join(format!(
            "voicedeck-llm-key-{}-{attempt}.txt",
            std::process::id()
        ));
        // Atomic secure write: unique temp file with 0600 on Unix, then
        // rename into place, so the bearer key is never briefly world-readable
        // and a pre-planted symlink cannot redirect the write.
        crate::atomic_file::write_atomic(&path, api_key.as_bytes())
            .map_err(|e| format!("write local LLM key file: {e}"))?;
        Some(path)
    } else {
        None
    };
    let _key_guard = key_file.as_ref().map(|p| KeyFileGuard(p.clone()));
    // Replacing the previous launch is an ownership transition and shares
    // the operation lock with the attempt bump and the endpoint
    // publication: a start that lost the race aborts here instead of
    // killing the newer launch's process or clearing its published
    // endpoint.
    let _op = LOCAL_LLM_OP
        .lock()
        .map_err(|_| "local LLM operation lock poisoned")?;
    {
        let mgr = app.state::<LocalLlmManager>();
        if mgr.attempt.load(Ordering::SeqCst) != attempt {
            return Err("local LLM start superseded".into());
        }
        let slot = mgr.child.lock().map_err(|_| "llm state poisoned")?;
        if !may_replace_child(slot.as_ref().map(|c| c.attempt), attempt) {
            return Err("local LLM start superseded".into());
        }
        drop(slot);
        if let Some(mut owned) = take_child(app) {
            let _ = owned.child.kill();
            let _ = owned.child.wait();
        }
        clear_state(app);
    }
    drop(_op);
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("find local port: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    drop(listener);

    let log_path = crate::paths::logs_dir().join("llm-server.log");
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    crate::rotate_if_large(&log_path);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("open LLM log: {e}"))?;
    let err = log.try_clone().map_err(|e| format!("clone log: {e}"))?;
    // GPU offload follows the user's compute settings: vulkan/cuda put
    // every layer on the GPU, "cpu" keeps the server on the CPU, and auto
    // offloads when a usable GPU driver is present.
    let s = crate::settings::load(app);
    let gpu_available =
        s.compute_backend.as_deref() != Some("cpu") && runtime_gpu_available(&server);
    let ngl = server_ngl(s.compute_backend.as_deref(), gpu_available);
    let mut cmd = Command::new(&server);
    cmd.arg("-m")
        .arg(&model_file)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("-c")
        .arg("4096")
        .arg("-ngl")
        .arg(ngl.to_string())
        .arg("--no-webui")
        .current_dir(server.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err));
    if let Some(path) = &key_file {
        cmd.arg("--api-key-file").arg(path);
    } else {
        cmd.arg("--api-key").arg(&api_key);
    }
    // llama-server is a console executable. Without CREATE_NO_WINDOW Windows
    // opens a visible console window when the GUI app auto-starts it.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(parent) = server.parent() {
            cmd.env("LD_LIBRARY_PATH", server_library_path(parent));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(parent) = server.parent() {
            cmd.env("DYLD_LIBRARY_PATH", server_library_path(parent));
        }
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("start llama-server: {e}"))?;
    {
        let mgr = app.state::<LocalLlmManager>();
        let mut slot = mgr.child.lock().map_err(|_| "llm state poisoned")?;
        if mgr.attempt.load(Ordering::SeqCst) != attempt {
            drop(slot);
            let _ = child.kill();
            let _ = child.wait();
            return Err("local LLM start superseded".into());
        }
        *slot = Some(LlmChild { attempt, child });
    }

    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            stop_attempt(app, attempt);
            return Err("local LLM warmup cancelled".into());
        }
        let mgr = app.state::<LocalLlmManager>();
        if mgr.attempt.load(Ordering::SeqCst) != attempt {
            return Err("local LLM start superseded".into());
        }
        if Instant::now() >= deadline {
            stop_attempt(app, attempt);
            return Err("llama-server did not become ready within 120 s".into());
        }
        let status = {
            let mut slot = match mgr.child.lock() {
                Ok(slot) => slot,
                Err(_) => return Err("llm state poisoned".into()),
            };
            match slot.as_mut() {
                Some(owned) if owned.attempt == attempt => owned.child.try_wait().ok().flatten(),
                _ => return Err("local LLM start superseded".into()),
            }
        };
        if let Some(status) = status {
            if let Ok(mut slot) = mgr.child.lock() {
                if slot.as_ref().map(|c| c.attempt) == Some(attempt) {
                    *slot = None;
                }
            }
            return Err(format!("llama-server exited with {status}"));
        }
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(2)))
                .build(),
        );
        let health = agent
            .get(&format!("http://127.0.0.1:{port}/health"))
            .header("Authorization", &format!("Bearer {api_key}"))
            .call();
        if health.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        stop_attempt(app, attempt);
        return Err("local LLM warmup cancelled".into());
    }
    let mgr = app.state::<LocalLlmManager>();
    {
        let slot = mgr.child.lock().map_err(|_| "llm state poisoned")?;
        if slot.as_ref().map(|c| c.attempt) != Some(attempt)
            || mgr.attempt.load(Ordering::SeqCst) != attempt
        {
            return Err("local LLM start superseded".into());
        }
    }
    let model_id = server_model_id(port, &api_key).unwrap_or_else(|| "local".into());
    let endpoint = format!("http://127.0.0.1:{port}/v1/chat/completions");
    // Stop/remove take the same lock, so ownership cannot change between the
    // final check and anything this start publishes. The live endpoint is
    // published under the lock too: a start that lost the race (Stop or a
    // newer start ran first) must not leave its address behind.
    let _op = LOCAL_LLM_OP
        .lock()
        .map_err(|_| "local LLM operation lock poisoned")?;
    {
        let slot = mgr.child.lock().map_err(|_| "llm state poisoned")?;
        if !start_may_publish(
            slot.as_ref().map(|c| c.attempt),
            mgr.attempt.load(Ordering::SeqCst),
            attempt,
        ) {
            return Err("local LLM start superseded".into());
        }
    }
    set_live_server(Some((endpoint.clone(), api_key.clone())));
    {
        if let Ok(mut e) = mgr.endpoint.lock() {
            *e = endpoint.clone();
        }
        if let Ok(mut k) = mgr.api_key.lock() {
            *k = Some(api_key.clone());
        }
        if let Ok(mut m) = mgr.active_model.lock() {
            *m = Some(def.id.into());
        };
    }
    // Make the local server the primary LLM. The optional online fallback
    // remains a separate setting and is not touched here.
    let saved = crate::settings::update(app, |s| {
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(endpoint.clone());
        s.postprocess_model = Some(model_id.clone());
        s.local_llm_model = Some(def.id.into());
    });
    if let Err(e) = saved {
        log::warn!("local llm: could not persist provider settings: {e}");
    }
    let _ = app.emit("settings-changed", ());
    let _ = app.emit("local-llm-refresh", ());
    Ok(endpoint)
}

#[tauri::command]
pub async fn start_local_llm(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<String, String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || start_blocking(&app, &id))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod status_reap_tests {
    use super::reap_decision;

    #[test]
    fn a_stale_status_reap_never_takes_a_new_owner() {
        // The inspected child is still the slot owner: remove and clear.
        assert_eq!(reap_decision(Some(1), 1, 1), (true, true));
        // A new start took the slot and the attempt counter: keep both.
        assert_eq!(reap_decision(Some(2), 2, 1), (false, false));
        // The slot still holds the dead child, but a newer start owns the
        // counter: remove the dead child, keep the endpoint/state.
        assert_eq!(reap_decision(Some(1), 2, 1), (true, false));
        // Stop already removed the slot: only a stale endpoint may be cleared.
        assert_eq!(reap_decision(None, 1, 1), (false, true));
    }
}

#[cfg(test)]
mod start_owner_tests {
    use super::{may_replace_child, start_may_publish};

    #[test]
    fn only_an_older_launch_may_be_replaced() {
        assert!(may_replace_child(None, 7));
        assert!(may_replace_child(Some(5), 7));
        // A newer start owns the slot: killing its process would strand the
        // endpoint it published.
        assert!(!may_replace_child(Some(7), 7));
        assert!(!may_replace_child(Some(8), 7));
    }

    #[test]
    fn a_start_publishes_only_while_it_owns_the_launch() {
        assert!(start_may_publish(Some(7), 7, 7));
        // Stop bumped the attempt counter: the older start is superseded.
        assert!(!start_may_publish(Some(7), 8, 7));
        // A newer start took the child slot.
        assert!(!start_may_publish(Some(8), 8, 7));
        // The child slot was taken (stop) without a new attempt.
        assert!(!start_may_publish(None, 7, 7));
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn resume_keeps_shorter_partials() {
        assert_eq!(resume_start(0, 100), 0);
        assert_eq!(resume_start(40, 100), 40);
        assert_eq!(resume_start(100, 100), 0);
        assert_eq!(resume_start(120, 100), 0);
    }

    #[test]
    fn range_ignored_by_server_restarts() {
        assert_eq!(effective_start(40, 206), 40);
        assert_eq!(effective_start(40, 200), 0);
        assert_eq!(effective_start(0, 200), 0);
    }
    fn record_runtime_marker(dir: &Path) {
        let server = server_in(dir).unwrap();
        let hash = cached_file_hash(&server).unwrap();
        let files = runtime_file_manifest(dir).unwrap();
        let body = serde_json::json!({
            "version": RUNTIME_TAG,
            "server_sha256": hash,
            "files": files,
        });
        std::fs::write(dir.join(RUNTIME_MARKER), body.to_string()).unwrap();
    }

    #[test]
    fn runtime_hash_detects_a_modified_server() {
        let dir = std::env::temp_dir().join(format!("vd-llmhash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        std::fs::write(dir.join(name), b"server-binary").unwrap();
        // A missing marker must fail instead of trusting whatever is on disk.
        assert!(verify_runtime_dir(&dir).is_err());
        record_runtime_marker(&dir);
        assert!(verify_runtime_dir(&dir).is_ok());
        let marker = std::fs::read_to_string(dir.join(RUNTIME_MARKER)).unwrap();
        assert!(marker.contains("server_sha256"));
        // Tamper with the recorded hash: verification must fail.
        std::fs::write(dir.join(RUNTIME_MARKER), "{\"server_sha256\":\"00\"}").unwrap();
        assert!(verify_runtime_dir(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_marker_without_the_file_manifest_is_refused() {
        // #621: removing `files` from runtime.json used to trigger a
        // trust-on-first-use heal that accepted replaced files; now the
        // marker is mandatory in full and the runtime must be reinstalled.
        let root = std::env::temp_dir().join(format!("vd-llmheal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = runtime_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        let server = if cfg!(windows) {
            dir.join("llama-server.exe")
        } else {
            dir.join("llama-server")
        };
        std::fs::write(&server, b"server-binary").unwrap();
        std::fs::write(dir.join("ggml.dll"), b"original-dll").unwrap();
        let hash = cached_file_hash(&server).unwrap();
        let body = serde_json::json!({
            "version": RUNTIME_TAG,
            "server_sha256": hash,
        });
        std::fs::write(dir.join(RUNTIME_MARKER), body.to_string()).unwrap();
        let err = verify_runtime_dir(&dir).expect_err("marker without files is refused");
        assert!(err.contains("manifest"), "unexpected error: {err}");
        let marker = std::fs::read_to_string(dir.join(RUNTIME_MARKER)).unwrap();
        assert!(
            !marker.contains("files"),
            "the marker must not be healed by trusting the files on disk"
        );
        // Not usable means the install path reinstalls from the pinned archive.
        assert!(!runtime_usable(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runtime_usable_requires_a_passing_verification() {
        // #695: an existing directory with an extra file is not usable, so
        // reinstalling it is not a no-op.
        let root = std::env::temp_dir().join(format!("vd-llmusable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dest = runtime_dir(&root);
        std::fs::create_dir_all(&dest).unwrap();
        let server = if cfg!(windows) {
            dest.join("llama-server.exe")
        } else {
            dest.join("llama-server")
        };
        std::fs::write(&server, b"server-binary").unwrap();
        #[cfg(windows)]
        {
            std::fs::write(dest.join("ggml.dll"), b"dll").unwrap();
            std::fs::write(dest.join("ggml-base.dll"), b"dll").unwrap();
        }
        record_runtime_marker(&dest);
        assert!(runtime_usable(&root));
        std::fs::write(dest.join("ggml-vulkan.dll"), b"unexpected").unwrap();
        assert!(runtime_ready(&root), "presence check alone still passes");
        assert!(
            !runtime_usable(&root),
            "a runtime that fails verification must be reinstalled"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runtime_rejects_extra_files() {
        let dir = std::env::temp_dir().join(format!("vd-llmextra-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        std::fs::write(dir.join(name), b"server-binary").unwrap();
        record_runtime_marker(&dir);
        assert!(verify_runtime_dir(&dir).is_ok());
        std::fs::write(dir.join("ggml-vulkan.dll"), b"unexpected").unwrap();
        let err = verify_runtime_dir(&dir).unwrap_err();
        assert!(err.contains("unexpected"), "unexpected error: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn runtime_manifest_records_and_checks_symlinks() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("vd-llmsymlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("llama-server"), b"server-binary").unwrap();
        std::fs::write(dir.join("libllama.so.1"), b"library").unwrap();
        std::fs::write(dir.join("other.so"), b"other").unwrap();
        symlink("libllama.so.1", dir.join("libllama.so")).unwrap();
        record_runtime_marker(&dir);
        assert!(verify_runtime_dir(&dir).is_ok());
        let marker = std::fs::read_to_string(dir.join(RUNTIME_MARKER)).unwrap();
        assert!(marker.contains("symlink"), "symlink manifest entry missing");

        // Repointing the alias to another file must invalidate the runtime.
        let _ = std::fs::remove_file(dir.join("libllama.so"));
        symlink("other.so", dir.join("libllama.so")).unwrap();
        let err = verify_runtime_dir(&dir).unwrap_err();
        assert!(err.contains("modified"), "unexpected error: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runtime_files_detect_a_modified_dll() {
        let dir = std::env::temp_dir().join(format!("vd-llmfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let server = if cfg!(windows) {
            dir.join("llama-server.exe")
        } else {
            dir.join("llama-server")
        };
        std::fs::write(&server, b"server-binary").unwrap();
        std::fs::write(dir.join("ggml.dll"), b"original-dll").unwrap();
        record_runtime_marker(&dir);
        assert!(verify_runtime_dir(&dir).is_ok());
        let marker = std::fs::read_to_string(dir.join(RUNTIME_MARKER)).unwrap();
        assert!(marker.contains("files"), "manifest must be recorded");
        // A file changed after the manifest was recorded must fail.
        std::fs::write(dir.join("ggml.dll"), b"tampered-dll-with-other-size").unwrap();
        let err = verify_runtime_dir(&dir).unwrap_err();
        assert!(err.contains("modified"), "unexpected error: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn incomplete_runtime_directory_is_not_ready() {
        let dir =
            std::env::temp_dir().join(format!("voicedeck-llama-runtime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp runtime");
        assert!(!runtime_ready_dir(&dir));

        #[cfg(windows)]
        let server = dir.join("llama-server.exe");
        #[cfg(not(windows))]
        let server = dir.join("llama-server");
        std::fs::write(&server, b"stub").expect("server stub");
        assert!(!runtime_ready_dir(&dir), "missing marker must fail");

        std::fs::write(
            dir.join(RUNTIME_MARKER),
            format!("{{\"version\":\"{RUNTIME_TAG}\"}}"),
        )
        .expect("marker");
        #[cfg(windows)]
        for dll in ["ggml.dll", "ggml-base.dll"] {
            std::fs::write(dir.join(dll), b"stub").expect("dll stub");
        }
        assert!(runtime_ready_dir(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_archive_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "voicedeck-extract-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn archive_paths_reject_traversal_and_absolute_paths() {
        assert!(validate_relative_path(Path::new("llama-server")).is_ok());
        assert!(validate_relative_path(Path::new("lib/libggml.so")).is_ok());
        assert!(validate_relative_path(Path::new("../escape")).is_err());
        assert!(validate_relative_path(Path::new("/etc/passwd")).is_err());
        assert!(validate_relative_path(Path::new("a/../b")).is_err());
        assert!(validate_relative_path(Path::new("")).is_err());
    }

    fn raw_tar(entries: &[(&str, u8, &str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, kind, target, data) in entries {
            let mut header = [0u8; 512];
            let name_bytes = name.as_bytes();
            header[..name_bytes.len().min(100)]
                .copy_from_slice(&name_bytes[..name_bytes.len().min(100)]);
            let mode = b"0000644\0";
            header[100..108].copy_from_slice(mode);
            header[108..116].copy_from_slice(b"0000000\0");
            header[116..124].copy_from_slice(b"0000000\0");
            let size = format!("{:011o}\0", data.len());
            header[124..136].copy_from_slice(size.as_bytes());
            header[136..148].copy_from_slice(b"00000000000\0");
            header[148..156].copy_from_slice(b"        ");
            header[156] = *kind;
            if !target.is_empty() {
                let t = target.as_bytes();
                header[157..157 + t.len().min(100)].copy_from_slice(&t[..t.len().min(100)]);
            }
            let sum: u32 = header.iter().map(|b| *b as u32).sum();
            let checksum = format!("{:06o}\0 ", sum);
            header[148..156].copy_from_slice(checksum.as_bytes());
            out.extend_from_slice(&header);
            out.extend_from_slice(data);
            let pad = (512 - (data.len() % 512)) % 512;
            out.extend(std::iter::repeat_n(0u8, pad));
        }
        out.extend(std::iter::repeat_n(0u8, 1024));
        out
    }

    fn gzip_bytes(bytes: &[u8], path: &Path) {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(
            File::create(path).unwrap(),
            flate2::Compression::default(),
        );
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap();
    }

    #[test]
    fn tar_extraction_rejects_traversal_and_links() {
        let root = temp_archive_dir("tar");
        let dest = root.join("dest");
        let outside = root.join("outside.txt");
        let bad = root.join("bad.tar.gz");
        gzip_bytes(&raw_tar(&[("../outside.txt", b'0', "", b"evil")]), &bad);
        let err = extract_runtime(&bad, &dest).unwrap_err();
        assert!(err.contains("unsafe path"), "unexpected error: {err}");
        assert!(!outside.exists());
        assert!(!dest.exists(), "failed extraction must clean staging");

        let link_archive = root.join("link.tar.gz");
        gzip_bytes(&raw_tar(&[("link", b'2', "target", b"")]), &link_archive);
        let dest = root.join("dest-link");
        let err = extract_runtime(&link_archive, &dest).unwrap_err();
        assert!(err.contains("symlink"), "unexpected error: {err}");
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn tar_extraction_accepts_safe_relative_symlinks_only() {
        let root = temp_archive_dir("tar-symlink");
        let good = root.join("good.tar.gz");
        gzip_bytes(
            &raw_tar(&[
                ("libtarget.so.1", b'0', "", b"library"),
                ("libtarget.so", b'2', "libtarget.so.1", b""),
            ]),
            &good,
        );
        let dest = root.join("dest-good");
        extract_runtime(&good, &dest).unwrap();
        assert_eq!(
            std::fs::read(dest.join("libtarget.so")).unwrap(),
            b"library"
        );

        let escape = root.join("escape.tar.gz");
        gzip_bytes(
            &raw_tar(&[
                ("libtarget.so.1", b'0', "", b"library"),
                ("escape", b'2', "../outside", b""),
            ]),
            &escape,
        );
        let dest = root.join("dest-escape");
        let err = extract_runtime(&escape, &dest).unwrap_err();
        assert!(err.contains("unsafe path"), "unexpected error: {err}");
        assert!(!dest.exists());

        let absolute = root.join("absolute.tar.gz");
        gzip_bytes(
            &raw_tar(&[
                ("libtarget.so.1", b'0', "", b"library"),
                ("absolute", b'2', "/etc/passwd", b""),
            ]),
            &absolute,
        );
        let dest = root.join("dest-absolute");
        assert!(extract_runtime(&absolute, &dest).is_err());
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn zip_extraction_rejects_traversal_and_accepts_files() {
        use std::io::Write;
        let root = temp_archive_dir("zip");
        let dest = root.join("dest");
        let good = root.join("good.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&good).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("llama-server", options).unwrap();
            writer.write_all(b"binary").unwrap();
            writer.finish().unwrap();
        }
        extract_runtime(&good, &dest).unwrap();
        assert_eq!(std::fs::read(dest.join("llama-server")).unwrap(), b"binary");

        let bad = root.join("bad.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&bad).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("../evil.txt", options).unwrap();
            writer.write_all(b"evil").unwrap();
            writer.finish().unwrap();
        }
        let dest_bad = root.join("dest-bad");
        let err = extract_runtime(&bad, &dest_bad).unwrap_err();
        assert!(err.contains("unsafe path"), "unexpected error: {err}");
        assert!(!dest_bad.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
