//! OpenAI-compatible local audio transcription surface for the loopback API.
//!
//! The parser accepts the multipart shape used by OpenAI SDKs (file plus
//! optional model/language/prompt/response_format/temperature) and never
//! touches the network. Request validation and response formatting live here
//! so the HTTP router stays small and the contract is unit-testable.

use serde::Serialize;

/// Largest request body accepted by the audio endpoint (100 MiB).
pub const MAX_AUDIO_FILE_BYTES: usize = 100 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub reason: &'static str,
    pub error_type: &'static str,
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(
        status: u16,
        reason: &'static str,
        error_type: &'static str,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            reason,
            error_type,
            code,
            message: message.into(),
        }
    }

    pub fn unauthorized() -> Self {
        Self::new(
            401,
            "Unauthorized",
            "authentication_error",
            "invalid_api_key",
            "Invalid or missing loopback API token.",
        )
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(
            400,
            "Bad Request",
            "invalid_request_error",
            "invalid_request",
            message,
        )
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        Self::new(
            413,
            "Payload Too Large",
            "invalid_request_error",
            "file_too_large",
            message,
        )
    }

    pub fn unsupported_media(message: impl Into<String>) -> Self {
        Self::new(
            415,
            "Unsupported Media Type",
            "invalid_request_error",
            "unsupported_media_type",
            message,
        )
    }

    pub fn transcription_failed(message: impl Into<String>) -> Self {
        Self::new(
            422,
            "Unprocessable Entity",
            "server_error",
            "transcription_failed",
            message,
        )
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(
            500,
            "Internal Server Error",
            "server_error",
            "internal_error",
            message,
        )
    }

    pub fn model_not_found(message: impl Into<String>) -> Self {
        Self::new(
            404,
            "Not Found",
            "invalid_request_error",
            "model_not_found",
            message,
        )
    }

    pub fn unsupported_parameter(message: impl Into<String>) -> Self {
        Self::new(
            400,
            "Bad Request",
            "invalid_request_error",
            "unsupported_value",
            message,
        )
    }

    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(503, "Service Unavailable", "server_error", "busy", message)
    }

    pub fn json(&self) -> String {
        serde_json::json!({
            "error": {
                "message": self.message,
                "type": self.error_type,
                "param": null,
                "code": self.code,
            }
        })
        .to_string()
    }
}

