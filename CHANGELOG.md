# Changelog

All notable changes to VoiceDeck are documented here. The changelog is
maintained in English and Russian; the public history starts at 0.2.0.

Все заметные изменения VoiceDeck фиксируются здесь. Ченджлог ведётся на
английском и русском языках; публичная история начинается с 0.2.0.

## 0.2.2 — 2026-12-10

**English**

### Added

- Per-app post-processing styles surfaced end-to-end: the Studio App
  modes editor assigns inherit/off/built-in/custom prompts per
  application (the engine already applied them; the docs and this
  changelog now highlight the feature).
- New built-in post-processing provider "VoiceDeck (built-in
  llama.cpp)": cleanup, summaries and assistant actions run through
  the llama.cpp server installed from Components — local one-click
  cleanup without API keys. The server auto-starts with the app when
  this provider is selected.
- Model recommendations account for total system RAM: models too
  large for the machine are demoted and flagged "heavy for this RAM"
  in the Studio model list.
- The default cleanup prompt formats numbers as digits, uses long
  dashes in ranges, and renders enumerations as lists.

### Fixed

- Dictation no longer fails with "no model loaded" after the engine's
  five-minute idle unload, a worker respawn, or an app update: the
  persisted active model is re-activated transparently on the next
  dictation or live stream, so the model you enabled keeps being used
  across idle periods, worker restarts, and updates.

**Русский**

### Добавлено

- Стили постобработки по приложениям доведены до конца: редактор
  App modes в Studio назначает inherit/off/встроенный/свой промпт
  для каждого приложения (движок применял их и раньше; теперь это
  подсвечено в документации и ченджлоге).
- Новый встроенный провайдер постобработки «VoiceDeck (built-in
  llama.cpp)»: очистка, конспекты и ассистент идут через llama.cpp
  сервер из «Компонентов» — локальная очистка в один клик без
  API-ключей. Сервер автостартует вместе с приложением при выборе
  этого провайдера.
- Рекомендации моделей учитывают общий объём ОЗУ: слишком крупные
  модели понижаются и помечаются «Требует много ОЗУ» в списке
  моделей Studio.
- Базовый промпт очистки: числа — цифрами, длинное тире в
  диапазонах, перечисления — списком.

### Исправлено

- Диктовка больше не падает с «no model loaded» после пятиминутной
  idle-выгрузки модели, респавна воркера или обновления приложения:
  сохранённая активная модель прозрачново перезагружается при следующей
  диктовке или живом стриме — включённая модель остаётся рабочей после
  простоев, рестартов воркера и обновлений.

## 0.2.1 — 2026-12-11

**English**

Dependency refresh with API migrations; no user-facing behavior changes
beyond the redesigned README.

### Dependencies

- Major updates with code migrations: zbus 6 (media pause MPRIS on the
  async API), symphonia 0.6 (file decoding), ureq 3 (all HTTP clients),
  windows 0.62 (Windows API bindings), sha2 0.11, argon2 0.6, react 19
  with react-i18next 18, vite 8 with @vitejs/plugin-react 6,
  TypeScript 7, plus minor and patch bumps across the npm and cargo
  lockfiles.
- Updated GitHub Actions pins: checkout 6.0.3 (SHA-256 repositories),
  setup-node 7, artifact actions, sbom-action.

### Documentation

- Redesigned README: hero banner, linked badges, language switcher,
  platform support matrix, documentation table, code-signing policy.

**Русский**

Обновление зависимостей с миграциями API; изменений пользовательского
поведения, кроме нового README, нет.

### Зависимости

- Мажорные обновления с правками кода: zbus 6 (media pause MPRIS на
  async API), symphonia 0.6 (декодирование файлов), ureq 3 (все
  HTTP-клиенты), windows 0.62 (Windows API-биндинги), sha2 0.11,
  argon2 0.6, react 19 с react-i18next 18, vite 8 с
  @vitejs/plugin-react 6, TypeScript 7, а также минорные и патчевые
  обновления npm и cargo lockfiles.
- Обновлены пины GitHub Actions: checkout 6.0.3 (SHA-256 репозитории),
  setup-node 7, artifact actions, sbom-action.

### Документация

- Новый README: hero-баннер, бейджи со ссылками, переключатель языков,
  таблица поддержки платформ, таблица документации, политика подписания.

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
