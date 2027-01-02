//! Built-in cleanup model runtime: ONNX inference, WordPiece tokenizer and
//! the deterministic label decoder. Pure library so it can be unit-tested
//! without Tauri or audio devices.
#![forbid(unsafe_code)]

pub mod decoder;
pub mod guards;
pub mod itn;
pub mod onnx;
pub mod punct;
pub mod spelling;
pub mod tokenizer;
