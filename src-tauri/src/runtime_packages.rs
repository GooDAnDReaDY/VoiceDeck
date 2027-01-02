//! Optional runtime packages (Filee-style): the installer stays small and the
//! user downloads large vendor runtimes only when needed.

use std::collections::HashMap;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::hash::sha256_file;

struct FileSpec {
    name: &'static str,
    size: u64,
    sha256: &'static str,
    /// Install next to the exe (loadable backend module) instead of the
    /// per-package runtime directory.
    in_exe: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PackagePlatform {
    /// Available on every supported desktop platform (e.g. Silero VAD).
    All,
    /// Windows-only binaries (DLL backends, CUDA runtime).
    Windows,
    /// Packages shipped for Windows and Linux (the Vulkan backend module).
    WindowsLinux,
    /// Packages shipped for all three desktop platforms (the MT worker and models).
    Desktop,
}

impl PackagePlatform {
    fn supported(self) -> bool {
        match self {
            Self::All => true,
            Self::Windows => cfg!(windows),
            Self::WindowsLinux => cfg!(any(windows, target_os = "linux")),
            Self::Desktop => cfg!(any(windows, target_os = "linux", target_os = "macos")),
        }
    }
}

struct PackageDef {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    version: &'static str,
    dir: &'static str,
    base_url: &'static str,
    files: &'static [FileSpec],
    platform: PackagePlatform,
    system: fn() -> bool,
    installed: fn() -> bool,
}

/// Runtime components are served from the project CDN under a flat,
/// content-addressed object name: `<package-id>__<file-name>__<sha256>`.
/// All packages share this base URL; the digest keeps older releases pinned
/// to their own immutable bytes even after a component is rebuilt (#594).
const COMPONENTS_BASE: &str = "https://files.voicedeck.dev/components-v1";

fn release_asset_name(package_id: &str, file_name: &str, sha256: &str) -> String {
    format!("{package_id}__{file_name}__{sha256}")
}

/// Downloads use the immutable content-addressed name for CDN-hosted
/// packages, and the plain file name for packages pinned to an external URL
/// such as the HuggingFace diarization GGUF (#402). Existing unversioned CDN
/// objects remain as a verified fallback while the immutable object is being
/// published; the SHA-256 check still rejects bytes from the wrong release.
fn package_urls(base_url: &str, package_id: &str, file_name: &str, sha256: &str) -> Vec<String> {
    if base_url == COMPONENTS_BASE {
        let immutable = format!(
            "{base_url}/{}",
            release_asset_name(package_id, file_name, sha256)
        );
        let legacy = format!("{base_url}/{package_id}__{file_name}");
        if immutable == legacy {
            vec![immutable]
        } else {
            vec![immutable, legacy]
        }
    } else {
        vec![format!("{base_url}/{file_name}")]
    }
}

#[cfg(test)]
fn package_url(base_url: &str, package_id: &str, file_name: &str, sha256: &str) -> String {
    package_urls(base_url, package_id, file_name, sha256)
        .into_iter()
        .next()
        .unwrap_or_default()
}

const CUDA_BACKEND_FILES: &[FileSpec] = &[FileSpec {
    name: "ggml-cuda.dll",
    size: 66_122_752,
    sha256: "41889f7cd50fd42cfd3c973faecb3e4ca35b0461837de7f1d9c3a7f85f40bd1b",
    in_exe: true,
}];

const CUDA_RUNTIME_FILES: &[FileSpec] = &[
    FileSpec {
        name: "cudart64_13.dll",
        size: 551_024,
        sha256: "16ab35d8150b6105b7e49da264d360db4ece090157ad48d226c1dc7254136008",
        in_exe: false,
    },
    FileSpec {
        name: "cublas64_13.dll",
        size: 55_212_656,
        sha256: "db5a1d5a0ed0ef126e005fc7449d3584353aaeb8739a18d716fe74be1254a3da",
        in_exe: false,
    },
    FileSpec {
        name: "cublasLt64_13.dll",
        size: 499_102_832,
        sha256: "ca478e1ea932f883ef4fc284f8f33d910079df4e77f9a2ec38d9b4387795f96f",
        in_exe: false,
    },
];

#[cfg(windows)]
const VULKAN_BACKEND_FILES: &[FileSpec] = &[FileSpec {
    name: "ggml-vulkan.dll",
    size: 45_412_864,
    sha256: "6974b9a22a82d99c933247288072a82c0d72f2a1a1dcf5fcbf86734f314ae33c",
    in_exe: true,
}];

#[cfg(target_os = "linux")]
const VULKAN_BACKEND_FILES: &[FileSpec] = &[FileSpec {
    name: "libggml-vulkan.so",
    // Built on Ubuntu 22.04 (glibc 2.34 baseline) from transcribe.cpp fcdf11ce.
    size: 32_857_824,
    sha256: "bda5846b501237a6fdc4e2db83ad36def823649608f8d02a374520bb4f885c35",
    in_exe: true,
}];

#[cfg(not(any(windows, target_os = "linux")))]
const VULKAN_BACKEND_FILES: &[FileSpec] = &[];

const VULKAN_LOADER_FILES: &[FileSpec] = &[FileSpec {
    name: "vulkan-1.dll",
    size: 1_729_464,
    sha256: "f4740173f8706ee968cbf5611246877b55ce9ec1027bccd6aa3a632154378a5b",
    in_exe: false,
}];

const OPUS_MT_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model.bin",
        size: 78_276_475,
        sha256: "0efde44155f1d73b07d81bae640d9cca79657c6ade8e338d0862e34c30ffeee9",
        in_exe: false,
    },
    FileSpec {
        name: "config.json",
        size: 223,
        sha256: "8f6496adfc930cbfecbe8281112197705c488fab47d34b4829b06d7f478909af",
        in_exe: false,
    },
    FileSpec {
        name: "source.spm",
        size: 1_080_169,
        sha256: "745998e51ba5b058e38b7ac7765c25c43ed5c1c39cc92b27163b9b2e323c9d7c",
        in_exe: false,
    },
    FileSpec {
        name: "target.spm",
        size: 802_781,
        sha256: "16bebef1389a0b8ab452772c4e35b9e605e5713f8ac7baa71ca701394eaa086d",
        in_exe: false,
    },
    FileSpec {
        name: "shared_vocabulary.json",
        size: 2_300_269,
        sha256: "bf1812383ed402163a2ed1b553e175e7db96a54ed68b6c15566018fdf945ed99",
        in_exe: false,
    },
    FileSpec {
        name: "pair.json",
        size: 30,
        sha256: "ab4330ad08c0296df6fb5c1c70e15e77fbeee8c10f7e09ce910530878122eb74",
        in_exe: false,
    },
];

