# OpenAI-compatible local transcription API

VoiceDeck exposes a local OpenAI-compatible endpoint on its loopback API:

```
POST /v1/audio/transcriptions
```

Send a `multipart/form-data` request with `file` (plus optional `model`,
`language`, `prompt`, `response_format`, `temperature`) and a bearer token from
the loopback API settings.

## Error codes

Input and decode failures return HTTP `400` with the OpenAI-style error
envelope:

```json
{ "error": { "message": "...", "type": "invalid_request_error", "param": null, "code": "no_audio_stream" } }
```

| Code | Meaning |
| --- | --- |
| `no_audio_stream` | The container has no audio track (for example a video-only MP4). |
| `unsupported_container` | The audio container or codec is not supported. |
| `decode_failed` | The container or audio packets could not be decoded (including truncated files). |
| `empty_audio` | The decoded audio is shorter than 200 ms or contains no recognized speech. |

Valid files return HTTP `200` with non-empty `text`; an empty transcript is
never returned as a success.

## Seekable input

File transcription, uploaded files and the OpenAI endpoint open audio through
a seekable `MediaSourceStream` (a regular file or an in-memory cursor). This
lets MP4/M4A/MOV containers keep the `moov` atom at the end of the file, as
written by many recorders, and still decode them completely without a pipe or
a temporary copy. The `.mov` extension and `video/quicktime` MIME type are
accepted for these containers.
