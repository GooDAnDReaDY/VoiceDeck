//! NVIDIA CUDA compatibility preflight before downloading the large CUDA
//! runtime/backend packages (#569 follow-up, reported on GTX 980 Ti / driver
//! 566.36).
//!
//! CUDA 13 (the runtime shipped in the catalog) requires:
//! - compute capability >= 7.5 (Turing or newer; Maxwell/Pascal/Volta dropped);
//! - NVIDIA driver R580 or newer.
//!
//! The `ggml-cuda.dll` backend package is additionally built for sm_89 (Ada
//! Lovelace), so it can only load on compute capability 8.9.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) const CUDA13_MIN_DRIVER_MAJOR: u32 = 580;
pub(crate) const CUDA13_MIN_COMPUTE: (u32, u32) = (7, 5);
/// `ggml-cuda.dll` in the component catalog contains sm_89 SASS only.
pub(crate) const CUDA_BACKEND_COMPUTE: (u32, u32) = (8, 9);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NvidiaGpu {
    pub name: String,
    pub compute_capability: Option<(u32, u32)>,
    pub driver_version: String,
}

impl NvidiaGpu {
    fn compute_label(&self) -> String {
        match self.compute_capability {
            Some((major, minor)) => format!("{major}.{minor}"),
            None => "unknown".to_string(),
        }
    }
}

pub(crate) fn parse_compute_capability(raw: &str) -> Option<(u32, u32)> {
    let (major, minor) = raw.trim().split_once('.')?;
    Some((major.trim().parse().ok()?, minor.trim().parse().ok()?))
}

pub(crate) fn parse_driver_major(raw: &str) -> Option<u32> {
    raw.trim().split('.').next()?.trim().parse().ok()
}

fn compute_at_least(capability: (u32, u32), minimum: (u32, u32)) -> bool {
    capability >= minimum
}

/// Parse `nvidia-smi --query-gpu=name,compute_cap,driver_version
/// --format=csv,noheader,nounits` rows. Rows without a readable compute
/// capability are kept with `None` so the rejection explains what was seen.
pub(crate) fn parse_gpu_rows(output: &str) -> Vec<NvidiaGpu> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let columns: Vec<&str> = line.split(',').map(str::trim).collect();
            if columns.len() < 3 {
                return None;
            }
            let name = columns[0].trim();
            if name.is_empty() {
                return None;
            }
            Some(NvidiaGpu {
                name: name.to_string(),
                compute_capability: parse_compute_capability(columns[1]),
                driver_version: columns[2].to_string(),
            })
        })
        .collect()
}

fn parse_gpu_rows_without_capability(output: &str) -> Vec<NvidiaGpu> {
    output
        .lines()
        .filter_map(|line| {
            let columns: Vec<&str> = line.split(',').map(str::trim).collect();
            if columns.len() < 2 || columns[0].is_empty() {
                return None;
            }
            Some(NvidiaGpu {
                name: columns[0].to_string(),
                compute_capability: None,
                driver_version: columns[1].to_string(),
            })
        })
        .collect()
}

fn driver_requirement_reason(gpu: &NvidiaGpu) -> Option<String> {
    match parse_driver_major(&gpu.driver_version) {
        Some(major) if major >= CUDA13_MIN_DRIVER_MAJOR => None,
        Some(_) => Some(format!(
            "driver {} is older than {} (CUDA 13 requires R{}+)",
            gpu.driver_version, CUDA13_MIN_DRIVER_MAJOR, CUDA13_MIN_DRIVER_MAJOR
        )),
        None => Some(format!(
            "driver version '{}' is unreadable (CUDA 13 requires R{}+)",
            gpu.driver_version, CUDA13_MIN_DRIVER_MAJOR
        )),
    }
}

fn runtime_gpu_reason(gpu: &NvidiaGpu) -> Option<String> {
    match gpu.compute_capability {
        Some(capability) if compute_at_least(capability, CUDA13_MIN_COMPUTE) => None,
        Some((major, minor)) => Some(format!(
            "{} has compute capability {major}.{minor} (< 7.5; CUDA 13 dropped Maxwell/Pascal/Volta)",
            gpu.name
        )),
        None => Some(format!(
            "{} compute capability is unknown (CUDA 13 needs 7.5 or newer)",
            gpu.name
        )),
    }
}