const M2M100_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model.bin",
        size: 490_667_638,
        sha256: "6c8ef4e814a02d5947ab80710f93f3d4e776bf4b668ab3bb7996ff050b69d111",
        in_exe: false,
    },
    FileSpec {
        name: "config.json",
        size: 158,
        sha256: "531f7f8d8bf8b73a1580b73c04b58bf134ac490284f4f7af6c20ad238499ae37",
        in_exe: false,
    },
    FileSpec {
        name: "shared_vocabulary.txt",
        size: 1_159_930,
        sha256: "bd440aa21b8ca3453fc792a0018a1f3fe68b3464aadddd4d16a4b72f73c86d8c",
        in_exe: false,
    },
    FileSpec {
        name: "spm.128k.model",
        size: 2_423_393,
        sha256: "d8f7c76ed2a5e0822be39f0a4f95a55eb19c78f4593ce609e2edbc2aea4d380a",
        in_exe: false,
    },
    FileSpec {
        name: "source.spm",
        size: 2_423_393,
        sha256: "d8f7c76ed2a5e0822be39f0a4f95a55eb19c78f4593ce609e2edbc2aea4d380a",
        in_exe: false,
    },
    FileSpec {
        name: "target.spm",
        size: 2_423_393,
        sha256: "d8f7c76ed2a5e0822be39f0a4f95a55eb19c78f4593ce609e2edbc2aea4d380a",
        in_exe: false,
    },
];

#[cfg(windows)]
const MT_WORKER_FILES: &[FileSpec] = &[FileSpec {
    name: "translate-worker.exe",
    size: 5_828_608,
    sha256: "1bded4c1f260bc11df691241b5fcaa8fd68c23e3db8e8e9a7971fdbf201586dd",
    in_exe: false,
}];

#[cfg(target_os = "linux")]
const MT_WORKER_FILES: &[FileSpec] = &[FileSpec {
    name: "translate-worker",
    // Built on Ubuntu 22.04 (glibc 2.34 baseline) with the pinned toolchain.
    size: 4_624_976,
    sha256: "27daf530ce3fe026a50d5708d45ace72c9c4ec4602ac841d61d3fb4038148c57",
    in_exe: false,
}];

#[cfg(target_os = "macos")]
const MT_WORKER_FILES: &[FileSpec] = &[FileSpec {
    name: "translate-worker-macos",
    // Built on macos-15 (arm64) with the pinned toolchain.
    size: 3_485_600,
    sha256: "28d0ec26457b7d586e398e7a57206340e0c1d6dca0652548e2364bb70498ea97",
    in_exe: false,
}];

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
const MT_WORKER_FILES: &[FileSpec] = &[];

/// SHA-256 of the packaged translation worker. `translation_mt` compares it
/// with the installed file before every spawn, so a replaced worker never runs.
pub(crate) fn translate_worker_sha256() -> &'static str {
    MT_WORKER_FILES
        .first()
        .map(|f| f.sha256)
        .unwrap_or_default()
}

const VAD_FILES: &[FileSpec] = &[FileSpec {
    name: "silero-vad-v6.2-F32.gguf",
    size: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    in_exe: false,
}];

/// HuggingFace-hosted diarization model (#402): an existing public GGUF,
/// pinned to a revision and verified by SHA-256 after download. The file is
/// fetched only when the user installs this component.
const DIARIZATION_BASE: &str =
    "https://huggingface.co/handy-computer/diar_streaming_sortformer_4spk-v2.1-gguf/resolve/60ebab3ef7cae9869be0abcde13360347e96ba03";

const DIARIZATION_FILES: &[FileSpec] = &[FileSpec {
    name: "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    size: 139_310_336,
    sha256: "a5dacdc650790266c7a362e54e6bf51952015487edaa606c4e11632bc32442a9",
    in_exe: false,
}];

/// HuggingFace-hosted Nemotron-3 diarization model (#748): the transcribe.cpp
/// Q8_0 conversion by handy-computer from the official NVIDIA weights, pinned
/// to a revision and verified by SHA-256 after download. Up to 8 speakers;
/// preferred over Sortformer when installed.
const DIARIZATION_NEMOTRON_BASE: &str =
    "https://huggingface.co/handy-computer/Nemotron-3-Diarization-gguf/resolve/dfb4385f5adcd8a108821404b787dbf3835b4590";

const DIARIZATION_NEMOTRON_FILES: &[FileSpec] = &[FileSpec {
    name: "Nemotron-3-Diarization-Q8_0.gguf",
    size: 108_664_384,
    sha256: "8bb6dbb3de10c94f2b413e83e0219f6a7c4a86e3a9be3074e2b46e17b9770028",
    in_exe: false,
}];

/// Punctuation/truecase ONNX models (#748): optional packages, downloaded on
/// request from pinned HuggingFace revisions.
const PUNCT_RUPUNCT_BASE: &str =
    "https://huggingface.co/IcPlus/rupunct-onnx/resolve/16ffd26e0470a2fda10532205d517dee7771e262";

const PUNCT_RUPUNCT_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model.onnx",
        size: 711_199_710,
        sha256: "d08e8bf5f3c66cbf642d2853eb23e1c9d8f690f996b3b232c5ae52f5675af836",
        in_exe: false,
    },
    FileSpec {
        name: "tokenizer.json",
        size: 3_714_603,
        sha256: "3f4935f69ec3015a91a948e8e54e59aa61842dd2391be0714a6dfa673c7fb2fc",
        in_exe: false,
    },
    FileSpec {
        name: "id2label.json",
        size: 821,
        sha256: "823f9f1ca3748a1c66431225e7195094699f49412f8f6ef0280e3474580491e4",
        in_exe: false,
    },
];

const PUNCT_MMBERT_SMALL_BASE: &str =
    "https://huggingface.co/ibrahima2222/mmbert-punctuation-truecase-small/resolve/a23840c4390773bd5579b36c4d1d60e6b4e779f3";

const PUNCT_MMBERT_SMALL_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model_quantized.onnx",
        size: 268_388_483,
        sha256: "60c90aa54609df0d224fd52384b3e256a1253f6325043722b721e932b2b8092a",
        in_exe: false,
    },
    FileSpec {
        name: "tokenizer.json",
        size: 34_363_188,
        sha256: "609d8f4c067cd3950f88594c5a802616cea245823836ef5848ee4fc40aab5b6f",
        in_exe: false,
    },
    FileSpec {
        name: "config.json",
        size: 2_229,
        sha256: "0f090aea3bd50e3789916af4990381313bb63b91f20c82a286adeb4d3d450bed",
        in_exe: false,
    },
];

const PUNCT_MMBERT_BASE_BASE: &str =
    "https://huggingface.co/Horizon-Labs/multilingual-punctuation-truecase-base/resolve/288d359749be924d2a8e296695196d2055d5bad6";