#[derive(Debug, Clone)]
pub struct AudioRequest {
    pub filename: Option<String>,
    pub extension: String,
    pub bytes: Vec<u8>,
    pub model: Option<String>,
    pub language: Option<String>,
    pub prompt: Option<String>,
    pub temperature: Option<f32>,
    pub response_format: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TranscriptionResult {
    pub text: String,
    pub duration_ms: u64,
    pub language: Option<String>,
    pub model: String,
    pub temperature: f32,
}

#[derive(Debug)]
struct MultipartPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn header_param(value: &str, key: &str) -> Option<String> {
    for segment in value.split(';').skip(1) {
        let Some((name, raw)) = segment.split_once('=') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case(key) {
            let raw = raw.trim();
            let unquoted = raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(raw)
                .replace("\\\"", "\"");
            return Some(unquoted);
        }
    }
    None
}

fn boundary_from_content_type(content_type: &str) -> Result<String, ApiError> {
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if !media_type.eq_ignore_ascii_case("multipart/form-data") {
        return Err(ApiError::bad_request(
            "Content-Type must be multipart/form-data",
        ));
    }
    let boundary = content_type
        .split(';')
        .skip(1)
        .find_map(|part| {
            let (key, value) = part.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("boundary")
                .then(|| value.trim().trim_matches('"').to_string())
        })
        .filter(|value| !value.is_empty() && value.len() <= 70)
        .ok_or_else(|| ApiError::bad_request("multipart boundary is missing"))?;
    Ok(boundary)
}

fn parse_multipart(boundary: &str, body: &[u8]) -> Result<Vec<MultipartPart>, ApiError> {
    let delimiter = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut cursor = find_subslice(body, &delimiter)
        .ok_or_else(|| ApiError::bad_request("multipart boundary not found"))?;
    loop {
        let after = cursor + delimiter.len();
        if body.get(after..after + 2) == Some(b"--") {
            break;
        }
        let mut start = after;
        if body.get(start..start + 2) == Some(b"\r\n") {
            start += 2;
        } else if body.get(start..start + 1) == Some(b"\n") {
            start += 1;
        } else {
            return Err(ApiError::bad_request("malformed multipart delimiter"));
        }
        let next = find_subslice(&body[start..], &delimiter)
            .map(|offset| start + offset)
            .ok_or_else(|| ApiError::bad_request("unterminated multipart body"))?;
        let mut chunk = &body[start..next];
        if chunk.ends_with(b"\r\n") {
            chunk = &chunk[..chunk.len() - 2];
        } else if chunk.ends_with(b"\n") {
            chunk = &chunk[..chunk.len() - 1];
        }
        let header_end = find_subslice(chunk, b"\r\n\r\n")
            .map(|p| (p, 4))
            .or_else(|| find_subslice(chunk, b"\n\n").map(|p| (p, 2)))
            .ok_or_else(|| ApiError::bad_request("multipart part has no headers"))?;
        let headers = String::from_utf8_lossy(&chunk[..header_end.0]);
        let data = chunk[header_end.0 + header_end.1..].to_vec();
        let mut name = None;
        let mut filename = None;
        let mut content_type = None;
        for line in headers.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            match key.trim().to_ascii_lowercase().as_str() {
                "content-disposition" => {
                    name = header_param(value, "name");
                    filename = header_param(value, "filename");
                }
                "content-type" => {
                    content_type = Some(value.trim().to_string());
                }
                _ => {}
            }
        }
        if let Some(name) = name {
            if parts.len() >= 64 {
                return Err(ApiError::bad_request("too many multipart fields"));
            }
            if name != "file" && data.len() > 64 * 1024 {
                return Err(ApiError::bad_request("multipart field is too large"));
            }
            parts.push(MultipartPart {
                name,
                filename,
                content_type,
                data,
            });
        }
        cursor = next;
    }
    Ok(parts)
}

fn sanitize_filename(raw: &str) -> Option<String> {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('\0');
    if base.is_empty() {
        return None;
    }
    let cleaned: String = base
        .chars()
        .filter(|ch| !ch.is_control() && *ch != '"' && *ch != '\'')
        .take(255)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn extension_from_mime(mime: &str) -> Option<&'static str> {
    let mime = mime.trim().to_ascii_lowercase();
    match mime.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
        "audio/mpeg" | "audio/mp3" | "audio/mpga" => Some("mp3"),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => Some("m4a"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/ogg" | "application/ogg" => Some("ogg"),
        "audio/opus" => Some("opus"),
        "audio/webm" | "video/webm" => Some("webm"),
        "audio/aac" => Some("aac"),
        "audio/aiff" | "audio/x-aiff" => Some("aiff"),
        "audio/x-caf" => Some("caf"),
        "video/mp4" => Some("mp4"),
        _ => None,
    }
}

fn mime_is_audio_like(mime: &str) -> bool {
    let mime = mime.trim().to_ascii_lowercase();
    mime.is_empty()
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || mime == "application/octet-stream"
        || mime == "application/ogg"
}