/// Check whether CUDA 13 runtime libraries can work on one of the detected
/// GPUs. Returns the compatible GPU description or a human-readable reason.
pub(crate) fn runtime_support(gpus: &[NvidiaGpu]) -> Result<String, String> {
    if gpus.is_empty() {
        return Err(format!(
            "No NVIDIA GPU/driver detected (nvidia-smi unavailable). CUDA 13 requires a Turing-or-newer GPU (compute capability 7.5+) and NVIDIA driver R{}+.",
            CUDA13_MIN_DRIVER_MAJOR
        ));
    }
    for gpu in gpus {
        if runtime_gpu_reason(gpu).is_none() && driver_requirement_reason(gpu).is_none() {
            return Ok(format!(
                "{} (compute {}, driver {})",
                gpu.name,
                gpu.compute_label(),
                gpu.driver_version
            ));
        }
    }
    let reasons: Vec<String> = gpus
        .iter()
        .map(|gpu| {
            let mut parts = Vec::new();
            if let Some(reason) = runtime_gpu_reason(gpu) {
                parts.push(reason);
            }
            if let Some(reason) = driver_requirement_reason(gpu) {
                parts.push(reason);
            }
            parts.join("; ")
        })
        .collect();
    Err(format!(
        "CUDA 13 is not supported on this PC: {}",
        reasons.join(" | ")
    ))
}

/// The catalog backend is compiled for sm_89 only, so even a CUDA 13 capable
/// Ampere/Turing GPU cannot load it. Check the exact architecture and driver.
pub(crate) fn backend_support(gpus: &[NvidiaGpu]) -> Result<String, String> {
    if gpus.is_empty() {
        return Err(format!(
            "No NVIDIA GPU/driver detected (nvidia-smi unavailable). The CUDA backend is built for sm_89 (Ada Lovelace, RTX 40 series) and needs NVIDIA driver R{}+.",
            CUDA13_MIN_DRIVER_MAJOR
        ));
    }
    for gpu in gpus {
        if gpu.compute_capability == Some(CUDA_BACKEND_COMPUTE)
            && driver_requirement_reason(gpu).is_none()
        {
            return Ok(format!(
                "{} (compute {}, driver {})",
                gpu.name,
                gpu.compute_label(),
                gpu.driver_version
            ));
        }
    }
    let mut reasons = Vec::new();
    let any_ada = gpus
        .iter()
        .any(|gpu| gpu.compute_capability == Some(CUDA_BACKEND_COMPUTE));
    for gpu in gpus {
        if gpu.compute_capability != Some(CUDA_BACKEND_COMPUTE) {
            reasons.push(format!(
                "{} has compute capability {} (the backend is built only for sm_89 / Ada Lovelace)",
                gpu.name,
                gpu.compute_label()
            ));
        } else if let Some(reason) = driver_requirement_reason(gpu) {
            reasons.push(reason);
        }
    }
    if any_ada && reasons.is_empty() {
        reasons.push(format!(
            "CUDA 13 driver R{}+ is required",
            CUDA13_MIN_DRIVER_MAJOR
        ));
    }
    Err(format!(
        "CUDA backend cannot run on this PC: {}",
        reasons.join(" | ")
    ))
}

fn nvidia_smi_candidates() -> Vec<PathBuf> {
    let mut list = vec![PathBuf::from("nvidia-smi")];
    #[cfg(windows)]
    {
        if let Ok(windir) = std::env::var("SystemRoot") {
            list.push(
                PathBuf::from(windir)
                    .join("System32")
                    .join("nvidia-smi.exe"),
            );
        }
        list.push(PathBuf::from(
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe",
        ));
    }
    #[cfg(target_os = "linux")]
    {
        list.push(PathBuf::from("/usr/bin/nvidia-smi"));
        list.push(PathBuf::from("/usr/local/nvidia/bin/nvidia-smi"));
    }
    list
}

fn run_nvidia_smi(program: &PathBuf, args: &[&str]) -> Option<String> {
    use std::io::Read as _;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + Duration::from_secs(4);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let output = reader.join().ok().unwrap_or_default();
    status.filter(|s| s.success()).map(|_| output)
}

fn detect_gpus() -> Vec<NvidiaGpu> {
    for program in nvidia_smi_candidates() {
        if let Some(output) = run_nvidia_smi(
            &program,
            &[
                "--query-gpu=name,compute_cap,driver_version",
                "--format=csv,noheader,nounits",
            ],
        ) {
            let gpus = parse_gpu_rows(&output);
            if !gpus.is_empty() {
                return gpus;
            }
        }
        if let Some(output) = run_nvidia_smi(
            &program,
            &[
                "--query-gpu=name,driver_version",
                "--format=csv,noheader,nounits",
            ],
        ) {
            let gpus = parse_gpu_rows_without_capability(&output);
            if !gpus.is_empty() {
                return gpus;
            }
        }
    }
    Vec::new()
}