const PUNCT_MMBERT_BASE_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model_quantized.onnx",
        size: 641_174_117,
        sha256: "71d561e170349a3e6846d410ed6356063fe59a3f5837c1d935d04b58c141b85e",
        in_exe: false,
    },
    FileSpec {
        name: "tokenizer.json",
        size: 34_363_286,
        sha256: "f34b44a6dc8a0eef651bfa10e8325057530152606a69d9c3b6ae02efb1558f0a",
        in_exe: false,
    },
    FileSpec {
        name: "config.json",
        size: 2_692,
        sha256: "645272cc07134a14b928e9e00f22c21a514171321c9004ad66e0da28ab4dce93",
        in_exe: false,
    },
];

const PUNCT_EMPIRIOLABS_BASE: &str =
    "https://huggingface.co/empiriolabsai/punctuation-restoration/resolve/554a398bc0d2523b4f5ae1456be6a0529a8239ae";

const PUNCT_EMPIRIOLABS_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model_quantized.onnx",
        size: 369_440_100,
        sha256: "ee83ddad35e8fdb1e5f7dca734bc17d9739d73005f4fee1722c6e04f64fdd4b7",
        in_exe: false,
    },
    FileSpec {
        name: "tokenizer.json",
        size: 34_363_188,
        sha256: "609d8f4c067cd3950f88594c5a802616cea245823836ef5848ee4fc40aab5b6f",
        in_exe: false,
    },
    FileSpec {
        name: "config.json",
        size: 1_677,
        sha256: "f4f4a375f33452a63ddc0419665c6dd695c6b2e6eeb8bdebd2589eba4e43e71b",
        in_exe: false,
    },
];

fn punct_rupunct_installed_status() -> bool {
    package_installed(&PUNCT_RUPUNCT_PACKAGE)
}

fn punct_mmbert_small_installed_status() -> bool {
    package_installed(&PUNCT_MMBERT_SMALL_PACKAGE)
}

fn punct_mmbert_base_installed_status() -> bool {
    package_installed(&PUNCT_MMBERT_BASE_PACKAGE)
}

fn punct_empiriolabs_installed_status() -> bool {
    package_installed(&PUNCT_EMPIRIOLABS_PACKAGE)
}

/// Directory of an installed and verified punctuation package (#748); `None`
/// when the component is not installed or any file changed since install.
pub(crate) fn punctuation_package_dir(id: &str) -> Option<PathBuf> {
    let package = match id {
        "punct-rupunct" => &PUNCT_RUPUNCT_PACKAGE,
        "punct-mmbert-small" => &PUNCT_MMBERT_SMALL_PACKAGE,
        "punct-mmbert-base" => &PUNCT_MMBERT_BASE_PACKAGE,
        "punct-empiriolabs" => &PUNCT_EMPIRIOLABS_PACKAGE,
        _ => return None,
    };
    if !package_verified(package) {
        return None;
    }
    file_dest(package, &package.files[0])?
        .parent()
        .map(Path::to_path_buf)
}

const NLLB_FILES: &[FileSpec] = &[
    FileSpec {
        name: "model.bin",
        size: 622_595_991,
        sha256: "ed1beaf75134de7505315a5223162f56acff397eff6b50638a500d3936fe707b",
        in_exe: false,
    },
    FileSpec {
        name: "config.json",
        size: 159,
        sha256: "0c2f6fa2057c7264d052fb4a62ba3476eeae70487acddfa8e779a53a00cbf44c",
        in_exe: false,
    },
    FileSpec {
        name: "sentencepiece.bpe.model",
        size: 4_852_054,
        sha256: "14bb8dfb35c0ffdea7bc01e56cea38b9e3d5efcdcb9c251d6b40538e1aab555a",
        in_exe: false,
    },
    FileSpec {
        name: "shared_vocabulary.txt",
        size: 2_568_098,
        sha256: "a132a83330f45514c2476eb81d1d69b3c41762264d16ce0a7ea982e5d6c728e5",
        in_exe: false,
    },
    FileSpec {
        name: "source.spm",
        size: 4_852_054,
        sha256: "14bb8dfb35c0ffdea7bc01e56cea38b9e3d5efcdcb9c251d6b40538e1aab555a",
        in_exe: false,
    },
    FileSpec {
        name: "target.spm",
        size: 4_852_054,
        sha256: "14bb8dfb35c0ffdea7bc01e56cea38b9e3d5efcdcb9c251d6b40538e1aab555a",
        in_exe: false,
    },
];

fn no_system() -> bool {
    false
}

fn cuda_backend_installed_status() -> bool {
    package_installed(&CUDA_BACKEND_PACKAGE)
}

fn cuda_runtime_installed_status() -> bool {
    package_installed(&CUDA_RUNTIME_PACKAGE)
}

fn vulkan_backend_installed_status() -> bool {
    package_installed(&VULKAN_BACKEND_PACKAGE)
}

fn vulkan_loader_installed_status() -> bool {
    package_installed(&VULKAN_LOADER_PACKAGE)
}

fn opus_mt_installed_status() -> bool {
    package_installed(&OPUS_MT_PACKAGE)
}

fn m2m100_installed_status() -> bool {
    package_installed(&M2M100_PACKAGE)
}

fn mt_worker_installed_status() -> bool {
    package_installed(&MT_WORKER_PACKAGE)
}

fn vad_installed_status() -> bool {
    package_installed(&VAD_PACKAGE)
}

fn diarization_installed_status() -> bool {
    package_installed(&DIARIZATION_PACKAGE)
}

fn nemotron_diarization_installed_status() -> bool {
    package_installed(&DIARIZATION_NEMOTRON_PACKAGE)
}

/// Path to the verified Sortformer GGUF, or `None` when the component is not
/// installed or a byte changed since install (#402).
pub(crate) fn diarization_model_path() -> Option<PathBuf> {
    if !package_verified(&DIARIZATION_PACKAGE) {
        return None;
    }
    file_dest(&DIARIZATION_PACKAGE, &DIARIZATION_PACKAGE.files[0])
}

/// Path to the verified Nemotron-3 Diarization GGUF, or `None` when the
/// component is not installed or a byte changed since install (#748).
pub(crate) fn nemotron_diarization_model_path() -> Option<PathBuf> {
    if !package_verified(&DIARIZATION_NEMOTRON_PACKAGE) {
        return None;
    }
    file_dest(
        &DIARIZATION_NEMOTRON_PACKAGE,
        &DIARIZATION_NEMOTRON_PACKAGE.files[0],
    )
}

fn nllb_installed_status() -> bool {
    package_installed(&NLLB_PACKAGE)
}

