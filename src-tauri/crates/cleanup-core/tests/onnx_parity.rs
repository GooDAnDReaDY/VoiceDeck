use cleanup_core::onnx::CleanupRuntime;
use serde_json::Value;
use std::path::Path;

/// Optional ONNX parity test: set CLEANUP_TEST_MODEL, CLEANUP_TEST_TOKENIZER
/// and CLEANUP_TEST_ONNX_LIB to the private model files and onnxruntime lib.
#[test]
fn onnx_runtime_matches_pytorch_reference_fixture() {
    let (Ok(model), Ok(tokenizer), Ok(lib)) = (
        std::env::var("CLEANUP_TEST_MODEL"),
        std::env::var("CLEANUP_TEST_TOKENIZER"),
        std::env::var("CLEANUP_TEST_ONNX_LIB"),
    ) else {
        eprintln!("skipping ONNX parity test: model paths not configured");
        return;
    };
    let mut runtime = CleanupRuntime::load(
        Path::new(&model),
        Path::new(&tokenizer),
        Some(Path::new(&lib)),
        2,
    )
    .expect("load cleanup runtime");
    let cases: Value =
        serde_json::from_str(include_str!("fixtures/onnx_cases.json")).expect("cases");
    for case in cases.as_array().expect("array") {
        let raw = case["raw"].as_str().expect("raw");
        let expected_clean = case["clean"].as_str().expect("clean");
        let expected_labels = case["labels"].as_array().expect("labels");
        let labels = runtime.predict_labels(raw).expect("predict labels");
        assert_eq!(labels.len(), expected_labels.len(), "raw={raw}");
        for (i, (actual, expected)) in labels.iter().zip(expected_labels).enumerate() {
            assert_eq!(
                actual.delete,
                expected["delete"].as_str().unwrap(),
                "raw={raw} unit={i}"
            );
            assert_eq!(
                actual.punct_after,
                expected["punct_after"].as_str().unwrap(),
                "raw={raw} unit={i}"
            );
            assert_eq!(
                actual.case,
                expected["case"].as_str().unwrap(),
                "raw={raw} unit={i}"
            );
            assert_eq!(
                actual.quote,
                expected["quote"].as_str().unwrap_or("O"),
                "raw={raw} unit={i}"
            );
        }
        let clean = runtime.cleanup(raw).expect("cleanup");
        assert_eq!(clean, expected_clean, "raw={raw}");
    }
}
