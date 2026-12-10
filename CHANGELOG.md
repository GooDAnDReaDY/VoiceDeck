# Changelog

All notable changes to VoiceDeck are documented here. The changelog is
maintained in English and Russian; the public history starts at 0.2.0.

Все заметные изменения VoiceDeck фиксируются здесь. Ченджлог ведётся на
английском и русском языках; публичная история начинается с 0.2.0.

## 0.2.0 — 2026-12-10

**English**

First public release. The result of the 0.1.x development cycle
(0.1.0 — 0.1.116) and five consecutive hardening releases after a full
code and security audit of 0.1.110: 0.1.111 — paste/exit, 0.1.112 —
audio/main thread, 0.1.113 — trust boundaries, 0.1.114 — infrastructure,
0.1.115 — residual findings, 0.1.116 — Components GUI-crash hotfix.

### Features

- Dictation via a global hotkey with reliable paste at the cursor:
  clipboard restore/leave, direct typing, terminal handling,
  control-character sanitizing, refusal in elevated windows,
  click-through overlay island.
- Microphone and system-audio capture (WASAPI loopback / PipeWire
  monitor), mute with crash recovery, media pause, audio cues.
- Catalog of 79 models with per-language ratings, native streaming
  models, custom GGUF import, GPU components (Vulkan/CUDA), Silero VAD
  plus long-form chunking.
- History with search, WAV audio, favorites, and a default limit of
  2000 entries (0 = unlimited).
- Translation: local MT (OPUS-MT / M2M100 / NLLB) and LLM/cloud
  providers; local llama.cpp assistant with a bearer key; Anthropic /
  OpenAI-compatible post-processing; external JSON hook; snippets,
  vocabulary, filler words, app modes.
- Seven UI languages; CLI control; LAN sync with end-to-end encryption;
  background auto-updates with minisign signatures and downgrade
  protection.

### Security

- The full audit of 0.1.110 was closed by five hardening releases; every
  finding is fixed or explicitly documented. llama-server is isolated
  (bearer key, no web UI), destructive commands are Studio-gated,
  sync payloads are capped, keys live in the OS credential store.

**Русский**

Первая публичная версия. Итог цикла разработки 0.1.x
(0.1.0 — 0.1.116) и пяти последовательных релизов укрепления по итогам
полного аудита кода и безопасности 0.1.110: 0.1.111 — вставка/выход,
0.1.112 — аудио/главный поток, 0.1.113 — границы доверия,
0.1.114 — инфраструктура, 0.1.115 — остаточные находки, 0.1.116 —
хотфикс GUI-краша «Компонентов».

### Возможности

- Диктовка по глобальному хоткею с надёжной вставкой в курсор:
  clipboard restore/leave, прямая печать, обработка терминалов, очистка
  управляющих символов, отказ при elevated-окне, click-through остров.
- Захват микрофона и системного звука (WASAPI loopback / PipeWire
  monitor), mute с восстановлением после краша, пауза медиа, сигналы.
- Каталог 79 моделей с оценками по языкам, нативные streaming-модели,
  свои GGUF, GPU-компоненты (Vulkan/CUDA), Silero VAD + long-form
  чанкинг.
- История с поиском, WAV, избранным и лимитом 2000 записей
  (0 = без лимита).
- Перевод: локальный MT (OPUS-MT / M2M100 / NLLB) и LLM/облачные
  провайдеры; локальный ассистент llama.cpp с bearer-ключом;
  Anthropic/OpenAI-совместимый post-processing; внешний hook; сниппеты,
  слова, филлеры, app modes.
- 7 языков интерфейса; CLI; LAN-sync с E2E-шифрованием; автообновления
  с minisign-подписью и защитой от даунгрейда.

### Безопасность

- Полный аудит 0.1.110 закрыт пятью релизами укрепления; все находки
  исправлены или явно задокументированы. llama-server изолирован
  (bearer-ключ, без web UI), деструктивные команды только из Studio,
  sync-пейлоады ограничены, ключи в OS credential store.