static CUDA_BACKEND_PACKAGE: PackageDef = PackageDef {
    id: "cuda-backend",
    name: "NVIDIA CUDA backend",
    description:
        "Loadable ggml CUDA backend (sm_89). Requires CUDA runtime or NVIDIA CUDA Toolkit.",
    version: "0.1.54",
    dir: "cuda-backend",
    base_url: COMPONENTS_BASE,
    files: CUDA_BACKEND_FILES,
    platform: PackagePlatform::Windows,
    system: no_system,
    installed: cuda_backend_installed_status,
};

static CUDA_RUNTIME_PACKAGE: PackageDef = PackageDef {
    id: "cuda-runtime",
    name: "NVIDIA CUDA runtime",
    description:
        "CUDA runtime libraries (cudart/cublas). Not needed if the CUDA Toolkit is installed.",
    version: "13.5",
    dir: "cuda",
    base_url: COMPONENTS_BASE,
    files: CUDA_RUNTIME_FILES,
    platform: PackagePlatform::Windows,
    system: crate::cuda_system_present,
    installed: cuda_runtime_installed_status,
};

static VULKAN_BACKEND_PACKAGE: PackageDef = PackageDef {
    id: "vulkan-backend",
    name: "Vulkan backend",
    description: "Loadable ggml Vulkan backend. Requires a Vulkan loader/driver.",
    version: "0.2.8",
    dir: "vulkan-backend",
    base_url: COMPONENTS_BASE,
    files: VULKAN_BACKEND_FILES,
    platform: PackagePlatform::WindowsLinux,
    system: no_system,
    installed: vulkan_backend_installed_status,
};

static VULKAN_LOADER_PACKAGE: PackageDef = PackageDef {
    id: "vulkan-loader",
    name: "Vulkan loader",
    description: "Khronos Vulkan loader. Usually installed with the GPU driver.",
    version: "1.4",
    dir: "vulkan",
    base_url: COMPONENTS_BASE,
    files: VULKAN_LOADER_FILES,
    platform: PackagePlatform::Windows,
    system: crate::vulkan_system_present,
    installed: vulkan_loader_installed_status,
};

static OPUS_MT_PACKAGE: PackageDef = PackageDef {
    id: "mt-opus-ru-en",
    name: "OPUS-MT Russian → English",
    description: "Local CTranslate2 OPUS-MT model (Helsinki-NLP, CC-BY-4.0) for one language pair (~80 MB). Requires the translation worker.",
    version: "1.0",
    dir: "mt/opus-mt-ru-en",
    base_url: COMPONENTS_BASE,
    files: OPUS_MT_FILES,
    platform: PackagePlatform::Desktop,
    system: no_system,
    installed: opus_mt_installed_status,
};

static M2M100_PACKAGE: PackageDef = PackageDef {
    id: "mt-m2m100",
    name: "M2M100 418M (all languages)",
    description: "Local CTranslate2 M2M100 int8 model for any-to-any translation (~491 MB, MIT). Requires the translation worker.",
    version: "1.0",
    dir: "mt/m2m100",
    base_url: COMPONENTS_BASE,
    files: M2M100_FILES,
    platform: PackagePlatform::Desktop,
    system: no_system,
    installed: m2m100_installed_status,
};

static MT_WORKER_PACKAGE: PackageDef = PackageDef {
    id: "mt-worker",
    name: "Local translation engine",
    description:
        "CTranslate2 translation worker (~6 MB). Install a model package below after this.",
    version: "1.0",
    dir: "mt/worker",
    base_url: COMPONENTS_BASE,
    files: MT_WORKER_FILES,
    platform: PackagePlatform::Desktop,
    system: no_system,
    installed: mt_worker_installed_status,
};

static NLLB_PACKAGE: PackageDef = PackageDef {
    id: "mt-nllb",
    name: "NLLB-200 600M (200 languages, non-commercial)",
    description: "Optional NLLB-200 distilled 600M int8 model (~623 MB). CC-BY-NC-4.0: non-commercial use only.",
    version: "1.0",
    dir: "mt/nllb",
    base_url: COMPONENTS_BASE,
    files: NLLB_FILES,
    platform: PackagePlatform::Desktop,
    system: no_system,
    installed: nllb_installed_status,
};

static VAD_PACKAGE: PackageDef = PackageDef {
    id: "silero-vad",
    name: "Silero VAD",
    description: "Neural voice activity detection (~1.2 MB). Improves phrase boundaries and reduces false speech.",
    version: "6.2",
    dir: "vad",
    base_url: COMPONENTS_BASE,
    files: VAD_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: vad_installed_status,
};

static DIARIZATION_PACKAGE: PackageDef = PackageDef {
    id: "diarization-sortformer",
    name: "Speaker diarization (experimental)",
    description: "Local speaker labels for transcribed files: up to 4 voices (~139 MB). NVIDIA Sortformer Q8_0 under the NVIDIA Open Model License; downloaded from HuggingFace on request.",
    version: "2.1",
    dir: "diarization",
    base_url: DIARIZATION_BASE,
    files: DIARIZATION_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: diarization_installed_status,
};

static DIARIZATION_NEMOTRON_PACKAGE: PackageDef = PackageDef {
    id: "diarization-nemotron",
    name: "Speaker diarization, 8 voices (experimental)",
    description: "Local speaker labels for transcribed files and meetings: up to 8 voices (~108 MB). NVIDIA Nemotron-3 Diarization Q8_0 under the OpenMDW-1.1 license; downloaded from HuggingFace on request.",
    version: "1.0",
    dir: "diarization-nemotron",
    base_url: DIARIZATION_NEMOTRON_BASE,
    files: DIARIZATION_NEMOTRON_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: nemotron_diarization_installed_status,
};

static PACKAGES: &[&PackageDef] = &[
    &CUDA_BACKEND_PACKAGE,
    &CUDA_RUNTIME_PACKAGE,
    &VULKAN_BACKEND_PACKAGE,
    &VULKAN_LOADER_PACKAGE,
    &MT_WORKER_PACKAGE,
    &OPUS_MT_PACKAGE,
    &M2M100_PACKAGE,
    &NLLB_PACKAGE,
    &VAD_PACKAGE,
    &DIARIZATION_PACKAGE,
    &DIARIZATION_NEMOTRON_PACKAGE,
    &PUNCT_RUPUNCT_PACKAGE,
    &PUNCT_MMBERT_SMALL_PACKAGE,
    &PUNCT_MMBERT_BASE_PACKAGE,
    &PUNCT_EMPIRIOLABS_PACKAGE,
];