/// Reason the CUDA runtime package must not be downloaded, or None when the
/// detected NVIDIA GPU/driver can run CUDA 13.
pub(crate) fn runtime_block_reason() -> Option<String> {
    runtime_support(&detect_gpus()).err()
}

/// Reason the CUDA backend package must not be downloaded, or None when the
/// detected GPU is Ada (sm_89) with a CUDA 13 capable driver.
pub(crate) fn backend_block_reason() -> Option<String> {
    backend_support(&detect_gpus()).err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_rows_and_versions() {
        let rows = parse_gpu_rows(
            "NVIDIA GeForce GTX 980 Ti, 5.2, 566.36\nNVIDIA GeForce RTX 4070 Ti SUPER, 8.9, 621.47\n",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "NVIDIA GeForce GTX 980 Ti");
        assert_eq!(rows[0].compute_capability, Some((5, 2)));
        assert_eq!(rows[0].driver_version, "566.36");
        assert_eq!(rows[1].compute_capability, Some((8, 9)));
        assert_eq!(parse_driver_major("580.65.06"), Some(580));
        assert_eq!(parse_driver_major("566.36"), Some(566));
        assert_eq!(parse_compute_capability("8.9"), Some((8, 9)));
        assert_eq!(parse_compute_capability("[N/A]"), None);
        assert!(parse_gpu_rows("No devices were found\n").is_empty());
    }

    #[test]
    fn maxwell_with_old_driver_is_rejected_for_both_packages() {
        let gpus = vec![NvidiaGpu {
            name: "NVIDIA GeForce GTX 980 Ti".into(),
            compute_capability: Some((5, 2)),
            driver_version: "566.36".into(),
        }];
        let runtime = runtime_support(&gpus).unwrap_err();
        assert!(runtime.contains("5.2"), "{runtime}");
        assert!(runtime.contains("7.5"), "{runtime}");
        assert!(runtime.contains("566.36"), "{runtime}");
        assert!(runtime.contains("580"), "{runtime}");
        let backend = backend_support(&gpus).unwrap_err();
        assert!(backend.contains("5.2"), "{backend}");
        assert!(backend.contains("sm_89"), "{backend}");
    }

    #[test]
    fn turing_and_ampere_pass_runtime_but_fail_the_sm89_backend() {
        let gpus = vec![
            NvidiaGpu {
                name: "NVIDIA GeForce RTX 3060".into(),
                compute_capability: Some((8, 6)),
                driver_version: "580.65".into(),
            },
            NvidiaGpu {
                name: "NVIDIA GeForce RTX 2060".into(),
                compute_capability: Some((7, 5)),
                driver_version: "581.10".into(),
            },
        ];
        assert!(runtime_support(&gpus).is_ok());
        let backend = backend_support(&gpus).unwrap_err();
        assert!(
            backend.contains("8.6") || backend.contains("7.5"),
            "{backend}"
        );
        assert!(backend.contains("sm_89"), "{backend}");
    }

    #[test]
    fn ada_with_new_driver_passes_both_and_an_ada_with_old_driver_fails_driver() {
        let gpus = vec![NvidiaGpu {
            name: "NVIDIA GeForce RTX 4070 Ti SUPER".into(),
            compute_capability: Some((8, 9)),
            driver_version: "621.47".into(),
        }];
        assert!(runtime_support(&gpus).is_ok());
        assert!(backend_support(&gpus).is_ok());

        let old = vec![NvidiaGpu {
            name: "NVIDIA GeForce RTX 4070 Ti SUPER".into(),
            compute_capability: Some((8, 9)),
            driver_version: "566.36".into(),
        }];
        let runtime = runtime_support(&old).unwrap_err();
        assert!(runtime.contains("566.36"), "{runtime}");
        let backend = backend_support(&old).unwrap_err();
        assert!(backend.contains("566.36"), "{backend}");
    }

    #[test]
    fn missing_nvidia_smi_is_blocked_without_downloading() {
        let runtime = runtime_support(&[]).unwrap_err();
        assert!(runtime.contains("No NVIDIA"), "{runtime}");
        let backend = backend_support(&[]).unwrap_err();
        assert!(backend.contains("sm_89"), "{backend}");
    }
}
