//! Stable compute-device selectors (#139).
//!
//! `transcribe_cpp::Device` handles are process-local, so the UI cannot send
//! one to the inference worker. Instead we persist a key derived from the
//! device kind plus its PCI id / UUID / name and re-resolve it inside the
//! worker. Registry indices are deliberately not used: the crate documents
//! them as unstable across processes.

use transcribe_cpp::{Backend, Device};

/// Stable, human-debuggable selector for a compute device.
pub(crate) fn device_key(device: &Device) -> String {
    let id = device
        .device_id
        .as_deref()
        .or(device.device_uuid.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(device.name.as_str());
    format!("{}|{}", device.kind, id)
}

/// Backend implied by a device kind. Generic kinds (e.g. "gpu") are not
/// selectable because the crate requires an explicit matching backend.
pub(crate) fn backend_for_kind(kind: &str) -> Option<Backend> {
    match kind {
        "cpu" => Some(Backend::Cpu),
        "metal" => Some(Backend::Metal),
        "vulkan" => Some(Backend::Vulkan),
        "cuda" => Some(Backend::Cuda),
        "rocm" => Some(Backend::Rocm),
        _ => None,
    }
}

/// Settings/UI name for a device kind, when it is selectable.
pub(crate) fn backend_name_for_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "cpu" => Some("cpu"),
        "metal" => Some("metal"),
        "vulkan" => Some("vulkan"),
        "cuda" => Some("cuda"),
        "rocm" => Some("rocm"),
        _ => None,
    }
}

/// Find the current process's instance of a persisted device key.
pub(crate) fn resolve_device(key: &str) -> Option<Device> {
    crate::enumerate_devices()
        .into_iter()
        .find(|device| device_key(device) == key)
}

/// Resolve a persisted device key against the current process. A missing or
/// unsupported device silently falls back to the requested backend policy, so
/// an unplugged GPU or a changed driver cannot block dictation (#139).
pub(crate) fn select_device(requested: Backend, key: Option<&str>) -> (Backend, Option<Device>) {
    let Some(key) = key.filter(|k| !k.is_empty()) else {
        return (requested, None);
    };
    match resolve_device(key) {
        Some(found) => match backend_for_kind(&found.kind) {
            Some(backend) => (backend, Some(found)),
            None => {
                log::warn!("compute: device {key} has an unsupported kind; using backend policy");
                (requested, None)
            }
        },
        None => {
            log::warn!("compute: device {key} not found; using backend policy");
            (requested, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_kinds_map_to_backends() {
        assert_eq!(backend_for_kind("cuda"), Some(Backend::Cuda));
        assert_eq!(backend_for_kind("vulkan"), Some(Backend::Vulkan));
        assert_eq!(backend_for_kind("metal"), Some(Backend::Metal));
        assert_eq!(backend_for_kind("rocm"), Some(Backend::Rocm));
        assert_eq!(backend_for_kind("cpu"), Some(Backend::Cpu));
        assert_eq!(backend_for_kind("gpu"), None);
        assert_eq!(backend_name_for_kind("unknown"), None);
    }

    #[test]
    fn missing_device_falls_back_to_backend_policy() {
        let (backend, device) = select_device(Backend::Cuda, Some("cuda|missing-gpu"));
        assert_eq!(backend, Backend::Cuda);
        assert!(device.is_none());

        let (backend, device) = select_device(Backend::Auto, None);
        assert_eq!(backend, Backend::Auto);
        assert!(device.is_none());

        let (backend, device) = select_device(Backend::Vulkan, Some(""));
        assert_eq!(backend, Backend::Vulkan);
        assert!(device.is_none());
    }
}