static PUNCT_RUPUNCT_PACKAGE: PackageDef = PackageDef {
    id: "punct-rupunct",
    name: "Punctuation restore: RUPunct (Russian, experimental)",
    description: "Restores punctuation and capitalization for Russian transcripts without marks (~711 MB). RUPunct_big ONNX, MIT license; downloaded from HuggingFace on request.",
    version: "1.0",
    dir: "punct-rupunct",
    base_url: PUNCT_RUPUNCT_BASE,
    files: PUNCT_RUPUNCT_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: punct_rupunct_installed_status,
};

static PUNCT_MMBERT_SMALL_PACKAGE: PackageDef = PackageDef {
    id: "punct-mmbert-small",
    name: "Punctuation restore: mmBERT small (experimental)",
    description: "Restores punctuation and capitalization for 20+ languages, including Russian and English (~268 MB). mmBERT-small INT8 ONNX, Apache-2.0; downloaded from HuggingFace on request.",
    version: "1.0",
    dir: "punct-mmbert-small",
    base_url: PUNCT_MMBERT_SMALL_BASE,
    files: PUNCT_MMBERT_SMALL_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: punct_mmbert_small_installed_status,
};

static PUNCT_MMBERT_BASE_PACKAGE: PackageDef = PackageDef {
    id: "punct-mmbert-base",
    name: "Punctuation restore: mmBERT base (experimental)",
    description: "Restores punctuation and capitalization for 20+ languages on the larger mmBERT base model (~641 MB). Apache-2.0; downloaded from HuggingFace on request.",
    version: "1.0",
    dir: "punct-mmbert-base",
    base_url: PUNCT_MMBERT_BASE_BASE,
    files: PUNCT_MMBERT_BASE_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: punct_mmbert_base_installed_status,
};

static PUNCT_EMPIRIOLABS_PACKAGE: PackageDef = PackageDef {
    id: "punct-empiriolabs",
    name: "Punctuation restore: empiriolabs (experimental)",
    description: "Restores punctuation and capitalization for 25 languages, including Russian, English and Ukrainian (~369 MB). Apache-2.0; downloaded from HuggingFace on request.",
    version: "1.0",
    dir: "punct-empiriolabs",
    base_url: PUNCT_EMPIRIOLABS_BASE,
    files: PUNCT_EMPIRIOLABS_FILES,
    platform: PackagePlatform::All,
    system: no_system,
    installed: punct_empiriolabs_installed_status,
};

#[derive(Default)]
pub struct RuntimePackagesManager {
    cancels: Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>,
    progress: Mutex<std::collections::HashMap<String, u64>>,
}

#[derive(Serialize, Clone)]
pub struct RuntimePackageStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub size: u64,
    pub installed: bool,
    pub system: bool,
    pub downloading: bool,
    pub downloaded_bytes: u64,
    /// GPU/driver incompatibility reason shown before download (#reported on
    /// GTX 980 Ti / driver 566.36); None when the package is allowed.
    pub blocked_reason: Option<String>,
    /// Any managed file or `.partial` exists, so Remove stays reachable even
    /// when a download failed or was blocked mid-way.
    pub has_files: bool,
}

fn package_dir(def: &PackageDef) -> Option<PathBuf> {
    crate::paths::runtime_dir().map(|p| p.join(def.dir))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
}

/// Directory the ggml dynamic loader scans for backend modules. Windows keeps
/// them next to the executable; Linux installs them under the user-writable
/// runtime directory because `.deb`/AppImage install locations are read-only.
pub(crate) fn backend_module_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        exe_dir()
    }
    #[cfg(not(windows))]
    {
        crate::paths::runtime_dir().map(|p| p.join("backends"))
    }
}

fn file_dest(def: &PackageDef, spec: &FileSpec) -> Option<PathBuf> {
    let dir = if spec.in_exe {
        backend_module_dir()?
    } else {
        package_dir(def)?
    };
    Some(dir.join(spec.name))
}

