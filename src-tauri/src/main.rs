// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(windows, not(debug_assertions)))]
fn is_cli_mode() -> bool {
    let args: Vec<String> = std::env::args().collect();
    args.get(1).is_some_and(|arg| arg == "doctor")
        || args.iter().skip(1).any(|arg| {
            matches!(
                arg.as_str(),
                "--help"
                    | "-h"
                    | "--version"
                    | "-V"
                    | "--doctor"
                    | "--json"
                    | "--reset-gpu-quarantine"
                    | "--mcp-stdio"
            )
        })
}

#[cfg(all(windows, not(debug_assertions)))]
fn attach_console_for_cli() {
    if !is_cli_mode() {
        return;
    }
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let missing_stdout = match GetStdHandle(STD_OUTPUT_HANDLE) {
            Ok(handle) => handle.is_invalid() || handle == INVALID_HANDLE_VALUE,
            Err(_) => true,
        };
        if !missing_stdout {
            return;
        }
        let mut name: Vec<u16> = "CONOUT$".encode_utf16().collect();
        name.push(0);
        if let Ok(handle) = CreateFileW(
            PCWSTR(name.as_ptr()),
            FILE_GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        ) {
            if !handle.is_invalid() && handle != INVALID_HANDLE_VALUE {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, handle);
                let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
            }
        }
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
fn attach_console_for_cli() {}

fn main() {
    attach_console_for_cli();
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
