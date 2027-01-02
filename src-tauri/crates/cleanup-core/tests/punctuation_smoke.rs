use cleanup_core::punct::PunctuationRuntime;
use std::path::Path;

/// Optional real-model smoke test for the punctuation stage (#748): set
/// VOICEDECK_PUNCT_MODEL_DIR (model_quantized.onnx + tokenizer.json +
/// config.json) and VOICEDECK_ONNXRUNTIME_PATH to the onnxruntime library.
#[test]
fn punctuation_restores_case_and_marks() {
    let (Ok(dir), Ok(lib)) = (
        std::env::var("VOICEDECK_PUNCT_MODEL_DIR"),
        std::env::var("VOICEDECK_ONNXRUNTIME_PATH"),
    ) else {
        eprintln!("skipping punctuation smoke test: model paths not configured");
        return;
    };
    let dir = Path::new(&dir);
    let model = if dir.join("model_quantized.onnx").is_file() {
        dir.join("model_quantized.onnx")
    } else {
        dir.join("model.onnx")
    };
    let mut runtime = PunctuationRuntime::load(
        &model,
        &dir.join("tokenizer.json"),
        &dir.join("config.json"),
        Some(Path::new(&lib)),
        2,
    )
    .expect("load punctuation runtime");

    let english = runtime
        .punctuate("hello how are you today dr elena morales works at nasa in houston texas")
        .expect("punctuate english");
    println!("EN: {english}");
    assert!(english.starts_with("Hello"), "got: {english}");
    assert!(english.contains("today?"), "got: {english}");
    assert!(english.contains("NASA"), "got: {english}");
    assert!(english.ends_with('.'), "got: {english}");

    let russian = runtime
        .punctuate("в древнем китае использовали уникальный способ обозначения периодов времени каждый этап китая или каждая семья находившаяся у власти были особой династией")
        .expect("punctuate russian");
    println!("RU: {russian}");
    assert!(russian.starts_with("В"), "got: {russian}");
    assert!(russian.ends_with('.'), "got: {russian}");
}
