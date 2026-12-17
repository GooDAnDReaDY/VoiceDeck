use cleanup_core::tokenizer::WordPieceTokenizer;
use serde_json::Value;

#[test]
fn tokenizer_matches_python_reference_cases() {
    let tok = WordPieceTokenizer::from_json_str(include_str!("fixtures/tokenizer_mini.json"))
        .expect("mini tokenizer");
    let cases: Value =
        serde_json::from_str(include_str!("fixtures/tokenizer_cases.json")).expect("cases");
    let cases = cases.as_array().expect("array");
    assert!(!cases.is_empty());
    for case in cases {
        let units: Vec<String> = case["units"]
            .as_array()
            .expect("units")
            .iter()
            .map(|v| v.as_str().expect("unit").to_string())
            .collect();
        let max_length = case["max_length"].as_u64().unwrap() as usize;
        let expected_ids: Vec<i64> = case["input_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let expected_words: Vec<Option<usize>> = case["word_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().map(|n| n as usize))
            .collect();
        let encoded = tok.encode_units(&units, max_length);
        assert_eq!(encoded.input_ids, expected_ids, "units={units:?}");
        assert_eq!(encoded.word_ids, expected_words, "units={units:?}");
        assert_eq!(encoded.attention_mask.len(), expected_ids.len());
        assert_eq!(encoded.token_type_ids.len(), expected_ids.len());
    }
}