pub fn parse_request(content_type: &str, body: &[u8]) -> Result<AudioRequest, ApiError> {
    let boundary = boundary_from_content_type(content_type)?;
    let parts = parse_multipart(&boundary, body)?;
    let mut file: Option<MultipartPart> = None;
    let mut model = None;
    let mut language = None;
    let mut prompt = None;
    let mut temperature: Option<f32> = None;
    let mut response_format = "json".to_string();
    for part in parts {
        let part_name = part.name.clone();
        match part_name.as_str() {
            "file" => file = Some(part),
            "model" => model = Some(String::from_utf8_lossy(&part.data).trim().to_string()),
            "language" => language = Some(String::from_utf8_lossy(&part.data).trim().to_string()),
            "prompt" => prompt = Some(String::from_utf8_lossy(&part.data).trim().to_string()),
            "response_format" => {
                response_format = String::from_utf8_lossy(&part.data)
                    .trim()
                    .to_ascii_lowercase();
            }
            "temperature" => {
                let raw = String::from_utf8_lossy(&part.data);
                let parsed = raw.trim().parse::<f64>().ok();
                match parsed {
                    Some(value) if value.is_finite() && (0.0..=1.0).contains(&value) => {
                        temperature = Some(value as f32);
                    }
                    _ => {
                        return Err(ApiError::bad_request(
                            "temperature must be a number between 0 and 1",
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    let file = file.ok_or_else(|| ApiError::bad_request("multipart field 'file' is required"))?;
    if file.data.is_empty() {
        return Err(ApiError::bad_request("uploaded audio file is empty"));
    }
    if file.data.len() > MAX_AUDIO_FILE_BYTES {
        return Err(ApiError::too_large(format!(
            "audio file exceeds the {} MiB limit",
            MAX_AUDIO_FILE_BYTES / (1024 * 1024)
        )));
    }
    let mime = file.content_type.as_deref().unwrap_or("");
    if !mime_is_audio_like(mime) {
        return Err(ApiError::unsupported_media(
            "file Content-Type must be an audio type",
        ));
    }
    let filename = file.filename.as_deref().and_then(sanitize_filename);
    let ext_from_name = filename
        .as_deref()
        .and_then(|name| std::path::Path::new(name).extension())
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| crate::file_transcribe::is_supported_extension(ext));
    let extension = ext_from_name
        .or_else(|| extension_from_mime(mime).map(str::to_string))
        .ok_or_else(|| {
            ApiError::unsupported_media("unsupported audio format or missing file extension")
        })?;
    if !matches!(
        response_format.as_str(),
        "json" | "text" | "verbose_json" | "srt" | "vtt"
    ) {
        return Err(ApiError::bad_request(
            "response_format must be json, text, verbose_json, srt or vtt",
        ));
    }
    let model = model.filter(|value| !value.is_empty());
    if model
        .as_deref()
        .map(|value| value.len() > 512)
        .unwrap_or(false)
    {
        return Err(ApiError::bad_request("model name is too long"));
    }
    let language = language
        .map(|value| value.to_ascii_lowercase())
        .filter(|value| !value.is_empty() && value != "auto");
    if let Some(lang) = language.as_deref() {
        if lang.len() > 16 || !lang.chars().all(|ch| ch.is_ascii_alphabetic() || ch == '-') {
            return Err(ApiError::bad_request(
                "language must be an ISO-639 code such as en or ru",
            ));
        }
    }
    let prompt = prompt.filter(|value| !value.is_empty());
    if prompt
        .as_deref()
        .map(|value| value.chars().count() > 4000)
        .unwrap_or(false)
    {
        return Err(ApiError::bad_request("prompt is too long"));
    }
    Ok(AudioRequest {
        filename,
        extension,
        bytes: file.data,
        model,
        language,
        prompt,
        temperature,
        response_format,
    })
}

fn srt_timestamp(ms: u64) -> String {
    let millis = ms % 1000;
    let total_secs = ms / 1000;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        total_secs / 3600,
        (total_secs % 3600) / 60,
        total_secs % 60,
        millis
    )
}

fn vtt_timestamp(ms: u64) -> String {
    srt_timestamp(ms).replace(',', ".")
}

pub fn format_success(
    response_format: &str,
    result: &TranscriptionResult,
) -> (&'static str, String) {
    let text = result.text.trim().to_string();
    match response_format {
        "text" => ("text/plain; charset=utf-8", text),
        "verbose_json" => {
            let duration = result.duration_ms as f64 / 1000.0;
            let language = result
                .language
                .clone()
                .unwrap_or_else(|| "unknown".to_string());
            (
                "application/json",
                serde_json::json!({
                    "task": "transcribe",
                    "language": language,
                    "duration": duration,
                    "text": text,
                    "model": result.model,
                    "segments": [{
                        "id": 0,
                        "seek": 0,
                        "start": 0.0,
                        "end": duration,
                        "text": text,
                        "tokens": [],
                        "temperature": result.temperature,
                        "avg_logprob": 0.0,
                        "compression_ratio": 1.0,
                        "no_speech_prob": 0.0
                    }]
                })
                .to_string(),
            )
        }
        "srt" => (
            "application/x-subrip; charset=utf-8",
            format!(
                "1\n{} --> {}\n{}\n",
                srt_timestamp(0),
                srt_timestamp(result.duration_ms.max(1)),
                text
            ),
        ),
        "vtt" => (
            "text/vtt; charset=utf-8",
            format!(
                "WEBVTT\n\n00:00:00.000 --> {}\n{}\n",
                vtt_timestamp(result.duration_ms.max(1)),
                text
            ),
        ),
        _ => (
            "application/json",
            serde_json::json!({ "text": text }).to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type MultipartSpec<'a> = (&'a str, Option<&'a str>, Option<&'a str>, &'a [u8]);

    fn multipart(boundary: &str, parts: &[MultipartSpec<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, filename, mime, data) in parts {
            out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            let mut disposition = format!("Content-Disposition: form-data; name=\"{name}\"");
            if let Some(filename) = filename {
                disposition.push_str(&format!("; filename=\"{filename}\""));
            }
            out.extend_from_slice(disposition.as_bytes());
            out.extend_from_slice(b"\r\n");
            if let Some(mime) = mime {
                out.extend_from_slice(format!("Content-Type: {mime}\r\n").as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(data);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        out
    }

    #[test]
    fn parses_openai_style_multipart_fields_and_binary_file() {
        let bytes = [0u8, 159, 146, 150, 0, 255];
        let body = multipart(
            "----test-boundary",
            &[
                ("file", Some("voice.wav"), Some("audio/wav"), &bytes),
                ("model", None, None, b"whisper-1"),
                ("language", None, None, b"RU"),
                ("prompt", None, None, b"hello world"),
                ("response_format", None, None, b"verbose_json"),
                ("temperature", None, None, b"0.4"),
            ],
        );
        let req = parse_request("multipart/form-data; boundary=----test-boundary", &body)
            .expect("request");
        assert_eq!(req.filename.as_deref(), Some("voice.wav"));
        assert_eq!(req.extension, "wav");
        assert_eq!(req.bytes, bytes);
        assert_eq!(req.model.as_deref(), Some("whisper-1"));
        assert_eq!(req.language.as_deref(), Some("ru"));
        assert_eq!(req.prompt.as_deref(), Some("hello world"));
        assert_eq!(req.temperature, Some(0.4));
        assert_eq!(req.response_format, "verbose_json");
    }

    #[test]
    fn temperature_is_bounded_and_must_be_numeric() {
        let file = (
            "file",
            Some("voice.wav"),
            Some("audio/wav"),
            b"RIFF".as_slice(),
        );
        for raw in [&b"-0.1"[..], b"1.1", b"hot"] {
            let body = multipart("b", &[file, ("temperature", None, None, raw)]);
            let err = parse_request("multipart/form-data; boundary=b", &body).unwrap_err();
            assert_eq!(err.status, 400);
        }
        let body = multipart("b", &[file, ("temperature", None, None, b"1")]);
        let req = parse_request("multipart/form-data; boundary=b", &body).expect("request");
        assert_eq!(req.temperature, Some(1.0));
    }

    #[test]
    fn rejects_missing_file_and_bad_boundary() {
        let body = multipart("b", &[("model", None, None, b"whisper-1")]);
        let err = parse_request("multipart/form-data; boundary=b", &body).unwrap_err();
        assert_eq!(err.status, 400);
        let err = parse_request("application/json", &body).unwrap_err();
        assert_eq!(err.status, 400);
    }

    #[test]
    fn rejects_unsupported_mime_and_unknown_response_format() {
        let body = multipart(
            "b",
            &[("file", Some("notes.txt"), Some("text/plain"), b"hello")],
        );
        let err = parse_request("multipart/form-data; boundary=b", &body).unwrap_err();
        assert_eq!(err.status, 415);
        let body = multipart(
            "b",
            &[
                ("file", Some("voice.wav"), Some("audio/wav"), b"RIFF"),
                ("response_format", None, None, b"xml"),
            ],
        );
        let err = parse_request("multipart/form-data; boundary=b", &body).unwrap_err();
        assert_eq!(err.status, 400);
    }

    #[test]
    fn formats_json_text_and_verbose_json() {
        let mut req = AudioRequest {
            filename: Some("voice.wav".into()),
            extension: "wav".into(),
            bytes: Vec::new(),
            model: None,
            language: Some("ru".into()),
            prompt: None,
            temperature: None,
            response_format: "json".into(),
        };
        let result = TranscriptionResult {
            text: " Привет ".into(),
            duration_ms: 1234,
            language: Some("ru".into()),
            model: "test".into(),
            temperature: 0.25,
        };
        assert_eq!(
            format_success(&req.response_format, &result).1,
            "{\"text\":\"Привет\"}"
        );
        req.response_format = "text".into();
        let (ctype, body) = format_success(&req.response_format, &result);
        assert!(ctype.starts_with("text/plain"));
        assert_eq!(body, "Привет");
        req.response_format = "verbose_json".into();
        let (_, body) = format_success(&req.response_format, &result);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["text"], "Привет");
        assert_eq!(parsed["language"], "ru");
        assert_eq!(parsed["model"], "test");
        assert_eq!(parsed["segments"][0]["temperature"], 0.25);
        assert!((parsed["duration"].as_f64().unwrap() - 1.234).abs() < 1e-6);
    }

    #[test]
    fn errors_use_openai_envelope() {
        let parsed: serde_json::Value =
            serde_json::from_str(&ApiError::unsupported_media("bad").json()).unwrap();
        assert_eq!(parsed["error"]["type"], "invalid_request_error");
        assert_eq!(parsed["error"]["code"], "unsupported_media_type");
        assert_eq!(parsed["error"]["message"], "bad");
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    type Part<'a> = (&'a str, Option<&'a str>, Option<&'a str>, &'a [u8]);

    fn multipart_crlf(boundary: &str, parts: &[Part<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, filename, mime, data) in parts {
            out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            let mut disposition = format!("Content-Disposition: form-data; name=\"{name}\"");
            if let Some(filename) = filename {
                disposition.push_str(&format!("; filename=\"{filename}\""));
            }
            out.extend_from_slice(disposition.as_bytes());
            out.extend_from_slice(b"\r\n");
            if let Some(mime) = mime {
                out.extend_from_slice(format!("Content-Type: {mime}\r\n").as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(data);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        out
    }

    fn file_part() -> Part<'static> {
        (
            "file",
            Some("voice.wav"),
            Some("audio/wav"),
            b"RIFF".as_slice(),
        )
    }

    fn parse_with(extra: &[Part<'_>]) -> Result<AudioRequest, ApiError> {
        let mut parts = vec![file_part()];
        parts.extend_from_slice(extra);
        let body = multipart_crlf("b", &parts);
        parse_request("multipart/form-data; boundary=b", &body)
    }

    #[test]
    fn boundary_media_type_must_be_exact_and_bounded() {
        assert_eq!(
            boundary_from_content_type("multipart/form-data; boundary=abc").unwrap(),
            "abc"
        );
        assert_eq!(
            boundary_from_content_type("Multipart/Form-Data; charset=x; boundary=\"q\"").unwrap(),
            "q"
        );
        for bad in [
            "multipart/form-datax; boundary=abc",
            "multipart/form-data",
            "application/json",
            "multipart/form-data; boundary=",
        ] {
            assert_eq!(boundary_from_content_type(bad).unwrap_err().status, 400);
        }
        let long = format!("multipart/form-data; boundary={}", "x".repeat(71));
        assert_eq!(boundary_from_content_type(&long).unwrap_err().status, 400);
    }

    #[test]
    fn multipart_accepts_lf_only_binary_and_field_order() {
        let body = b"--b\nContent-Disposition: form-data; name=\"model\"\n\nwhisper-1\n--b\nContent-Disposition: form-data; name=\"file\"; filename=\"dir\\clip.wav\"\nContent-Type: audio/wav\n\nRIFF\x00\xff\n--b--\n";
        let req = parse_request("multipart/form-data; boundary=b", body).expect("request");
        assert_eq!(req.model.as_deref(), Some("whisper-1"));
        assert_eq!(req.filename.as_deref(), Some("clip.wav"));
        assert_eq!(req.extension, "wav");
        assert_eq!(req.bytes, b"RIFF\x00\xff");
        assert_eq!(req.response_format, "json");
    }

    #[test]
    fn multipart_rejects_malformed_oversized_and_too_many_parts() {
        let no_headers = b"--b\r\n\r\ndata\r\n--b--\r\n";
        assert_eq!(
            parse_request("multipart/form-data; boundary=b", no_headers)
                .unwrap_err()
                .status,
            400
        );
        let unterminated = b"--b\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\nRIFF\r\n";
        assert_eq!(
            parse_request("multipart/form-data; boundary=b", unterminated)
                .unwrap_err()
                .status,
            400
        );
        let oversized = vec![b'a'; 64 * 1024 + 1];
        let err = parse_with(&[("prompt", None, None, &oversized)]).unwrap_err();
        assert_eq!(err.status, 400);
        assert!(err.message.contains("too large"));
        let mut many = Vec::new();
        for _ in 0..65 {
            many.extend_from_slice(
                b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\n\r\nR\r\n",
            );
        }
        many.extend_from_slice(b"--b--\r\n");
        let err = parse_request("multipart/form-data; boundary=b", &many).unwrap_err();
        assert_eq!(err.status, 400);
        assert!(err.message.contains("too many"));
    }

    #[test]
    fn request_validation_covers_fields_and_limits() {
        let err = parse_with(&[("response_format", None, None, b"xml")]).unwrap_err();
        assert_eq!(err.status, 400);
        let req = parse_with(&[
            ("response_format", None, None, b"TEXT"),
            ("language", None, None, b" AUTO "),
            ("model", None, None, b"   "),
            ("prompt", None, None, b"  "),
        ])
        .expect("request");
        assert_eq!(req.response_format, "text");
        assert!(req.language.is_none());
        assert!(req.model.is_none());
        assert!(req.prompt.is_none());
        let req = parse_with(&[
            ("language", None, None, b"en-US"),
            ("prompt", None, None, b"context"),
            ("temperature", None, None, b"0"),
        ])
        .expect("request");
        assert_eq!(req.language.as_deref(), Some("en-us"));
        assert_eq!(req.prompt.as_deref(), Some("context"));
        assert_eq!(req.temperature, Some(0.0));
        for (name, value) in [
            ("language", b"ru_ru".as_slice()),
            ("language", "a".repeat(17).as_bytes()),
            ("model", "m".repeat(513).as_bytes()),
            ("prompt", "p".repeat(4001).as_bytes()),
        ] {
            let err = parse_with(&[(name, None, None, value)]).unwrap_err();
            assert_eq!(err.status, 400, "{name}");
        }
        let err = parse_with(&[("file", Some("empty.wav"), Some("audio/wav"), b"")]).unwrap_err();
        assert!(err.message.contains("empty"));
    }

    #[test]
    fn filename_mime_and_extension_rules_are_strict() {
        assert_eq!(
            sanitize_filename(r"C:\Users\me\Voice.WAV").as_deref(),
            Some("Voice.WAV")
        );
        assert_eq!(
            sanitize_filename("a\"b'c\x01d.wav").as_deref(),
            Some("abcd.wav")
        );
        assert_eq!(sanitize_filename("///"), None);
        let long = format!("{}.wav", "x".repeat(300));
        assert_eq!(sanitize_filename(&long).unwrap().chars().count(), 255);
        assert_eq!(extension_from_mime("audio/mpeg"), Some("mp3"));
        assert_eq!(extension_from_mime("AUDIO/X-WAV"), Some("wav"));
        assert_eq!(extension_from_mime("audio/mp4"), Some("m4a"));
        assert_eq!(extension_from_mime("audio/ogg"), Some("ogg"));
        assert_eq!(extension_from_mime("audio/webm"), Some("webm"));
        assert_eq!(extension_from_mime("audio/aac"), Some("aac"));
        assert_eq!(extension_from_mime("audio/aiff"), Some("aiff"));
        assert_eq!(extension_from_mime("audio/x-caf"), Some("caf"));
        assert_eq!(extension_from_mime("video/mp4"), Some("mp4"));
        assert_eq!(extension_from_mime("text/plain"), None);
        assert!(mime_is_audio_like(""));
        assert!(mime_is_audio_like("audio/anything"));
        assert!(mime_is_audio_like("video/webm"));
        assert!(mime_is_audio_like("application/octet-stream"));
        assert!(mime_is_audio_like("application/ogg"));
        assert!(!mime_is_audio_like("text/plain"));
        let body = multipart_crlf(
            "b",
            &[(
                "file",
                Some("clip.bin"),
                Some("application/octet-stream"),
                b"OggS".as_slice(),
            )],
        );
        let err = parse_request("multipart/form-data; boundary=b", &body).unwrap_err();
        assert_eq!(err.status, 415);
        let body = multipart_crlf(
            "b",
            &[("file", None, Some("audio/wav"), b"RIFF".as_slice())],
        );
        let req = parse_request("multipart/form-data; boundary=b", &body).expect("fallback mime");
        assert_eq!(req.extension, "wav");
        assert!(req.filename.is_none());
    }

    #[test]
    fn success_formats_cover_timecodes_and_unknown_defaults() {
        let result = TranscriptionResult {
            text: " Привет ".into(),
            duration_ms: 3_725_004,
            language: None,
            model: "actual-model".into(),
            temperature: 0.0,
        };
        let (ctype, body) = format_success("json", &result);
        assert_eq!(ctype, "application/json");
        assert_eq!(body, "{\"text\":\"Привет\"}");
        let (_, verbose) = format_success("verbose_json", &result);
        let parsed: serde_json::Value = serde_json::from_str(&verbose).unwrap();
        assert_eq!(parsed["language"], "unknown");
        assert_eq!(parsed["model"], "actual-model");
        assert_eq!(parsed["segments"][0]["temperature"], 0.0);
        assert!((parsed["duration"].as_f64().unwrap() - 3725.004).abs() < 1e-6);
        let (ctype, srt) = format_success("srt", &result);
        assert_eq!(ctype, "application/x-subrip; charset=utf-8");
        assert_eq!(srt, "1\n00:00:00,000 --> 01:02:05,004\nПривет\n");
        let (ctype, vtt) = format_success("vtt", &result);
        assert_eq!(ctype, "text/vtt; charset=utf-8");
        assert_eq!(vtt, "WEBVTT\n\n00:00:00.000 --> 01:02:05.004\nПривет\n");
        let mut zero = result.clone();
        zero.duration_ms = 0;
        let (_, srt_zero) = format_success("srt", &zero);
        assert!(srt_zero.contains("00:00:00,000 --> 00:00:00,001"));
        let (_, vtt_zero) = format_success("vtt", &zero);
        assert!(vtt_zero.contains("00:00:00.000 --> 00:00:00.001"));
        let (_, fallback) = format_success("unexpected", &result);
        assert_eq!(fallback, "{\"text\":\"Привет\"}");
    }

    #[test]
    fn error_envelopes_cover_every_status_and_code() {
        let cases: Vec<(ApiError, u16, &str)> = vec![
            (ApiError::unauthorized(), 401, "invalid_api_key"),
            (ApiError::bad_request("bad"), 400, "invalid_request"),
            (ApiError::too_large("big"), 413, "file_too_large"),
            (
                ApiError::unsupported_media("mime"),
                415,
                "unsupported_media_type",
            ),
            (
                ApiError::transcription_failed("fail"),
                422,
                "transcription_failed",
            ),
            (ApiError::internal("boom"), 500, "internal_error"),
            (ApiError::model_not_found("missing"), 404, "model_not_found"),
            (
                ApiError::unsupported_parameter("param"),
                400,
                "unsupported_value",
            ),
            (ApiError::busy("wait"), 503, "busy"),
        ];
        for (error, status, code) in cases {
            assert_eq!(error.status, status);
            let parsed: serde_json::Value = serde_json::from_str(&error.json()).unwrap();
            assert_eq!(parsed["error"]["code"], code);
            assert_eq!(parsed["error"]["type"], error.error_type);
            assert_eq!(parsed["error"]["message"], error.message);
            assert_eq!(parsed["error"]["param"], serde_json::Value::Null);
        }
    }
}
