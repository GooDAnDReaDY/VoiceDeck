// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Single binary, two roles: the GUI app and (with --worker) the
    // isolated inference process it spawns.
    if std::env::args().any(|a| a == "--worker") {
        // Model loading with CUDA/Vulkan backends needs more than the default
        // Windows main-thread stack (the worker previously died with a stack
        // overflow before it could report a load error).
        let worker = std::thread::Builder::new()
            .name("voicedeck-worker".into())
            .stack_size(64 * 1024 * 1024)
            .spawn(voicedeck_lib::run_worker)
            .expect("spawn inference worker thread");
        let _ = worker.join();
    } else {
        voicedeck_lib::run();
    }
}