#[cfg(unix)]
fn ensure_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.mode() & 0o111 != 0o111 {
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

#[cfg(not(unix))]
fn ensure_executable(_path: &Path) {}

/// Files whose SHA-256 matched in this process, keyed by path and stamped
/// with (size, mtime). Status calls stay cheap; the first use of an installed
/// package pays for one verification pass.
static VERIFIED_FILES: Mutex<Option<HashMap<PathBuf, (u64, u128)>>> = Mutex::new(None);

fn file_verified(path: &Path, size: u64, sha256: &str) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != size {
        return false;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    if let Ok(mut cache) = VERIFIED_FILES.lock() {
        let map = cache.get_or_insert_with(HashMap::new);
        if map.get(path) == Some(&(size, mtime)) {
            return true;
        }
        if let Ok(hash) = sha256_file(path) {
            if hash == sha256 {
                map.insert(path.to_path_buf(), (size, mtime));
                return true;
            }
            log::warn!(
                "runtime package {}: hash mismatch ({hash}); treating as damaged",
                path.display()
            );
        }
    }
    false
}

/// Status check uses the same SHA-256 verification as runtime use. The hash
/// result is cached, so the first Components open pays for one pass and later
/// calls are cheap; a same-size corrupted file is no longer reported installed.
fn package_installed(def: &PackageDef) -> bool {
    package_verified(def)
}

/// Full SHA-256 verification used before loading a runtime DLL or model.
fn package_verified(def: &PackageDef) -> bool {
    def.files.iter().all(|f| {
        file_dest(def, f)
            .map(|p| file_verified(&p, f.size, f.sha256))
            .unwrap_or(false)
    })
}

/// Verify a dynamic ggml backend module against the component manifest before
/// letting the loader register it. A module without a manifest entry is not
/// trusted.
pub(crate) fn backend_module_verified(name: &str, path: &Path) -> bool {
    for def in platform_packages() {
        for f in def.files {
            if f.name.eq_ignore_ascii_case(name) {
                return file_verified(path, f.size, f.sha256);
            }
        }
    }
    false
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn cuda_dir() -> Option<PathBuf> {
    package_dir(&CUDA_RUNTIME_PACKAGE)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn vulkan_dir() -> Option<PathBuf> {
    package_dir(&VULKAN_LOADER_PACKAGE)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn cuda_installed() -> bool {
    package_verified(&CUDA_RUNTIME_PACKAGE)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn vulkan_installed() -> bool {
    package_verified(&VULKAN_LOADER_PACKAGE)
}

fn total_size(def: &PackageDef) -> u64 {
    def.files.iter().map(|f| f.size).sum()
}

fn package_has_any_files(def: &PackageDef) -> bool {
    def.files.iter().any(|spec| {
        let Some(path) = file_dest(def, spec) else {
            return false;
        };
        if path.exists() {
            return true;
        }
        path.parent()
            .map(|dir| dir.join(format!("{}.partial", spec.name)).exists())
            .unwrap_or(false)
    })
}

/// Preflight GPU/driver check for packages that only run on CUDA 13 capable
/// hardware. Runs before any directory is created or byte downloaded.
fn compatibility_block_reason(def: &PackageDef) -> Option<String> {
    match def.id {
        "cuda-runtime" => crate::cuda_compat::runtime_block_reason(),
        "cuda-backend" => crate::cuda_compat::backend_block_reason(),
        _ => None,
    }
}

fn status(def: &PackageDef, mgr: &RuntimePackagesManager) -> RuntimePackageStatus {
    let downloading = mgr
        .cancels
        .lock()
        .map(|c| c.contains_key(def.id))
        .unwrap_or(false);
    let downloaded_bytes = mgr
        .progress
        .lock()
        .ok()
        .and_then(|p| p.get(def.id).copied())
        .unwrap_or(0);
    let system = (def.system)();
    let blocked_reason = if system {
        None
    } else {
        compatibility_block_reason(def)
    };
    RuntimePackageStatus {
        id: def.id.into(),
        name: def.name.into(),
        description: def.description.into(),
        version: def.version.into(),
        size: total_size(def),
        installed: (def.installed)(),
        system,
        downloading,
        downloaded_bytes,
        blocked_reason,
        has_files: package_has_any_files(def),
    }
}

/// Packages that can actually run on this target. Platform-specific binaries
/// are filtered by `PackagePlatform`, so Linux never offers Windows DLLs and
/// macOS is not offered desktop components it has no build for.
fn platform_packages() -> Vec<&'static PackageDef> {
    PACKAGES
        .iter()
        .copied()
        .filter(|p| p.platform.supported())
        .collect()
}

fn find_package(id: &str) -> Option<&'static PackageDef> {
    platform_packages().into_iter().find(|p| p.id == id)
}

/// Verification hashes every installed package file, so the work runs on the
/// blocking pool: a synchronous command would run it on the UI thread, whose
/// stack is small and which must not wait on file I/O.
#[tauri::command]
pub async fn list_runtime_packages(app: tauri::AppHandle) -> Vec<RuntimePackageStatus> {
    tauri::async_runtime::spawn_blocking(move || {
        let mgr = app.state::<RuntimePackagesManager>();
        platform_packages()
            .into_iter()
            .map(|p| status(p, &mgr))
            .collect()
    })
    .await
    .unwrap_or_default()
}

fn progress(app: &tauri::AppHandle, id: &str, done: u64, total: u64) {
    let mgr = app.state::<RuntimePackagesManager>();
    if let Ok(mut p) = mgr.progress.lock() {
        p.insert(id.to_string(), done);
    }
    let _ = app.emit(
        "runtime-package-progress",
        serde_json::json!({"id": id, "downloaded": done, "total": total}),
    );
}

/// Parse `Content-Range: bytes <start>-<end>/<total|*>` into its parts.
fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let header = header.trim();
    let rest = header.strip_prefix("bytes ")?;
    let (range, total) = rest.trim().split_once('/')?;
    let (first, last) = range.split_once('-')?;
    let first = first.trim().parse::<u64>().ok()?;
    let last = last.trim().parse::<u64>().ok()?;
    if last < first {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        total => Some(total.parse::<u64>().ok()?),
    };
    Some((first, last, total))
}

/// Check that a resume starts exactly at `start` and matches the pinned
/// size (#733).
pub(crate) fn content_range_matches(header: &str, start: u64, expected_total: u64) -> bool {
    match parse_content_range(header) {
        Some((first, _, total)) => {
            first == start && total.is_none_or(|total| total == expected_total)
        }
        None => false,
    }
}

/// Check that a resume starts exactly at `start` where the total size is not
/// pinned (custom model endpoints, #733).
pub(crate) fn content_range_starts_at(header: &str, start: u64) -> bool {
    parse_content_range(header).is_some_and(|(first, _, _)| first == start)
}

fn download_file(
    app: &tauri::AppHandle,
    id: &str,
    dir: &Path,
    base_url: &str,
    spec: &FileSpec,
    base_done: u64,
    total: u64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let final_path = dir.join(spec.name);
    let partial = dir.join(format!("{}.partial", spec.name));
    if final_path.is_file()
        && std::fs::metadata(&final_path)
            .map(|m| m.len() == spec.size)
            .unwrap_or(false)
    {
        match sha256_file(&final_path) {
            Ok(hash) if hash == spec.sha256 => {
                if id == "mt-worker" {
                    ensure_executable(&final_path);
                }
                progress(app, id, base_done + spec.size, total);
                return Ok(());
            }
            Ok(hash) => {
                log::warn!(
                    "runtime package {}: hash mismatch ({hash}); reinstalling",
                    spec.name
                );
                let _ = std::fs::remove_file(&final_path);
            }
            Err(e) => {
                log::warn!(
                    "runtime package {}: hash failed ({e}); reinstalling",
                    spec.name
                );
                let _ = std::fs::remove_file(&final_path);
            }
        }
    }
    let mut start = if partial.exists() {
        std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };
    if start >= spec.size {
        std::fs::remove_file(&partial).ok();
        start = 0;
    }
    let mut throttle =
        crate::download_throttle::Throttle::from_settings(&crate::settings::load(app));
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .build(),
    );
    let urls = package_urls(base_url, id, spec.name, spec.sha256);
    let mut response = None;
    let mut complete_on_disk = false;
    for attempt in 0..=1 {
        let mut last_error = String::new();
        let mut restart_from_zero = false;
        for (index, url) in urls.iter().enumerate() {
            let resp = match crate::egress::request_with_safe_redirects(
                &agent,
                url,
                crate::egress::Mode::ModelDownload,
                false,
                Some(start),
            ) {
                Ok((resp, _)) => resp,
                Err(e) => return Err(format!("request {}: {e}", spec.name)),
            };
            let status = resp.status().as_u16();
            if status == 416 {
                // The server cannot serve from `start`: if the partial file
                // already holds the whole pinned file it is complete, else
                // start over from zero (#733).
                let current = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
                if current == spec.size {
                    complete_on_disk = true;
                    break;
                }
                let _ = std::fs::remove_file(&partial);
                restart_from_zero = true;
                break;
            }
            if status == 200 || status == 206 {
                if status == 206 && start > 0 {
                    let header = resp
                        .headers()
                        .get("content-range")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or("");
                    if !content_range_matches(header, start, spec.size) {
                        log::warn!(
                            "runtime package {}: unexpected Content-Range '{header}' for offset {start}; restarting",
                            spec.name
                        );
                        let _ = std::fs::remove_file(&partial);
                        restart_from_zero = true;
                        break;
                    }
                } else if status == 200 {
                    start = 0;
                }
                if let Some(length) = resp
                    .headers()
                    .get("content-length")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                {
                    let expected = if status == 206 {
                        start.saturating_add(length)
                    } else {
                        length
                    };
                    if expected > spec.size {
                        let _ = std::fs::remove_file(&partial);
                        return Err(format!(
                            "{}: server reports {expected} bytes, pinned size is {}",
                            spec.name, spec.size
                        ));
                    }
                }
                response = Some(resp);
                break;
            }
            last_error = format!("{}: HTTP {status}", spec.name);
            if (status == 404 || status == 403) && index + 1 < urls.len() {
                log::info!(
                    "runtime package {}: {} is unavailable; trying the verified compatibility URL",
                    spec.name,
                    url
                );
                continue;
            }
            return Err(last_error);
        }
        if complete_on_disk || response.is_some() {
            break;
        }
        if restart_from_zero && attempt == 0 {
            start = 0;
            continue;
        }
        return Err(if last_error.is_empty() {
            format!("{}: download failed", spec.name)
        } else {
            last_error
        });
    }
    if !complete_on_disk {
        let resp = response.ok_or_else(|| format!("{}: download failed", spec.name))?;
        use std::io::Read as _;
        let mut reader = resp.into_body().into_reader();
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(start == 0)
            .open(&partial)
            .map_err(|e| format!("open partial: {e}"))?;
        if start > 0 {
            file.seek(std::io::SeekFrom::Start(start))
                .map_err(|e| format!("seek: {e}"))?;
        }
        let mut buf = [0u8; 64 * 1024];
        let mut written = start;
        let mut next_emit = written.saturating_add(2_000_000);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let n = reader.read(&mut buf).map_err(|e| format!("read: {e}"))?;
            if n == 0 {
                break;
            }
            if written.saturating_add(n as u64) > spec.size {
                drop(file);
                let _ = std::fs::remove_file(&partial);
                return Err(format!(
                    "{}: download exceeds the pinned size of {} bytes",
                    spec.name, spec.size
                ));
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("write: {e}"))?;
            written += n as u64;
            if let Some(limit) = throttle.as_mut() {
                limit.throttle(n as u64);
            }
            if written >= next_emit {
                next_emit = written.saturating_add(2_000_000);
                progress(app, id, base_done + written, total);
            }
        }
        drop(file);
    }
    let actual = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
    if actual != spec.size {
        return Err(format!(
            "{}: size mismatch got {actual}, expected {}",
            spec.name, spec.size
        ));
    }
    progress(app, id, base_done + spec.size, total);
    let hash = sha256_file(&partial)?;
    if hash != spec.sha256 {
        std::fs::remove_file(&partial).ok();
        return Err(format!("{}: sha256 mismatch", spec.name));
    }
    std::fs::rename(&partial, &final_path).map_err(|e| format!("finalize: {e}"))?;
    if id == "mt-worker" {
        ensure_executable(&final_path);
    }
    Ok(())
}

fn install_package(
    app: &tauri::AppHandle,
    def: &PackageDef,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    if let Some(reason) = compatibility_block_reason(def) {
        return Err(reason);
    }
    let runtime_dir =
        package_dir(def).ok_or_else(|| "platform data directory is not available".to_string())?;
    std::fs::create_dir_all(&runtime_dir).map_err(|e| format!("create runtime dir: {e}"))?;
    let total = total_size(def);
    let mut done = 0u64;
    for spec in def.files {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let dest = file_dest(def, spec)
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .ok_or_else(|| "runtime destination directory is not available".to_string())?;
        std::fs::create_dir_all(&dest).map_err(|e| format!("create runtime dir: {e}"))?;
        download_file(app, def.id, &dest, def.base_url, spec, done, total, &cancel)?;
        done += spec.size;
    }
    let marker = runtime_dir.join("installed.json");
    let files: serde_json::Map<String, serde_json::Value> = def
        .files
        .iter()
        .map(|f| {
            (
                f.name.to_string(),
                serde_json::json!({"size": f.size, "sha256": f.sha256}),
            )
        })
        .collect();
    let _ = std::fs::write(
        marker,
        serde_json::json!({
            "version": def.version,
            "files": files,
            "installed_at": SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        })
        .to_string(),
    );
    progress(app, def.id, total, total);
    Ok(())
}

#[tauri::command]
pub fn install_runtime_package(
    app: tauri::AppHandle,
    window: tauri::Window,
    mgr: tauri::State<'_, RuntimePackagesManager>,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let def = find_package(&id).ok_or_else(|| format!("unknown runtime package: {id}"))?;
    if let Some(reason) = compatibility_block_reason(def) {
        return Err(reason);
    }
    let cancel = {
        let mut cancels = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
        if cancels.contains_key(def.id) {
            return Err("already downloading".into());
        }
        let flag = Arc::new(AtomicBool::new(false));
        cancels.insert(def.id.into(), Arc::clone(&flag));
        flag
    };
    let app2 = app.clone();
    std::thread::spawn(move || {
        let res = install_package(&app2, def, Arc::clone(&cancel));
        let mgr = app2.state::<RuntimePackagesManager>();
        if let Ok(mut c) = mgr.cancels.lock() {
            c.remove(def.id);
        }
        if let Ok(mut p) = mgr.progress.lock() {
            p.remove(def.id);
        }
        let _ = app2.emit("runtime-packages-refresh", ());
        match res {
            Ok(()) => {
                let _ = app2.emit("runtime-package-done", serde_json::json!({"id": def.id}));
            }
            Err(e) => {
                log::error!("runtime package {} failed: {e}", def.id);
                let _ = app2.emit(
                    "runtime-package-error",
                    serde_json::json!({"id": def.id, "msg": e}),
                );
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn cancel_runtime_package(
    window: tauri::Window,
    mgr: tauri::State<'_, RuntimePackagesManager>,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let cancels = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
    match cancels.get(&id) {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        }
        None => Err("not downloading".into()),
    }
}

#[tauri::command]
pub fn remove_runtime_package(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let def = find_package(&id).ok_or_else(|| format!("unknown runtime package: {id}"))?;
    for spec in def.files {
        if let Some(path) = file_dest(def, spec) {
            if path.exists() {
                std::fs::remove_file(&path)
                    .map_err(|e| format!("remove runtime (restart VoiceDeck and retry): {e}"))?;
            }
            if let Some(parent) = path.parent() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    let _ = std::fs::remove_file(parent.join(format!("{name}.partial")));
                }
            }
        }
    }
    if let Some(dir) = package_dir(def) {
        let _ = std::fs::remove_dir_all(dir);
    }
    let _ = app.emit("runtime-packages-refresh", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn content_range_must_match_the_resume_offset_and_total() {
        // #733: a resume only appends when the server confirms the offset
        // and the pinned total; anything else restarts from zero.
        assert!(super::content_range_matches(
            "bytes 100-199/1000",
            100,
            1000
        ));
        assert!(super::content_range_matches("bytes 0-9/*", 0, 1000));
        assert!(!super::content_range_matches(
            "bytes 50-199/1000",
            100,
            1000
        ));
        assert!(!super::content_range_matches(
            "bytes 100-199/999",
            100,
            1000
        ));
        assert!(!super::content_range_matches(
            "bytes 100-99/1000",
            100,
            1000
        ));
        assert!(!super::content_range_matches(
            "items 100-199/1000",
            100,
            1000
        ));
        assert!(!super::content_range_matches("", 100, 1000));
    }

    #[test]
    fn content_range_starts_at_ignores_the_total_for_custom_endpoints() {
        use super::content_range_starts_at;
        assert!(content_range_starts_at("bytes 100-199/1000", 100));
        assert!(content_range_starts_at("bytes 100-199/*", 100));
        assert!(!content_range_starts_at("bytes 50-199/1000", 100));
        assert!(!content_range_starts_at("bytes 100-99/1000", 100));
        assert!(!content_range_starts_at("", 100));
    }

    #[test]
    fn every_resumable_download_checks_content_range_and_416() {
        // #733: model downloads and the local LLM runtime download treat a
        // shifted Content-Range and a 416 like runtime_packages.rs does:
        // the partial is dropped and the file restarts from zero once.
        for (file, text) in [
            ("models.rs", include_str!("models.rs")),
            ("local_llm.rs", include_str!("local_llm.rs")),
        ] {
            assert!(text.contains("status == 416"), "{file}: no 416 branch");
            assert!(
                text.contains("content-range"),
                "{file}: Content-Range is not checked"
            );
            assert!(
                text.contains("restarting from zero"),
                "{file}: no restart from zero"
            );
        }
    }

    use super::{
        package_url, package_urls, platform_packages, release_asset_name, translate_worker_sha256,
        COMPONENTS_BASE, DIARIZATION_BASE, DIARIZATION_FILES,
    };

    #[test]
    fn package_urls_respect_external_and_components_bases() {
        let sha = "a".repeat(64);
        let components = package_url(
            COMPONENTS_BASE,
            "silero-vad",
            "silero-vad-v6.2-F32.gguf",
            &sha,
        );
        assert_eq!(
            components,
            format!(
                "https://files.voicedeck.dev/components-v1/silero-vad__silero-vad-v6.2-F32.gguf__{sha}"
            )
        );
        let other_sha = "b".repeat(64);
        assert_ne!(
            components,
            package_url(
                COMPONENTS_BASE,
                "silero-vad",
                "silero-vad-v6.2-F32.gguf",
                &other_sha
            ),
            "different bytes must publish a different immutable URL"
        );
        let diarization = package_url(
            DIARIZATION_BASE,
            "diarization-sortformer",
            DIARIZATION_FILES[0].name,
            DIARIZATION_FILES[0].sha256,
        );
        assert!(diarization.starts_with("https://huggingface.co/handy-computer/"));
        assert!(diarization.ends_with("/diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf"));
        assert!(!diarization.contains("diarization-sortformer__"));
        assert_eq!(DIARIZATION_FILES[0].sha256.len(), 64);

        let urls = package_urls(
            COMPONENTS_BASE,
            "mt-worker",
            "translate-worker",
            &"e".repeat(64),
        );
        assert_eq!(urls.len(), 2);
        assert_eq!(
            urls[0],
            format!(
                "https://files.voicedeck.dev/components-v1/mt-worker__translate-worker__{}",
                "e".repeat(64)
            )
        );
        assert_eq!(
            urls[1],
            "https://files.voicedeck.dev/components-v1/mt-worker__translate-worker"
        );
        assert_eq!(
            package_urls(
                DIARIZATION_BASE,
                "diarization-sortformer",
                DIARIZATION_FILES[0].name,
                DIARIZATION_FILES[0].sha256,
            )
            .len(),
            1
        );
    }

    #[test]
    fn the_translation_worker_hash_is_pinned() {
        let sha = translate_worker_sha256();
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            assert_eq!(sha.len(), 64);
            assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        assert!(sha.is_empty());
    }

    #[test]
    fn release_asset_names_are_flat_and_unique() {
        let sha = "c".repeat(64);
        assert_eq!(
            release_asset_name("mt-worker", "translate-worker", &sha),
            format!("mt-worker__translate-worker__{sha}")
        );
        assert_eq!(
            release_asset_name("vulkan-backend", "libggml-vulkan.so", &sha),
            format!("vulkan-backend__libggml-vulkan.so__{sha}")
        );
        assert_ne!(
            release_asset_name("mt-worker", "translate-worker", &sha),
            release_asset_name("mt-worker", "translate-worker", &"d".repeat(64))
        );
    }

    #[test]
    fn platform_packages_match_the_target() {
        let ids: Vec<&str> = platform_packages().iter().map(|p| p.id).collect();
        assert!(ids.contains(&"silero-vad"));
        assert!(ids.contains(&"diarization-sortformer"));
        assert!(ids.contains(&"diarization-nemotron"));
        assert!(ids.contains(&"punct-rupunct"));
        assert!(ids.contains(&"punct-mmbert-small"));
        assert!(ids.contains(&"punct-mmbert-base"));
        assert!(ids.contains(&"punct-empiriolabs"));
        #[cfg(windows)]
        {
            assert!(ids.contains(&"cuda-backend"));
            assert!(ids.contains(&"vulkan-backend"));
            assert!(ids.contains(&"mt-worker"));
            assert!(ids.contains(&"mt-opus-ru-en"));
        }
        #[cfg(target_os = "linux")]
        {
            assert!(!ids.contains(&"cuda-backend"));
            assert!(ids.contains(&"vulkan-backend"));
            assert!(!ids.contains(&"vulkan-loader"));
            assert!(ids.contains(&"mt-worker"));
            assert!(ids.contains(&"mt-opus-ru-en"));
            assert!(ids.contains(&"mt-m2m100"));
            assert!(ids.contains(&"mt-nllb"));
        }
        #[cfg(target_os = "macos")]
        {
            assert!(!ids.contains(&"cuda-backend"));
            assert!(!ids.contains(&"vulkan-backend"));
            assert!(!ids.contains(&"vulkan-loader"));
            assert!(ids.contains(&"mt-worker"));
            assert!(ids.contains(&"mt-opus-ru-en"));
            assert!(ids.contains(&"mt-m2m100"));
            assert!(ids.contains(&"mt-nllb"));
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        assert_eq!(
            ids,
            vec![
                "silero-vad",
                "diarization-sortformer",
                "diarization-nemotron",
                "punct-rupunct",
                "punct-mmbert-small",
                "punct-mmbert-base",
                "punct-empiriolabs"
            ]
        );
    }
}
