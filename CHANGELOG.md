# Changelog

All notable changes to VoiceDeck are documented here. The changelog is
maintained in English and Russian; the public history starts at 0.2.0.

Все заметные изменения VoiceDeck фиксируются здесь. Ченджлог ведётся на
английском и русском языках; публичная история начинается с 0.2.0.

## 0.2.14 — 2027-01-01

**English**

### Added

- **TinyASR engine and model pack.** A lightweight CPU-SIMD speech recognizer with native live streaming, punctuation and capitalization, word timestamps and automatic language detection via tinylid. The first pack covers English, Russian and Ukrainian (`tinyasr-en-ru-uk`); the model, Silero VAD, tinylid and paragraph-model files are downloaded directly from Hugging Face at a pinned revision with SHA-256 verification, and user dictionary terms are passed as context phrases. The optional tinypar model adds paragraph/line breaks to batch transcriptions on long texts; live streaming keeps it off so it cannot rewrite already typed text.
- **Live editable streaming draft.** Streaming dictation can show an editable preview draft; manual edits are preserved while new hypotheses arrive, ambiguous revisions offer review choices, and the revision anchor tail is configurable (`live_editor`, `reconcile_tail_words`). While the draft is open, new dictation and update installation are blocked; X/Escape during recording cancels the session, and nothing is inserted automatically by a timeout.
- **Studio search and mode auto-setup.** The Studio overview now has a search box across tabs, cards and setting labels; clicking a result switches to the matching tab (expert mode when needed), scrolls to the control and highlights it. Starting Live captions, Meetings, dictation/streaming, file transcription or translation now fills in missing prerequisites automatically — an installed speech model, microphone source, live-captions language defaults, the streaming switch, file-transcription enablement and translation language defaults — while explicit user choices are preserved.
- **Verified insertion safety.** Standard Windows Edit/RichEdit controls are checked before a suffix append (focus, class, password/read-only, caret), verified after writing, and stopped insertions fall back to the panel, clipboard or nothing with the reason stored in History. Studio exposes the control whitelist, verification switch and fallback policy.
- **Hotkeys, clipboard and CUDA preflight.** macOS supports the Fn dictation key with chord cancellation and suppresses the Caps Lock side effect; macOS preserves a full clipboard snapshot with a transient marker; updates are postponed during stream finalization and the live editor; CUDA runtime/backend packages are blocked before download when the GPU or driver cannot run them (for example GTX 980 Ti with driver 566.36).

- **New speech models in the catalog.** GigaAM v4 Legal — Russian legal/court dictation fine-tune (MIT, Q8_0, 255 MB); Ribbon-1 Clean — English dictation and technical speech with built-in filler cleanup (Parakeet TDT 0.6B v3 base, Q5_K_M, 549 MB; model files AGPL-3.0, see THIRD_PARTY.md). Measured on FLEURS-100 CPU Windows: GigaAM v4 Legal 5.13% WER RU; Ribbon-1 Clean 4.94% WER EN and 5.23% WER RU.
- **LFM3 1.7B in the local assistant list.** LFM3 1.7B Instruct (Q4_K_M, 1.1 GB, LFM Open License 1.0) is a new small model for on-device cleanup and rewriting on modest machines.
- **Fluid Speech Pro and Qwen3-ASR-Enhanced in the model catalog.** Fluid Speech Pro — FluidVoice fine-tune of Parakeet TDT 0.6B v3 for 25 European languages (CC-BY-4.0, Q8_0, 740 MB), converted from the official weights with transcribe.cpp's converter: FLEURS-100 CPU Windows 4.24% WER EN and 4.71% WER RU. Qwen3-ASR-Enhanced 0.6B — hynt fine-tune of Qwen3-ASR 0.6B (Apache-2.0, Q8_0, 850 MB): 3.91% WER EN and 9.01% WER RU.
- **Nemotron-3 diarization (8 voices) as an optional component.** Speaker labels in transcribed files can use NVIDIA Nemotron-3-Diarization (Q8_0 GGUF, 108 MB, OpenMDW-1.1) with up to 8 voices; the existing 4-voice Sortformer component stays the fallback. When Nemotron is installed it is preferred.
- **Translation-only local models: Hy-MT3 1.8B, Index-Translate 2B, MiniTranslator 2B.** When one of them is the active local LLM model, translating uses the model's own prompt with greedy decoding and thinking disabled; otherwise the CTranslate2 worker (OPUS-MT / M2M100 / NLLB) and the regular assistant stay the fallbacks. The model picker shows them only for translation.
- **Punctuation and case restore stage (optional).** A new pipeline step fills in punctuation and capitalization for transcripts that have no marks at all (models like SenseVoice, Voxtral realtime or Cohere), using an optional ONNX model from Components: RUPunct for Russian (711 MB) or a multilingual mmBERT model (268/369/641 MB). Text that already has punctuation is never rewritten; without an installed model the step does nothing.

### Fixed

- **Repeated “Okay.Okay…” hallucination.** Decoder loops made of a single repeated word or period-joined copies (for example `Okay.Okay.Okay…`) are now detected and discarded instead of being pasted after a failed or silent recording; a normal single “Okay” is preserved.
- **TinyASR live mode.** Only finalized words are typed into the target field, so re-decoded tentative words no longer garble live dictation; automatic language waits for a stable detection, and a failed stream is cancelled cleanly before batch salvage reloads the model and preserves the recording.
- **Live editor lifecycle and salvage.** A long edit no longer kills the inference worker or leaves an unowned streaming thread, salvage now finishes through the live editor instead of closing with no insertion, TinyASR live text keeps spaces between finalized and tentative words, and phrase-fallback no longer shows a partial-insert error after the user confirmed the full draft.
- **Streaming recovery and clipboard races.** A failed `stream_feed` retry now re-feeds the lost audio chunk and the drained tail instead of only clearing the error; result-panel X11 restore switches content atomically without reclaiming the selection, `copy_selection` uses native compare-and-restore on macOS and checks the Windows clipboard sequence while holding the clipboard open.
- **Stability, data safety and packaging audit.** Keyboard activation on preview/picker rows, onboarding translations, stale History refreshes, MCP approval retry after a save error, light-theme Ready contrast, sync rollback and payload limits, local site-profile preservation, invalid-UTF-8 History quarantine, caller-cwd CLI paths, per-session meeting-cancel cleanup, crash-spool preservation until publication, model-folder rollback, file diarization cancellation, clipboard failure feedback, Picker timestamps, license files in installed packages, immutable content-addressed component URLs, public APT verification and the demo E2E gate.
- **Follow-up reliability fixes.** Crash-recovery spools are scoped to each dictation session so a second dictation or cancel cannot delete an earlier recording still being recognized; live captions default to the microphone and show the active source in the overlay; the Pages deploy job checks out the APT verifier and keyring; component downloads try the immutable URL and then a verified legacy object while publication is pending; release checks verify packaged artifact versions.
- **Updater and diagnostics hardening.** Update packages are re-verified against the pinned minisign Ed25519 signature before installation; empty/corrupt packages are rejected while the current version keeps running, and installs remain postponed while recording, recognizing or streaming. Crash reports now accept an explicit off-by-default opt-in log tail with home paths, URLs, e-mail addresses and long tokens redacted.
- **Full 0.2.14 audit fixes.** Live editor commands are allowed in the preview capability and cancelling during recording releases the hotkey/audio session; History retranscription no longer deadlocks on decoder-loop warnings; word/segment audio clips use the correct Tauri argument names; output/language settings no longer reset on focus/blur or before prefs load; disabled file transcription stays disabled; download redirects are validated hop-by-hop; prerelease tags cannot publish stable APT/Pages; history WAV files survive failed index updates; streaming tails, phrase fallback, paste verification, updater re-checks, crash log-tail direction, local LLM runtime integrity, warm-start provider selection, sync timestamps, model selection, stale History audio, Studio search keyboard/ARIA, translated locale keys, packaging manifests, release signature verification, CI cleanup-core integration tests and demo/studio regression tests are fixed.
- **Third full audit and release hardening.** Global paste never sends Enter into an active IME composition and compares terminal text without whitespace; failed insertions show a localized error in the island; password fields are never read through UI Automation; typing goes through the clipboard while Punto Switcher runs; selection copy keeps images and files in the clipboard; the Wayland portal closes its previous session and asks for confirmation with a notice and a raised Studio window; the tray flyout has its own capability with only the commands its code calls, duplicate permission files are gone and the command-permission check covers every window; the sync envelope v2 authenticates its version and timestamp and rejects same-timestamp replays; egress rejects IPv4-mapped IPv6 and localhost names, and the updater client follows the same policy including its redirects; MCP dictation control no longer grants file processing, approval cards show the arguments, and the stdio bridge reads port and token from the owner-only discovery file; runtime downloads honour the pinned size, validate Content-Range and treat 416 as complete; a broken local LLM runtime can be reinstalled and a marker without its file manifest is healed once; a rollback downloads and verifies before stopping services; macOS DMG updates require the pinned minisign signature, the release signs the DMG in the sign job and the Fn event-tap constant compiles on macOS; a short word from a very quiet microphone is transcribed instead of discarded; the live captions overlay remembers its monitor; notices are translated in the interface language; settings survive a poisoned lock and damaged files keep a backup; history and vocabulary reads tolerate a broken tail line; recovery spools are per session, survive a quit and old orphan .pcm files are removed; the installer self-tests its Ed25519/BLAKE2b code against RFC vectors; THIRD_PARTY.md now carries a generated inventory of every Rust crate and npm package checked in CI; PowerToys version follows the app; React 19, i18next 27, react-i18next 18 and TypeScript 7 are the new frontend baseline; CI adds a Windows clippy job, a regression-test rule, the MPRIS pause tests and the third-party inventory check.
- **Settings layout gaps.** In “Input and output”, cards now sit in two independent columns on desktop while keeping their original order on narrow screens, so a short card no longer leaves a large empty gap under a taller neighbour.

**Русский**

### Добавлено

- **Движок и пакет TinyASR.** Лёгкий распознаватель речи на CPU SIMD с нативным live-streaming, пунктуацией и регистром, таймстемпами слов и автоопределением языка через tinylid. Первый пакет — английский, русский и украинский (`tinyasr-en-ru-uk`); модель, Silero VAD, tinylid и модель абзацев скачиваются напрямую с Hugging Face по закреплённой ревизии с проверкой SHA-256, а пользовательский словарь передаётся как context phrases. Опциональная модель tinypar добавляет абзацы и переносы в пакетную расшифровку длинных текстов; в live-streaming она отключена, чтобы не переписывать уже введённый текст.
- **Живой редактируемый черновик.** При потоковой диктовке можно открыть редактируемый черновик в preview: ручные правки сохраняются при поступлении новых гипотез, неоднозначные ревизии предлагают выбор, а число слов-якорей настраивается (`live_editor`, `reconcile_tail_words`). Пока черновик открыт, новая диктовка и установка обновлений блокируются; X/Escape во время записи отменяет сессию, автовставки по таймауту нет.
- **Поиск по Studio и автонастройка режимов.** На главной странице Studio появилась строка поиска по вкладкам, карточкам и названиям настроек; клик по результату переключает вкладку (при необходимости режим «Эксперт»), прокручивает к нужному элементу и подсвечивает его. Запуск «Живых субтитров», «Встреч», диктовки/стриминга, расшифровки файлов и перевода теперь сам заполняет недостающие предпосылки — установленную модель распознавания, источник-микрофон, языковые значения живых субтитров, переключатель живого ввода, включение расшифровки файлов и языки перевода — не перезаписывая явный выбор пользователя.
- **Проверяемая безопасность вставки.** Стандартные Edit/RichEdit проверяются перед дозаписью суффикса (фокус, класс, пароль/read-only, курсор), проверяются после записи, а остановленная вставка уходит в панель, буфер или ничего с причиной в истории. В Studio доступны whitelist контролов, проверка после записи и политика fallback.
- **Горячие клавиши, буфер и CUDA preflight.** На macOS поддерживается клавиша Fn с отменой Fn-сочетаний и подавлением Caps Lock; macOS сохраняет полный снимок буфера с transient-меткой; обновления откладываются на время финализации стрима и живого редактора; пакеты CUDA runtime/backend блокируются до скачивания, если GPU или драйвер их не поддерживают (например GTX 980 Ti с драйвером 566.36).

- **Новые речевые модели в каталоге.** GigaAM v4 Legal — файнтюн для российской юридической и судебной диктовки (MIT, Q8_0, 255 МБ); Ribbon-1 Clean — английская диктовка и техническая речь со встроенной чисткой филлеров (база Parakeet TDT 0.6B v3, Q5_K_M, 549 МБ; файлы модели под AGPL-3.0, см. THIRD_PARTY.md). Замеры на FLEURS-100 (CPU Windows): GigaAM v4 Legal 5.13% WER RU; Ribbon-1 Clean 4.94% WER EN и 5.23% WER RU.
- **LFM3 1.7B в списке локального ассистента.** LFM3 1.7B Instruct (Q4_K_M, 1,1 ГБ, LFM Open License 1.0) — новая лёгкая модель для локальной очистки и переписывания на скромных машинах.
- **Fluid Speech Pro и Qwen3-ASR-Enhanced в каталоге моделей.** Fluid Speech Pro — файнтюн Parakeet TDT 0.6B v3 от FluidVoice на 25 европейских языков (CC-BY-4.0, Q8_0, 740 МБ), сконвертирован из официальных весов конвертером transcribe.cpp: FLEURS-100 (CPU Windows) 4.24% WER EN и 4.71% WER RU. Qwen3-ASR-Enhanced 0.6B — файнтюн Qwen3-ASR 0.6B от hynt (Apache-2.0, Q8_0, 850 МБ): 3.91% WER EN и 9.01% WER RU.
- **Диаризация Nemotron-3 (до 8 голосов) как дополнительный компонент.** Метки говорящих в расшифрованных файлах могут ставиться NVIDIA Nemotron-3-Diarization (Q8_0 GGUF, 108 МБ, OpenMDW-1.1) — до 8 голосов; существующий компонент Sortformer на 4 голоса остаётся запасным. Если Nemotron установлен, используется он.
- **Локальные модели только для перевода: Hy-MT3 1.8B, Index-Translate 2B, MiniTranslator 2B.** Если активная локальная модель — одна из них, команда перевода использует родной для модели промпт с жадным декодированием и отключёнными размышлениями; иначе остаются запасные варианты — движок CTranslate2 (OPUS-MT / M2M100 / NLLB) и обычный ассистент. В списке моделей они показываются только для перевода.
- **Этап восстановления пунктуации и регистра (опционально).** Новый шаг конвейера расставляет знаки препинания и заглавные буквы в расшифровках, где пунктуации нет вовсе (модели вроде SenseVoice, Voxtral realtime или Cohere): используется ONNX-модель из «Компонентов» — RUPunct для русского (711 МБ) или мультиязычная mmBERT (268/369/641 МБ). Текст, где знаки уже есть, не трогается; без установленной модели шаг ничего не делает.

### Исправлено

- **Повторяющееся «Okay.Okay…».** Циклы декодера из одного повторяющегося слова или склеенных точками копий (например `Okay.Okay.Okay…`) теперь распознаются и отбрасываются, а не вставляются после сорванной или тихой записи; обычное одиночное «Okay» сохраняется.
- **Live-режим TinyASR.** В целевое поле вставляются только финальные слова, поэтому передекодированные черновые слова больше не портят живую диктовку; автоопределение языка ждёт стабильного результата, а сорванный поток корректно закрывается перед пакетным восстановлением, перезагружающим модель и сохраняющим запись.
- **Жизненный цикл и salvage живого редактора.** Долгая правка больше не убивает воркер распознавания и не оставляет бесхозный поток, salvage доводит текст через живой редактор вместо закрытия без вставки, TinyASR сохраняет пробелы между финальными и черновыми словами, а phrase-fallback не показывает ошибку частичной вставки после подтверждения полного черновика.
- **Восстановление потока и гонки буфера.** Повторная попытка после сбоя `stream_feed` теперь действительно переотправляет потерянный фрагмент и накопленный хвост, а не только очищает ошибку; X11-восстановление result panel атомарно переключает содержимое без перезахвата selection, `copy_selection` использует нативную проверку на macOS и проверку sequence при открытом буфере на Windows.
- **Стабильность, сохранность данных и упаковка.** Клавиатурная активация в preview и picker, переводы онбординга, защита Истории от устаревших обновлений, повтор решения MCP после ошибки записи, контраст статуса Ready в светлой теме, откат Sync и общий лимит пакета, сохранение локальных профилей сайтов, карантин повреждённого UTF-8 в Истории, пути CLI относительно каталога вызывающего процесса, удаление только своих файлов при отмене встречи, сохранение аварийного буфера диктовки до публикации, откат переноса моделей, отмена во время диаризации файла, сообщение об ошибке копирования, даты в Picker, лицензии в установочных пакетах, неизменяемые content-addressed URL компонентов, проверка публичного APT и demo E2E в CI.
- **Дополнительные исправления надёжности.** Аварийные буферы восстановления привязаны к сессии диктовки, поэтому вторая диктовка или отмена не удаляют предыдущую запись, пока она ещё распознаётся; живые субтитры по умолчанию слушают микрофон и показывают источник в оверлее; job `deploy` в Pages получает скрипт проверки APT и keyring; загрузка компонентов сначала пробует неизменяемый URL, а затем проверенный legacy-объект, пока новый объект не опубликован; проверки релиза сверяют версии упакованных артефактов.
- **Усиление обновлений и диагностики.** Пакеты обновлений повторно проверяются по закреплённой подписи minisign Ed25519 перед установкой; пустые/повреждённые пакеты отклоняются, текущая версия продолжает работать, а установка по-прежнему откладывается на время записи, распознавания или стриминга. В crash-отчёт теперь можно явно включить хвост лога (по умолчанию выключен), при этом домашние пути, URL, e-mail и длинные токены редактируются.
- **Исправления полного аудита 0.2.14.** Команды живого редактора разрешены в capability окна preview, а отмена во время записи освобождает hotkey/аудио-сессию; перетранскрибация History больше не зависает на предупреждении decoder loop; аудио-клипы слов/сегментов используют правильные имена аргументов Tauri; настройки вывода/языка не сбрасываются при focus/blur и до загрузки prefs; отключённая файловая транскрибация остаётся отключённой; редиректы загрузок проверяются на каждом хопе; prerelease не может опубликоваться в stable APT/Pages; WAV в History переживает ошибки обновления индекса; исправлены хвост streaming, phrase fallback, проверка вставки, повторная проверка обновлений, направление хвоста лога, целостность локального LLM-рантайма, выбор провайдера warm-start, метки времени Sync, выбор модели, устаревшее аудио History, клавиатура/ARIA поиска Studio, переводы новых строк, упаковочные манифесты, проверка подписей релиза, интеграционные тесты cleanup-core в CI и регрессионные E2E-тесты.
- **Третий полный аудит и усиление выпуска.** Глобальная вставка не отправляет Enter во время активной композиции IME и сравнивает текст в терминалах без пробелов; неудачная вставка показывает локализованную ошибку в индикаторе; поля паролей не читаются через UI Automation; при запущенном Punto Switcher ввод идёт через буфер; копирование выделения сохраняет картинки и файлы в буфере; портал Wayland закрывает предыдущую сессию и просит подтверждения уведомлением с подъёмом окна Studio; у flyout своя capability только с вызываемыми им командами, дубли файлов разрешений удалены, проверка прав покрывает все окна; конверт sync v2 аутентифицирует версию и метку времени и отклоняет повтор с той же меткой; egress отклоняет IPv4-mapped IPv6 и имена localhost, клиент обновлений следует той же политике с учётом редиректов; «управление диктовкой» в MCP больше не даёт доступ к файлам, карточка подтверждения показывает аргументы, stdio-мост берёт порт и токен из owner-only discovery-файла; загрузка runtime соблюдает закреплённый размер, проверяет Content-Range и считает 416 завершением; сломанный локальный LLM-runtime переустанавливается, а маркер без манифеста файлов лечится один раз; откат версии скачивает и проверяет пакет до остановки служб; macOS-обновление требует minisign-подпись, релиз подписывает DMG в job подписи, а константа Fn-события компилируется на macOS; короткое слово с очень тихого микрофона уходит в распознавание вместо сброса; оверлей живых субтитров помнит свой монитор; уведомления переводятся на язык интерфейса; настройки переживают отравленный мьютекс, повреждённый файл сохраняет резервную копию; чтение истории и словаря терпит битую строку в хвосте; спулы восстановления привязаны к сессии, переживают выход, старые осиротевшие .pcm удаляются; установщик проверяет свой код Ed25519/BLAKE2b по векторам RFC; THIRD_PARTY.md получил генерируемый инвентарь всех Rust-крейтов и npm-пакетов с проверкой в CI; версия PowerToys следует за приложением; новые базовые версии фронтенда — React 19, i18next 27, react-i18next 18 и TypeScript 7; в CI добавлены Windows clippy, правило регрессионного теста, тесты паузы MPRIS и проверка инвентаря.
- **Пустоты в настройках.** В разделе «Ввод и вывод» на десктопе карточки разложены в две независимые колонки, а на узких экранах сохранён исходный порядок, поэтому короткая карточка больше не оставляет большой пустой промежуток под высокой соседкой.

## 0.2.13 — 2026-12-31

**English**

### Added

- **macOS (Apple Silicon) parity.** Native dictation with paste/clipboard and Accessibility-aware input, foreground app detection, permission setup card with System Settings shortcuts, local ONNX cleanup (ru-v38/en-v3), local translation worker and model packages, local llama.cpp Metal assistant, ScreenCaptureKit system-audio capture and Meetings on macOS 13+, MediaRemote media pause, and manual DMG updates with SHA-256 verification from the release `SHA256SUMS`.
- **Linux parity and distribution.** Vulkan ASR backend module, local translation worker and model packages, llama.cpp Vulkan runtime, Wayland GlobalShortcuts portal hotkeys, verified component hashes (`scripts/check-component-pins.py`) and declared `.deb` dependencies.
- **Cleanup model `ru-v38`.** Cased model input (case, punctuation and protected terms reach the model), meaning-preservation guards for negations and repair constructions, per-channel int8 export, bundled-version upgrade over older caches, signed over-the-air manifest verification, cache self-healing and safer update pruning.
- **Hotkeys and updates.** Per-shortcut Reset/Clear buttons, “Reset all hotkeys” that preserves behaviour settings, capturing a shortcut suspends global hotkeys/hooks, one startup notice for occupied shortcuts, and desktop toast actions for available/staged updates.

### Fixed

- **Audit fixes across the board.** Delivery queue recovery and import storage plans, caption tail/stop handling, picker stale searches and focus, assistant result-panel copy snapshots and clipboard restore (ownership-aware on Linux, native single-call compare-and-restore on macOS, valid clipboard owner on Windows), auto-submit field verification before Enter (including multiline clipboard paste on macOS), cleanup manifest trust and TOCTOU hardening, Wayland portal sender validation, hotkey reset semantics, macOS ScreenCaptureKit callback lifetime and audio timing, DMG update integrity, and macOS 11/12 runtime capability gating.
- **Security and platform hardening.** macOS focused-field reads are scoped to the target PID, system tool paths are absolute, outgoing update/cleanup HTTP requests are HTTPS-only, and the unused updater JavaScript capability/dependency was removed.
- **Documentation and CI.** README platform matrices in English/Russian now match the shipped capabilities; Linux CI pins components, macOS check runs core/cleanup/main tests and builds the DMG, and GitHub Actions uses the supported `macos-15` runner.

**Русский**

### Добавлено

- **Паритет macOS (Apple Silicon).** Нативная диктовка со вставкой через буфер и Accessibility, определение активного приложения, карточка разрешений с переходами в Системные настройки, локальная ONNX-очистка (ru-v38/en-v3), локальный перевод (воркер и пакеты моделей), локальный ассистент llama.cpp на Metal, захват системного звука через ScreenCaptureKit и режим «Совещания» на macOS 13+, пауза медиа через MediaRemote и ручные DMG-обновления с проверкой SHA-256 по `SHA256SUMS` релиза.
- **Паритет и поставка Linux.** Vulkan-модуль ASR, локальный перевод (воркер и модели), Vulkan-runtime llama.cpp, горячие клавиши Wayland через GlobalShortcuts portal, проверка хешей компонентов (`scripts/check-component-pins.py`) и объявленные зависимости `.deb`.
- **Модель очистки `ru-v38`.** Вход модели с регистром и пунктуацией (защищённые термины доходят до модели), guard-проверки сохранения смысла для отрицаний и ремонтных конструкций, per-channel int8 экспорт, обновление встроенной версии поверх старых кэшей, проверка подписанного OTA-манифеста, самовосстановление кэша и более безопасная очистка старых версий.
- **Горячие клавиши и обновления.** Кнопки «Сброс»/«Очистить» у каждой клавиши, «Сбросить все горячие клавиши» без сброса поведения, приостановка глобальных хоткеев и хуков во время захвата комбинации, одно уведомление о занятых сочетаниях при старте и кнопки действий в desktop-тостах обновлений.

### Исправлено

- **Исправления аудита.** Восстановление очереди доставки и планы импорта истории, хвост и остановка субтитров, устаревшие поиски и фокус Picker, снимки буфера и восстановление при Copy ответа ассистента (владение selection на Linux, нативный compare-and-restore на macOS, валидный владелец буфера на Windows), проверка поля перед автоотправкой (включая многострочную вставку через буфер на macOS), доверие к манифестам очистки и защита от TOCTOU, проверка отправителя сигналов Wayland portal, семантика сброса хоткеев, время жизни колбэков и тайминг тишины ScreenCaptureKit, целостность DMG-обновлений и корректный `platform_caps` на macOS 11/12.
- **Безопасность и платформы.** Чтение поля через Accessibility на macOS ограничено целевым PID, системные утилиты вызываются по абсолютным путям, исходящие запросы обновлений/очистки — только HTTPS, удалены неиспользуемые updater-capability и JS-зависимость.
- **Документация и CI.** Матрицы платформ в README (EN/RU) приведены к фактическим возможностям; Linux CI проверяет пины компонентов, macOS check запускает тесты ядра/очистки/основного крейта и собирает DMG, GitHub Actions использует поддерживаемый раннер `macos-15`.

## 0.2.12 — 2026-12-30

**English**

### Added

- **Live Bilingual Overlay.** A never-focusable floating overlay shows live offline subtitles for system audio or the microphone with a local translation: source line, translation, adjustable font size and background opacity, an optional History entry per session, and a toggle hotkey (`Ctrl+Alt+L`). Segments use VAD pauses plus a bounded drop-oldest queue so captions stay near real time; no cloud requests are made.
- **Paste Last Picker.** `Ctrl+Alt+V` now opens the recent dictations picker with search, Cleaned/Raw toggle, keyboard navigation, copy and re-insert into the window that was active before the picker opened. The picker refuses to open during recording and can never paste twice from a double Enter.
- **Assistant Result Panel.** Assistant answers are routed by a single delivery resolver (`auto | always insert | always panel`): short answers in an available field are inserted, while long answers (over 280 chars), denylisted/secure/terminal targets or unavailable fields open a floating result panel with Copy and close. Copy restores the previous clipboard after 20 seconds when it still holds the answer. History stores `delivery=insert|panel` and can reopen a panel result.
- **Reliable Delivery.** A crash-safe persistent FIFO delivery queue serializes transcription delivery by start order (monotonic `seq`, TTL configurable via `delivery_queue_ttl_secs`, default 60 s) and recovers pending items after a restart. Idempotent insertion snapshots the target field before pasting, suppresses duplicates, confirms the text after the paste and records `insert_confirmed | duplicate_suppressed | insert_unverified | insert_failed` in History; the clipboard-restoring fallback chain is unchanged.
- **Import Hub.** Settings → System & Logs → Import Hub imports dictionary rules, snippets and history from a VoiceDeck backup or generic JSON/JSONL/CSV/TXT exports (Wispr Flow / Superwhisper / generic labels) with preview counts, stable deduplication and idempotent re-import. Imported history keeps original timestamps, gets `source=import` and an `external_id`; one failing importer does not block the others.

### Fixed

- **Interface language.** Selecting “Auto” no longer flips the UI to English or shows the `Invalid language tag: auto` error card: the preview window no longer passes the literal `auto` into i18next and invalid language tags are ignored when syncing windows.
- **Delivery, captions, picker and Import Hub audit fixes.** Delivery waiting items are persisted and ordered against pending crash-recovery rows, journal failures are reported as degraded instead of Ready, private/history-disabled text never reaches the queue file, and crash recovery verifies the target field (or copies to the clipboard for manual recovery) instead of blindly pasting twice; auto-submit no longer reports a false insertion failure after the field is cleared. Live captions drain the tail on stop and resize the overlay for large fonts; source changes are blocked while capturing. The picker ignores stale searches, lets focused action buttons handle Enter themselves, retries after temporary errors and opens from the Wayland shortcut. The result panel receives real streamed provider chunks and repeated Copy keeps the original clipboard snapshot. Import Hub parses native History JSON exports, multiline CSV and plain TXT correctly, canonicalizes timestamps, keeps preview/apply counts aligned, reports repeated file rows/malformed JSONL lines, and uses stable keys for undated rows.
- **Second audit pass.** History changes after an import preview now reject apply, and previews are bound to the file name, detected format and source, so a TXT confirmation cannot be applied as CSV. Recovery discards old private/history-disabled queue items without copying them, respects auto-submit to avoid repeating a sent message, and reports degraded when no queue path exists. Import Hub recognizes meeting exports with `trigger=manual`, multiline CSV, plain TXT punctuation, decimal timestamps and invalid calendar dates, counts repeated file rows, and reports malformed JSONL lines with original line numbers. Picker blocks Enter while a new search is pending and keeps the original target window for retrying Insert. Live captions keep draining the tail after a stop timeout and cannot re-open the card from a late ASR response; the overlay re-anchors above the bottom edge when it grows. The result panel restores the clipboard atomically on Windows, and paste verification happens right before auto-submit.

**Русский**

### Добавлено

- **Живые субтитры и перевод.** Плавающий оверлей, который никогда не забирает фокус, показывает субтитры системного звука или микрофона в реальном времени с локальным переводом: строка оригинала, перевод, настраиваемые размер шрифта и прозрачность фона, опциональное сохранение сеанса в Историю и горячая клавиша (`Ctrl+Alt+L`). Фразы режутся по паузам VAD, ограниченная очередь отбрасывает устаревшие черновики; облачные запросы не используются.
- **Выбор последней диктовки.** `Ctrl+Alt+V` теперь открывает список последних диктовок с поиском, переключением «Чистый/Исходный», навигацией с клавиатуры, копированием и повторной вставкой в окно, активное до открытия списка. Список не открывается во время записи и защищён от двойной вставки при двойном Enter.
- **Панель результата ассистента.** Ответы ассистента проходят через единый резолвер доставки (`авто | всегда вставлять | всегда панель`): короткий ответ в доступном поле вставляется, а длинный (свыше 280 символов), защищённое/терминальное/запрещённое приложение или недоступное поле открывают плавающую панель с копированием и закрытием. Копирование возвращает прежний буфер обмена через 20 секунд, если там всё ещё лежит ответ. В истории хранится `delivery=insert|panel`, ответ можно открыть из истории повторно.
- **Надёжная доставка.** Персистентная FIFO-очередь доставки сериализует тексты по порядку начала транскрипции (монотонный `seq`, TTL в `delivery_queue_ttl_secs`, по умолчанию 60 с) и восстанавливает ожидающие элементы после перезапуска. Идемпотентная вставка снимает снимок поля до вставки, подавляет дубли, подтверждает текст после вставки и пишет в историю `insert_confirmed | duplicate_suppressed | insert_unverified | insert_failed`; цепочка fallback с восстановлением буфера обмена не изменена.
- **Import Hub.** В «Система и логи» → Import Hub импортируются правила словаря, сниппеты и история из бэкапа VoiceDeck или универсальных экспортов JSON/JSONL/CSV/TXT (метки Wispr Flow / Superwhisper / общий экспорт) с предпросмотром количества, стабильной дедупликацией и идемпотентным повторным импортом. Импортированная история сохраняет исходные таймстемпы, получает `source=import` и `external_id`; сбой одного импортёра не блокирует остальные.

### Исправлено

- **Язык интерфейса.** Выбор «Авто» больше не переключает интерфейс на английский и не показывает карточку `Invalid language tag: auto`: окно предпросмотра больше не передаёт строку `auto` в i18next, а невалидные коды языка игнорируются при синхронизации окон.
- **Исправления аудита доставки, субтитров, Picker и Import Hub.** Ожидающие элементы очереди доставки сохраняются на диск и учитываются в порядке вместе с pending-записями после сбоя; ошибка записи журнала даёт режим degraded вместо Ready; текст приватных приложений и при выключенной истории не попадает в файл очереди; аварийное восстановление проверяет поле (или кладёт текст в буфер для ручного восстановления) вместо слепой повторной вставки; автоотправка больше не показывает ложную ошибку вставки после очистки поля. Живые субтитры при остановке дообрабатывают хвост и меняют высоту оверлея под крупный шрифт; смена источника во время записи заблокирована. Picker игнорирует устаревшие результаты поиска, отдаёт Enter сфокусированным кнопкам, повторяет действие после временной ошибки и открывается с Wayland-горячей клавиши. Панель результата получает реальные потоковые чанки провайдера, а повторное копирование сохраняет исходный снимок буфера. Import Hub корректно читает нативный JSON-экспорт истории, многострочный CSV и обычный TXT, нормализует даты, согласует preview/apply, сообщает о повторах и повреждённых строках JSONL и использует стабильные ключи для записей без даты.
- **Второй проход аудита.** Изменение истории после предпросмотра импорта теперь отклоняет применение, а подтверждение привязано к имени файла, определённому формату и источнику — подтверждение TXT больше не принимается для CSV. Восстановление удаляет старые приватные элементы очереди и элементы с выключенной историей без копирования в буфер, учитывает автоотправку, чтобы не повторять отправленное сообщение, и сообщает degraded при отсутствии пути журнала. Import Hub распознаёт экспорт встреч с `trigger=manual`, многострочный CSV, пунктуацию обычного TXT, десятичные timestamp и несуществующие даты, считает повторяющиеся строки файла и указывает исходные номера повреждённых строк JSONL. Picker блокирует Enter во время нового поиска и сохраняет исходное целевое окно для повтора вставки. Живые субтитры дообрабатывают хвост после таймаута остановки и не включают карточку поздним ответом ASR; оверлей заново привязывается к нижнему краю при увеличении. Панель результата атомарно восстанавливает буфер обмена на Windows, а проверка поля перед автоотправкой выполняется непосредственно перед Enter.

## 0.2.11 — 2026-12-29

**English**

### Added

- **MCP controls and integrations.** MCP tools are split into domains
  (`dictionary.read`, `history.read`, `models.read`, `dictation.trigger`,
  `files.trigger`) with approval modes, session/always grants and in-app
  approval cards; an append-only JSONL audit log records calls before and
  after execution. New tools cover the dictionary, history search, models and
  triggers, and an authenticated `voicedeck --mcp-stdio` bridge connects
  desktop MCP clients.
- **Ordered output pipeline.** Output steps (snippets, voice commands,
  cleanup, dictionary, trailing space) run in a configurable order, with
  per-app overrides, a Try preview for each step, and the applied step list in
  History.
- **Dictionary upgrades.** Sounds-like aliases (`Term <~ alias`), `heard =>`
  deletion rules, decode-time vocabulary bias (off / normal / strong), and a
  portable `voicedeck-dictionary` v1 JSON format with preview, merge and undo.
- **Per-site profiles.** Domain and URL-path profiles with normalized host
  matching extend app profiles; on Windows the active browser URL is looked up
  through UI Automation, and History stores the app, host, profile and match
  source.
- **History and audio.** Transcripts store word timings and export proper
  SRT/VTT subtitles; the loopback API returns segments/words in `verbose_json`
  and serves `/v1/history/{id}/subtitles`; clicking a word or speaker row plays
  its audio clip in History.
- **Files and meetings.** File transcription accepts up to three-hour lectures,
  the queue holds 500 active jobs, and the picker selects multiple files at
  once; files longer than 60 minutes get a diarization notice. Auto-detected
  meetings show a cancellable five-second confirmation countdown with a config
  hotkey and API/MCP endpoints.
- **Hotkeys, overlay and startup.** Side-specific modifiers (`lctrl`,
  `rshift`, `ralt`, …) and configurable cancel modes (instant, double, off);
  long dictations show a transcription progress percentage on the island; a
  model preload switch controls startup loading and reports its elapsed time.
- **Cleanup and catalog.** A deterministic Russian spelling guard handles
  unambiguous pairs before the cleanup model. The catalog adds **Whisper Large
  v3 Turbo RU-EN Code-Switch** for Russian speech with English technical terms
  and **Qwen3-ASR 0.6B zh-TW** for Taiwan Mandarin and Mandarin-English
  code-switching — now 94 ASR models plus the language-ID detector (95
  entries).

### Changed

- **Polishing order.** Deterministic dictionary rules still run after the
  spelling guard and before/after the cleanup model according to the configured
  pipeline; custom words and aliases stay protected.
- **Logging and diagnostics.** Model preload logs its real result and elapsed
  milliseconds; log files and stderr pass through one redaction boundary.

### Fixed

- **Installer and GPU fallback.** Windows installers once again include the
  `ggml-cpu-*.dll` backends (missing since 0.2.8 because of a Windows path
  separator bug), the release workflow verifies their presence, and a GPU model
  load failure retries on CPU and quarantines the failing backend.
- **History privacy and playback.** Turning history off during capture discards
  the active crash spool, and an in-flight callback or capture start can no
  longer recreate it; retranscription cancel is scoped to its owner; word clip
  playback rejects stale responses and non-recording files.
- **Updates.** Staged packages are bound to their channel; a channel switch
  clears pending availability and staged files; late manifests, in-flight
  checks and manual installations revalidate the channel before showing or
  installing anything.
- **File transcription API.** Decode errors use stable error codes, failed
  files are recorded, OpenAI-compatible errors map to HTTP 400, and m4a/mp4/mov
  files with `moov` at the end are accepted.
- **Reliability and CI.** MCP audit writes are serialized and approvals queue
  independently; word timings stay monotonic across overlapped chunks; the
  SourceForge cleanup workflow succeeds when credentials are absent.

### Security

- Log records redact secret-named JSON keys, query parameters, authorization
  headers, bearer tokens and registered credential values; MCP audit entries
  keep metadata without leaking call payloads.

**Русский**

### Добавлено

- **Управление MCP и интеграции.** Инструменты MCP разделены на домены
  (`dictionary.read`, `history.read`, `models.read`, `dictation.trigger`,
  `files.trigger`) с режимами подтверждения, правами на сессию/навсегда и
  карточками одобрения в приложении; JSONL-журнал аудита записывает вызовы до
  и после выполнения. Добавлены инструменты словаря, поиска по истории,
  моделей и триггеров, а аутентифицированный мост `voicedeck --mcp-stdio`
  подключает настольные MCP-клиенты.
- **Упорядоченный конвейер вывода.** Шаги вывода (сниппеты, голосовые
  команды, очистка, словарь, пробел в конце) выполняются в настраиваемом
  порядке, с переопределением для приложений, предпросмотром Try для каждого
  шага и списком применённых шагов в Истории.
- **Словарь.** Алиасы по звучанию (`Term <~ alias`), правила удаления
  `heard =>`, сила словарных подсказок при распознавании (выкл / обычная /
  сильная) и переносимый формат `voicedeck-dictionary` v1 с предпросмотром,
  слиянием и отменой.
- **Профили сайтов.** Профили по домену и пути URL с нормализованным
  совпадением хоста дополняют профили приложений; в Windows активный URL
  браузера определяется через UI Automation, а История хранит приложение, хост,
  профиль и источник совпадения.
- **История и аудио.** В записях хранятся таймкоды слов и экспортируются
  полноценные субтитры SRT/VTT; loopback API отдаёт сегменты/слова в
  `verbose_json` и поддерживает `/v1/history/{id}/subtitles`; клик по слову
  или реплике спикера проигрывает её аудиофрагмент в Истории.
- **Файлы и встречи.** Расшифровка файлов принимает лекции до трёх часов,
  очередь держит 500 активных задач, а выбор файлов работает пакетно; для
  файлов длиннее 60 минут показывается уведомление о диаризации. Для
  автоопределённых встреч добавляется отменяемый пятисекундный обратный
  отсчёт с настраиваемым хоткеем и эндпоинтами API/MCP.
- **Хоткеи, островок и запуск.** Различаются левые и правые модификаторы
  (`lctrl`, `rshift`, `ralt`, …), режимы отмены диктовки (мгновенно, двойное
  нажатие, выкл), длинные диктовки показывают процент распознавания на
  островке, переключатель предзагрузки модели управляет загрузкой при старте и
  сообщает затраченное время.
- **Полировка и каталог.** Детерминированная проверка русской орфографии
  обрабатывает однозначные пары до модели полировки. В каталог добавлены
  **Whisper Large v3 Turbo RU-EN Code-Switch** для русской речи с английскими
  техническими терминами и **Qwen3-ASR 0.6B zh-TW** для тайваньского мандарина
  и смешанной китайско-английской речи — теперь 94 ASR-модели плюс детектор
  языка (95 записей).

### Изменено

- **Порядок полировки.** Детерминированные правила словаря по-прежнему идут
  после орфографической проверки и до/после модели полировки согласно
  настроенному конвейеру; свои слова и алиасы защищены.
- **Журналирование и диагностика.** Предзагрузка модели пишет реальный
  результат и время в миллисекундах; логи и stderr проходят через единую
  границу сокрытия секретов.

### Исправлено

- **Установщик и откат GPU.** В установщик Windows снова попадают бэкенды
  `ggml-cpu-*.dll` (их не было с 0.2.8 из-за ошибки с разделителем пути в
  Windows), release-workflow проверяет их наличие, а ошибка загрузки модели на
  GPU повторяется на CPU с карантином сбойного бэкенда.
- **Приватность истории и воспроизведение.** Выключение истории во время
  записи удаляет активный аварийный spool, и ни уже начавшийся колбэк, ни
  запоздавший запуск захвата не могут создать его снова; отмена повторной
  расшифровки привязана к владельцу; воспроизведение фрагментов слов
  отбрасывает устаревшие ответы и не читает посторонние аудиофайлы.
- **Обновления.** Подготовленный пакет привязан к своему каналу; смена канала
  очищает доступность и staged-файлы; запоздавшие манифесты, идущие проверки и
  ручная установка перепроверяют канал до показа или установки.
- **API расшифровки файлов.** Ошибки декодирования используют стабильные коды,
  неудачные файлы сохраняются в истории, ошибки OpenAI-совместимого API
  возвращают HTTP 400, а m4a/mp4/mov с `moov` в конце принимаются.
- **Надёжность и CI.** Записи MCP-аудита сериализованы, подтверждения встают в
  независимую очередь; таймкоды слов остаются монотонными на стыках
  перекрывающихся чанков; workflow очистки SourceForge завершается успешно без
  учётных данных.

### Безопасность

- В логах скрываются секретные JSON-ключи, параметры запросов, заголовки
  авторизации, bearer-токены и зарегистрированные значения учётных данных;
  записи MCP-аудита хранят метаданные без утечки содержимого вызовов.

## 0.2.10 — 2026-12-28

**English**

### Added

- **English polish model and clear processing layers.** Polish picks a model
  by the text language (VoiceDeck_RUv37, VoiceDeck_ENv3, VoiceDeck_Multiv1);
  the AI card lists every installed model with its size, and the switch that
  used to say "Remove filler words" is now the master Polish switch. The AI
  card groups the 16 named processing styles by purpose, keeps your own
  prompts on top, and explains the style selector.
- **Dictation settings:** number style — as spoken, always digits, or spelled
  out in words; «ё» → «е»; a "Save to History" switch; pre-roll audio before
  the hotkey up to 3 seconds; a profanity filter that masks Russian swear
  words with asterisks (only hashes of word forms ship in the app, no word
  list); spoken emoji commands ("эмодзи улыбка", "emoji heart", …); a "Delete
  word" voice command; and a preview window before insertion with
  "Insert corrected / Insert original" (8-second timeout, Esc cancels).
- **More ways to start:** a "Translate the selection" hotkey (default
  `ctrl+alt+y`: local translation first, then the AI provider; result in the
  translation window or in place of the selection), and a ready-made term-set
  catalogue in Dictionary & Rules (Russian IT slang; services and
  technologies) with one-click add/remove.
- **Files and meetings:** speaker diarization for files (experimental,
  optional Sortformer component, Voice N labels, Markdown/SRT/VTT export),
  audio/video file associations with drag-and-drop on the shortcut, sidecar
  `.txt` next to the source file, clipboard copy and "Show in folder";
  interrupted meeting recordings are recovered into History at the next start.
- **Sentence shaping and accessibility:** optional final period, one sentence
  per line and sentence-start capitals; island size scale (compact/normal/
  large); single-key pedal hotkeys (F1–F24, Caps Lock and more); reduced
  motion; a daily activity chart with WPM and time saved in Overview.
- **Local project context (optional):** `@file`, `@symbol` and branch mentions
  resolve from chosen project folders with `.gitignore` and secret/binary
  filtering.
- **Other additions:** a custom models folder (moving models reloads the active
  model; no file is overwritten), a download speed limit (KB/s), a quiet
  microphone notice, a global hotkey status check, and History entries with the
  app name, transcript variants, tags and a processing summary.

### Changed

- **Polish and AI:** the three layers (speech recognition, built-in Polish,
  optional AI) are named and separated consistently; AI styles cover everyday
  writing, work, public posts, sales, development and tasks, plus your own
  prompts.
- **Catalog:** new Moonshine Base Ukrainian and Moonshine Tiny Ukrainian
  models — the catalog now has 92 ASR models plus the language-ID detector
  (93 entries).
- **Norm-preserving cleanup:** numbers are protected from cleanup rewrites
  one-to-one; date/time, phone and unit formatting refined; spoken paragraph
  and line breaks kept.
- **Updates:** installer and `install.ps1` wait for a running VoiceDeck;
  update checks no longer run on asset-only releases.
- **Downloads:** polish models and runtime components are served only from
  the project CDN (`files.voicedeck.dev`); GitHub Releases carry only
  VoiceDeck installer releases.

### Fixed

- **Paste safety:** a changed foreground window, a full disk and post-insert
  keys are gated; pasting into a terminal works directly; failed pastes can
  open an app of your choice (Notepad by default) with the transcript.
- **Audio and CPU:** audio capture no longer starts silently over a running
  meeting (a notice appears); short replies and quiet microphones are kept;
  neural Polish runs without AVX2 and falls back to rule-based Polish on x86
  CPUs without SSE4.2, with a notice in the AI card.
- **Reliability:** decoder loops are retried once and reported; meetings can be
  stopped and recovered; `hotkey.json` is written atomically and damaged files
  are kept; a panic in one view no longer blanks the window.

### Security

- zbus updated to 6.9.0 with a dated exception for the transitive 5.19.0
  advisory (Linux only, expires 2027-01-31); settings bundles cannot enable
  the loopback API/MCP, choose a paste fallback program or change the update
  channel; internal helper scripts and local paths are removed from the public
  tree, guarded by CI.

**Русский**

### Добавлено

- **Английская модель полировки и понятные слои обработки.** Полировка сама
  выбирает модель по языку текста (VoiceDeck_RUv37, VoiceDeck_ENv3,
  VoiceDeck_Multiv1); карточка ИИ показывает все установленные модели с
  размером, а бывший переключатель «убирать слова-паразиты» стал общим
  выключателем Полировки. Карточка ИИ группирует 16 именованных стилей по
  назначению, ваши промты остаются сверху, и поясняет выбор стиля.
- **Настройки диктовки:** стиль чисел — как в речи, всегда цифрами или
  прописью; «ё» → «е»; переключатель «Сохранять историю»; предзапись аудио до
  3 секунд до нажатия хоткея; фильтр мата, заменяющий русские матерные слова
  звёздочками (в приложении только хеши словоформ, словаря слов нет);
  голосовые эмодзи («эмодзи улыбка», «emoji heart», …); голосовая команда
  «удали слово»; окно предпросмотра перед вставкой с выбором «Вставить
  исправленное / Оригинал» (таймаут 8 секунд, Esc отменяет).
- **Больше способов запустить:** хоткей «Перевести выделение» (по умолчанию
  `ctrl+alt+y`: сначала локальный перевод, потом провайдер ИИ; результат в
  окне перевода или вместо выделения) и готовые наборы терминов в «Словаре и
  правилах» (русский ИТ-сленг; сервисы и технологии) с добавлением и
  удалением одним нажатием.
- **Файлы и встречи:** диаризация файлов (экспериментально, опциональный
  компонент Sortformer, метки «Голос N», экспорт Markdown/SRT/VTT),
  ассоциации аудио/видеофайлов с перетаскиванием на ярлык, `.txt` рядом с
  исходником, копирование в буфер и «Показать в папке»; прерванная запись
  встречи восстанавливается в Истории при следующем запуске.
- **Форматирование предложений и доступность:** точка в конце предложения,
  предложение с новой строки и заглавные в начале предложений; масштаб
  островка (компактный/обычный/крупный); одиночные клавиши-педали (F1–F24,
  Caps Lock и другие); уменьшение анимаций; график активности за 14 дней с
  WPM и сэкономленным временем в «Обзоре».
- **Локальный контекст проекта (опционально):** упоминания `@файл`, `@символ`
  и ветки находят файлы в выбранных папках проекта с учётом `.gitignore` и
  фильтрацией секретов и бинарных файлов.
- **Другое:** своя папка моделей (перенос с перезагрузкой активной модели, без
  перезаписи файлов), ограничение скорости загрузки (КБ/с), уведомление о
  тихом микрофоне, проверка статуса глобального хоткея, записи Истории с
  названием приложения, вариантами транскрипта, тегами и сводкой обработки.

### Изменено

- **Полировка и ИИ:** три слоя (распознавание речи, встроенная Полировка,
  опциональный ИИ) названы и разделены последовательно; стили ИИ покрывают
  обычную переписку, работу, публичные посты, продажи, разработку и задачи,
  плюс ваши собственные промты.
- **Каталог:** добавлены Moonshine Base Ukrainian и Moonshine Tiny Ukrainian —
  теперь в каталоге 92 ASR-модели плюс детектор языка (93 записи).
- **Бережная очистка:** числа защищены от искажений при очистке один-к-одному;
  уточнено форматирование дат/времени, телефонов и единиц измерения; голосовые
  переносы строк и абзацев сохраняются.
- **Обновления:** установщик и `install.ps1` ждут закрытия запущенного
  VoiceDeck; проверки обновлений не срабатывают на релизах без установщика.
- **Загрузки:** модели полировки и компоненты среды скачиваются только с
  CDN проекта (`files.voicedeck.dev`); на GitHub Releases остаются только
  релизы установщика VoiceDeck.

### Исправлено

- **Безопасность вставки:** смена активного окна, полный диск и клавиши после
  вставки проверяются; прямая вставка в терминалы; при ошибке вставки можно
  открыть выбранное приложение (по умолчанию Блокнот) с готовым текстом.
- **Аудио и процессор:** захват звука больше не запускается молча поверх идущей
  встречи (появляется уведомление); короткие реплики и тихие микрофоны не
  теряются; нейросетевая Полировка работает без AVX2, а на x86-процессорах без
  SSE4.2 автоматически переключается на режим правил с пометкой в карточке ИИ.
- **Надёжность:** зацикливание декодера повторяется один раз и сообщается;
  встречи можно остановить и восстановить; `hotkey.json` пишется атомарно,
  повреждённый файл сохраняется; паника в одном разделе больше не гасит всё
  окно.

### Безопасность

- zbus обновлён до 6.9.0 с датированным исключением для транзитивного 5.19.0
  (только Linux, до 2027-01-31); импорт бандла настроек не может включить
  Loopback API/MCP, назначить программу резервного открытия или сменить канал
  обновлений; служебные скрипты и локальные пути убраны из публичного дерева,
  за этим следит CI.

## 0.2.9 — 2026-12-24

**English**

### Added

- **Teach a word by voice.** Studio → Vocabulary gained a wizard: say a term
  five times — twice on its own and in three carrier phrases — see what the
  recogniser actually heard, and confirm which spellings should be corrected.
  Confirmed pairs are saved to the dictionary as voice rules.
- **Learn from your own corrections.** Off by default. When switched on,
  VoiceDeck reads the field your dictation landed in once, at the next
  dictation, and learns which words you fixed. Replaced words become
  dictionary pairs; anything left untouched counts against a candidate. Pairs
  are applied only after repeating without contradictions, never run for
  private apps or translated output, and can be forgotten in one click.
- Dictionary rules keep provenance: manual and voice rules carry badges in the
  shared word list, and learned pairs are listed in the dictionary tab with
  their evidence.
- Cleanup output can be shaped: paragraph breaks and bullet lists now have
  separate switches.
- Cleanup model updates over the air: a model version carries its own
  manifest, the newest compatible version wins, and the update index is
  checked once a day in the background. Updates are refused when the model
  needs a different label schema or a newer app.
- Catalog addition: GigaAM Multilingual v2 fine-tune for Russian with English
  terms (88 ASR models plus the language-ID detector, 89 catalog entries).

### Changed

- The Russian cleanup model moved to ru-v37: paragraph and list output,
  intro words at sentence starts, unit normalization (`5 кг`, `12%`) and a
  stricter colon guard. The AI card shows the active model version and can
  check for an update on demand.
- Recording a wizard take owns the microphone: dictation refuses to start and
  says why, and the take file is deleted as soon as it has been recognised.

### Fixed

- The Linux ONNX runtime for the cleanup model was missing from the public
  release assets, so Linux installs silently fell back to rule-based cleanup.
  The asset is published and the download was verified end to end.

### Security

- The signed model catalog was re-signed with a new release key; clients trust
  the key embedded in this build. Old builds keep verifying the old catalog.
- Cleanup model updates accept only an index signed by that same key, and the
  file names inside it cannot leave the model directory.
- Word pairs learned from corrections never leave the device: they are
  excluded from settings exports and from importing someone else's bundle.

**Русский**

### Добавлено

- **Обучение слову голосом.** В Studio → «Словарь» появился мастер: скажите
  термин пять раз — дважды отдельно и в трёх фразах, — посмотрите, что
  услышала модель, и подтвердите, какие написания надо исправлять.
  Подтверждённые пары сохраняются в словарь как голосовые правила.
- **Обучение по вашим исправлениям.** По умолчанию выключено. Если включить,
  VoiceDeck один раз читает поле, куда попала диктовка, при следующей диктовке
  и запоминает, какие слова вы поправили. Заменённые слова становятся парами
  словаря; нетронутые — работают против кандидата. Пары применяются только
  после повтора без противоречий, никогда не срабатывают для приватных
  приложений и перевода, и забываются одной кнопкой.
- Правила словаря помнят происхождение: ручные и голосовые правила несут
  бейджи в общем списке, а выученные пары показаны в «Словаре» вместе со своей
  статистикой.
- Форму вывода очистки можно настроить: у абзацев и списков теперь отдельные
  переключатели.
- Обновление модели очистки по воздуху: версия модели несёт свой манифест,
  побеждает самая новая совместимая версия, а индекс обновлений проверяется
  раз в сутки в фоне. Обновление отклоняется, если модели нужна другая схема
  меток или более новый билд приложения.
- Каталог: файнтюн GigaAM Multilingual v2 для русского с английскими
  терминами (88 ASR-моделей и определитель языка, 89 записей каталога).

### Изменено

- Русская модель очистки обновлена до ru-v37: абзацы и списки, вводные слова
  в начале предложений, нормализация единиц (`5 кг`, `12%`) и более строгая
  защита двоеточий. В карточке ИИ видно активную версию модели и есть кнопка
  проверки обновления.
- Запись дубля мастера владеет микрофоном: диктовка не запускается и прямо
  говорит почему, а файл дубля удаляется сразу после распознавания.

### Исправлено

- В публичных ассетах релиза не было Linux-рантайма ONNX для модели очистки,
  поэтому на Linux тихо включались правила вместо модели. Ассет опубликован,
  загрузка проверена полностью.

### Безопасность

- Подписанный каталог моделей переподписан новым релизным ключом; клиенты
  доверяют ключу, встроенному в эту сборку. Старые сборки продолжают
  проверять старый каталог.
- Обновление модели очистки принимает только индекс, подписанный этим же
  ключом, а имена файлов внутри него не могут выйти за папку модели.
- Пары слов, выученные по исправлениям, не покидают устройство: они не
  попадают в экспорт настроек и не импортируются из чужого файла.

## 0.2.8 — 2026-12-18

**English**

### Added

- Built-in on-device Russian text cleanup model: removes fillers and
  repetitions, repairs self-corrections, restores punctuation, capitalization
  and quotes. It downloads once from the official CDN, is verified by SHA-256,
  works offline afterwards and falls back to deterministic cleanup rules when
  unavailable.
- Deterministic normalization after recognition: Russian phone numbers,
  technical identifiers (`cleanup_int8.onnx`), Wi-Fi spellings and dictionary
  replacements. The cleanup runs before optional LLM polish.
- Dictionary replacement pairs in the form `wrong => right`: the Studio History
  entry editor now supports inline text editing with **Save** and
  **Save & remember**, which derives replacement rules from the changed
  fragments. Pair rules are excluded from ASR prompts and cloud LLM glossaries.
- Catalog additions: GigaAM-Dev and GigaAM-Dev 10K community fine-tunes,
  QwenCleo-ASR 1.7B, ivrit.ai Whisper Large v3 Turbo, NB-Whisper Medium,
  KB-Whisper Medium, Underdog Bark 3.0 / Pro / Clean and Granite Speech 5.0
  470M TurboCTC Multilingual (87 ASR models plus the language-ID detector,
  88 catalog entries); Russian descriptions for ASR and local LLM model cards
  with English fallback.
- Windows/Linux parity for components, GPU selection, local translation, local
  LLM and Wayland input; FLEURS-based STT benchmark tooling.
- Complete interface localization for ten major languages: English, Russian,
  Simplified Chinese, Hindi, Spanish, French, Arabic, Brazilian Portuguese,
  German and Japanese, with a CI guard that checks key and placeholder parity.
- History pagination (load older entries beyond the first 100) and exact
  backend-provided 24-hour volume statistics; local cleanup/editing counters
  are exposed in History stats for future model-quality review.

### Changed

- History entries edited manually are marked with an edit action and keep the
  previous text; automatic replacement rules are stored as dictionary pairs.
- Studio manual update checks now follow the selected stable/beta channel and
  the backend update state; GitHub Releases is the primary manifest source and
  the project domain is the fallback.
- Local LLM and runtime component progress is derived from the actual file
  sizes reported by the backend; update channel changes trigger an immediate
  re-check.
- The Russian cleanup model runs only on Russian or mixed Russian/English
  text; pure English dictation uses the safe rule-based cleanup until a
  dedicated English model is shipped.
- Deterministic normalization now formats spoken dates and times
  (`пятнадцатого марта` → `15 марта`, `в три часа тридцать минут` → `в 3:30`)
  and typographic phone separators, and runs before the cleanup model so model
  punctuation cannot break technical identifiers, Wi-Fi terms or phone
  formatting (`cleanup_int8` stays intact).
- Numeric settings fields keep a draft while typing and clamp on blur/Enter;
  language-detector installation reports errors and times out after five
  minutes; switches and playback controls expose accessible labels.

### Fixed

- Crash when a phrase started with a technical-symbol command such as
  `нижнее подчёркивание …` (out-of-bounds index in the ITN token pass).
- Cleanup runtime hardening: model, tokenizer and ONNX Runtime files are
  checked against the embedded manifest on every load; downloads are size
  capped; release builds ignore development path overrides.
- Dynamic backend hardening: unexpected modules in the backend directory are
  quarantined before the ggml loader scans it, `GGML_BACKEND_PATH` injection is
  disabled, and only bundled CPU modules or manifest-verified GPU modules load.
- History and settings safety: transient settings read errors no longer
  overwrite the file with defaults, malformed history JSONL lines are
  quarantined before a rewrite, and the diagnostics log tail handles non-ASCII
  logs.
- Studio UI races and data safety: assistant results cannot be applied to a
  different history entry after switching selection, save errors are shown,
  history/recovery deletion asks for confirmation, search and tag writes are
  race-safe, and settings save failures are reported and rolled back safely.
- Dictionary and LLM integration: replacement pairs no longer leak into the
  polish glossary; custom vocabulary input is bounded and sanitized.
- Updates and release safety: channel switches bypass the UI throttle,
  prerelease tags skip winget cleanly, published releases cannot be overwritten
  by a workflow rerun, release builds use `--locked`, SignPath tokens are
  scoped to signing steps only, and installer/APT validation was tightened.
  Updater signatures are produced in a separate job without build scripts or
  npm/cargo credentials; the Windows and Linux one-line installers verify the
  pinned minisign signature and signed version before installing; the Pages
  APT job runs without npm and the SourceForge mirror pins the published host
  key fingerprint; the Snap recipe pins the AppImage checksum.
- Hotkey state lock is released before slow capture/streaming shutdown work,
  so status, cancel and CLI controls no longer wait on a dying session.
- Cleanup model no longer rewrites an utterance-final question mark into a
  period, and the Linux AppImage ignores the host `xapp-gtk3-module` GTK
  module that only produced confusing startup warnings on Linux Mint.
- Miscellaneous: history chat input/term caps, non-atomic export/status writes
  replaced with atomic writes, formatting worker shutdown on poisoned lock,
  sync envelope replay rejection, fixed `{{gb}}` interpolation in local-LLM
  model cards, and missing translations/interpolation fixes for profile and
  snippet hints.

**Русский**

### Добавлено

- Встроенная локальная модель очистки русского текста: убирает слова-паразиты
  и повторы, исправляет самоисправления, восстанавливает пунктуацию, регистр и
  кавычки. Скачивается один раз с официального CDN, проверяется по SHA-256,
  дальше работает офлайн и при недоступности переключается на детерминированные
  правила.
- Детерминированная нормализация после распознавания: российские номера
  телефонов, технические идентификаторы (`cleanup_int8.onnx`), написание Wi-Fi
  и замены из словаря. Очистка выполняется до необязательной LLM-полировки.
- Пары замен в словаре вида `неправильно => правильно`: в истории Studio
  появилось встроенное редактирование текста с кнопками **Сохранить** и
  **Сохранить и запомнить**, которая сама составляет правила замены по
  изменённым фрагментам. Пары не попадают в промпты ASR и облачный глоссарий
  LLM.
- Каталог: модели GigaAM-Dev и GigaAM-Dev 10K, QwenCleo-ASR 1.7B, ivrit.ai
  Whisper Large v3 Turbo, NB-Whisper Medium, KB-Whisper Medium, Underdog Bark
  3.0 / Pro / Clean и Granite Speech 5.0 470M TurboCTC Multilingual (всего 87
  ASR-моделей и определитель языка, 88 записей каталога); русские описания
  карточек ASR- и локальных LLM-моделей с английским запасным вариантом.
- Паритет Windows/Linux для компонентов, выбора GPU, локального перевода,
  локального LLM и ввода Wayland; набор инструментов STT-бенчмарка на базе
  FLEURS.
- Полная локализация интерфейса на десять популярных языков: английский,
  русский, упрощённый китайский, хинди, испанский, французский, арабский,
  бразильский португальский, немецкий и японский; добавлена CI-проверка
  совпадения ключей и подстановок.
- Подгрузка старых записей истории (сверх первых 100) и точная статистика
  объёма за 24 часа с бэкенда; в статистику истории добавлены локальные
  счётчики работы очистки и правок для будущего анализа качества модели.

### Изменено

- Отредактированные вручную записи истории получают действие «edit» и хранят
  прежний текст; автоматические правила замены сохраняются как пары словаря.
- Ручная проверка обновлений в Studio учитывает выбранный канал stable/beta и
  состояние бэкенда; основным источником манифеста стал GitHub Releases,
  зеркало на домене проекта — запасным.
- Прогресс локального LLM и runtime-компонентов считается по реальным размерам
  файлов из бэкенда; смена канала обновлений сразу запускает проверку.
- Русская модель очистки запускается только для русского или смешанного
  русско-английского текста; чисто английская диктовка проходит через безопасные
  правила до появления отдельной английской модели.
- Детерминированная нормализация теперь форматирует произнесённые даты и время
  (`пятнадцатого марта` → `15 марта`, `в три часа тридцать минут` → `в 3:30`)
  и типографские разделители телефонов, а также выполняется до модели очистки,
  чтобы её пунктуация не ломала технические идентификаторы, Wi-Fi и телефоны
  (`cleanup_int8` остаётся целым).
- Числовые поля настроек хранят черновик при вводе и ограничивают значение по
  потере фокуса/Enter; установка детектора языка показывает ошибку и таймаут
  через пять минут; переключатели и управление воспроизведением получили
  доступные подписи.

### Исправлено

- Падение при диктовке фразы, начинающейся с команды технического символа
  вроде `нижнее подчёркивание …` (выход за границы массива в ITN).
- Усилена защита runtime очистки: модель, токенизатор и ONNX Runtime
  проверяются по встроенному манифесту при каждой загрузке, размер загрузки
  ограничен, релизные сборки игнорируют отладочные переопределения путей.
- Усилена защита динамических бэкендов: посторонние модули в каталоге
  бэкендов помещаются в карантин до сканирования загрузчиком ggml,
  инъекция `GGML_BACKEND_PATH` отключена, загружаются только встроенные
  CPU-модули или проверенные по манифесту GPU-модули.
- Безопасность истории и настроек: временная ошибка чтения больше не
  перезаписывает настройки значениями по умолчанию, повреждённые строки
  JSONL истории сохраняются в карантин перед перезаписью, а хвост лога в
  диагностике корректно обрабатывает не-ASCII логи.
- Гонки и сохранность данных в UI Studio: результат ассистента нельзя
  применить к другой записи после переключения, ошибки сохранения видны,
  удаление записей и восстановления требует подтверждения, поиск и теги
  защищены от гонок, а ошибки сохранения настроек показываются и безопасно
  откатываются.
- Связка словаря и LLM: пары замен больше не попадают в глоссарий полировки;
  ввод пользовательского словаря ограничен и очищен.
- Обновления и релизная безопасность: смена канала обходит UI-троттлинг,
  prerelease-теги корректно пропускают winget, повторный запуск workflow не
  перезаписывает опубликованный релиз, релизные сборки используют `--locked`,
  токен SignPath доступен только шагам подписи, проверки установщика и APT
  ужесточены. Подписи обновлений создаются в отдельном job без сборочных
  скриптов и без npm/cargo-доступа; однострочные установщики Windows и Linux
  проверяют закреплённую minisign-подпись и подписанную версию перед
  установкой; APT-job на Pages работает без npm, зеркало SourceForge
  закрепляет отпечаток хостового SSH-ключа, а Snap-рецепт — контрольную сумму
  AppImage.
- Блокировка состояния хоткея отпускается до медленных операций остановки
  захвата и потоковой расшифровки, поэтому статус, отмена и CLI-управление
  больше не ждут завершения умирающей сессии.
- Модель очистки больше не заменяет вопросительный знак в конце фразы на
  точку, а Linux AppImage игнорирует хостовый GTK-модуль `xapp-gtk3-module`,
  который давал только непонятные предупреждения при запуске в Linux Mint.
- Разное: ограничения ввода и числа термов в чате истории, атомарные записи
  экспорта/статуса вместо обычных, завершение worker перевода при отравленном
  мьютексе, отклонение повторно отправленных sync-конвертов, исправленная
  подстановка `{{gb}}` в карточках локального LLM и интерполяции подсказок
  профиля и сниппетов.

## 0.2.7 — 2026-12-15

**English**

### Added

- Per-app post-insert keystroke profiles: Return, Tab or Esc after paste with
  a configurable delay; blocked in private apps, secure prompts and when the
  target window changed.
- History re-transcription: pick another installed model, watch per-chunk
  progress, cancel between chunks and keep the previous transcript/model as
  a revision.
- Pre-flight dictation gate blocks a session with a structured notice when no
  speech model is installed or no microphone is available, and opens the
  relevant Studio tab.
- Auto language decision metadata (`language`, `language_source`) is stored
  on History entries, including single-language model defaults.
- Dictionary edits are recorded on History entries (`dictionary_applied`,
  `applied_dictionary_rules`) with term, before/after text and spans in the
  final transcript.
- Distribution: one-command installers for Windows and Linux, a signed APT
  repository, Homebrew tap automation, winget manifest workflow, SourceForge
  mirror, interactive GitHub Pages demo, Nix derivation and a Flatpak
  source-build manifest.
- Signed ASR model catalog registry (minisign signature verified at startup)
  and a central outbound endpoint policy for AI providers, downloads and
  update manifests.
- Per-operation LLM time budgets (dictation, explicit commands, long tasks)
  configurable in settings; provider prompt-cache markers and cached-token
  metrics; a stable sorted glossary prefix for better prompt caching.

### Changed

- Windows and Linux builds are distributed under GPL-3.0-or-later; README,
  site and packaging metadata updated.
- Local streaming previews use LocalAgreement-2: only the common prefix of
  consecutive hypotheses is committed while tentative text stays in the island.
- An explicitly selected microphone is a strict binding: if it is unavailable,
  dictation fails with a clear message instead of silently using another
  microphone; the actual device is stored on the History entry.
- Linux capture uses a native ALSA backend that lists capture hints without
  opening every PCM and filters playback-only devices.
- Long-form overlap stitching never concatenates a word cut at a chunk
  boundary and avoids duplicating a single repeated word at the seam.
- Structured startup warmup and silent-ASR reason notices
  (`asr.model_load_failed`, `asr.warmup_failed`, `asr.decoder_stalled`,
  `asr.empty_transcript`).

### Fixed

- Runtime archive extraction rejects path traversal, absolute paths, symlinks,
  hardlinks and special files, strips setuid/setgid bits and cleans partial
  staging directories on failure.
- Dictionary application respects whole-token boundaries with punctuation,
  symbols, hyphenated and multi-word terms, CJK substring rules and Latin-only
  fuzzy correction; edit offsets match the final cleaned History text.
- Post-insert keystrokes re-check the target window and secure input after the
  configured delay.
- A model that fails startup warmup resets the worker so the next dictation
  re-loads and re-probes it instead of reusing a broken decoder.
- The llama-server bearer key is written atomically to a unique 0600 temporary
  file and removed on stop; it is passed through `--api-key-file` when the
  server supports it.

**Русский**

### Добавлено

- Профили пост-вставки для приложений: Return, Tab или Esc после вставки с
  настраиваемой задержкой; блокируются в приватных приложениях, защищённом
  вводе и при смене целевого окна.
- Повторная расшифровка из истории: выбор другой установленной модели,
  прогресс по чанкам, отмена между чанками и сохранение прежнего текста и
  модели как ревизии.
- Предполётная проверка диктовки блокирует сессию структурированным
  уведомлением, если нет модели или микрофона, и открывает нужную вкладку
  Studio.
- Метаданные автовыбора языка (`language`, `language_source`) сохраняются в
  истории, включая значения по умолчанию для одноязычных моделей.
- Правки словаря записываются в историю (`dictionary_applied`,
  `applied_dictionary_rules`) с термином, текстом до/после и позициями в
  итоговой расшифровке.
- Дистрибуция: установщики одной командой для Windows и Linux, подписанный
  APT-репозиторий, автоматизация Homebrew tap, workflow манифестов winget,
  зеркало SourceForge, интерактивное демо на GitHub Pages, Nix-деривация и
  манифест сборки из исходников для Flatpak.
- Подписанный реестр каталога ASR-моделей (проверка подписи minisign при
  запуске) и единая политика исходящих эндпоинтов для AI-провайдеров,
  загрузок и манифестов обновлений.
- Бюджеты времени LLM на операцию (диктовка, явные команды, длинные задачи)
  с настройкой в параметрах; маркеры prompt cache провайдеров и метрика
  кэшированных токенов; стабильный отсортированный глоссарий в префиксе
  промпта для лучшего кэширования.

### Изменено

- Сборки Windows и Linux распространяются под GPL-3.0-or-later; README, сайт
  и метаданные пакетов обновлены.
- Предпросмотр локального стриминга использует LocalAgreement-2: фиксируется
  только общий префикс соседних гипотез, а предположительный текст остаётся
  в острове.
- Явно выбранный микрофон привязывается строго: если он недоступен, диктовка
  завершается понятной ошибкой, а не переключается молча на другой микрофон;
  фактическое устройство сохраняется в истории.
- Захват на Linux использует нативный бэкенд ALSA, который перечисляет
  подсказки захвата без открытия каждого PCM и отфильтровывает устройства
  только для воспроизведения.
- Сшивание overlap при длинных расшифровках больше не склеивает слово,
  разрезанное на границе чанка, и не дублирует одиночное повторяющееся слово
  на стыке.
- Структурированные уведомления о прогреве при старте и причинах тихой ASR
  (`asr.model_load_failed`, `asr.warmup_failed`, `asr.decoder_stalled`,
  `asr.empty_transcript`).

### Исправлено

- Распаковка runtime-архивов отклоняет path traversal, абсолютные пути,
  симлинки, жёсткие ссылки и специальные файлы, снимает биты setuid/setgid и
  удаляет частичный staging-каталог при ошибке.
- Применение словаря учитывает границы целых токенов со знаками препинания,
  символами, дефисами и многословными терминами, правила CJK-подстрок и
  нечёткую коррекцию только для латиницы; смещения правок совпадают с
  итоговым очищенным текстом истории.
- Пост-вставка клавиши повторно проверяет целевое окно и защищённый ввод
  после настроенной задержки.
- Модель, провалившая прогрев при старте, сбрасывает worker, поэтому
  следующая диктовка заново загружает и проверяет её, а не использует
  сломанный декодер.
- Bearer-ключ llama-server записывается атомарно в уникальный временный файл
  с правами 0600 и удаляется при остановке; передаётся через `--api-key-file`,
  если сервер это поддерживает.

## 0.2.6 — 2026-12-14

**English**

### Added

- One AI processing switch now covers dictation cleanup, assistant commands,
  a deterministic inline calculator and bilingual answers. Cleanup models
  advertise polish / translate / both, and the picker filters by category.
- Session ASR throughput: p50/p95/max real-time factor, audio and inference
  seconds via `GET /asr-stats` and the `voicedeck_asr_stats` MCP tool.
- Recovery buffer: failed and recent successful dictations stay available for
  24 hours with retry, copy and delete.
- Unified notices: inference, capture, model-download and paste problems share
  one deduplicated, dismissible stream.
- Cloud consent: a remote AI provider requires Never / This session / Always;
  local endpoints never ask, and every decision is recorded in a local audit
  log.
- File transcription queue: drop or pick audio and video files, follow progress,
  cancel between chunks, and get a History entry with the original filename
  and status. The token-protected `POST /v1/transcriptions`,
  `GET /v1/transcriptions/{id}` endpoints and matching MCP tools are available.

### Changed

- Live dictation pauses queued file chunks at chunk boundaries.
- The file picker accepts video containers, and the queue stays usable while
  another file is running.

### Fixed

- Punctuation rule files now honor their `language` field: rules tagged with
  another base language are skipped while untagged/`auto` files always apply;
  `zh-hans`/`en-US` match their base language.
- The setup checklist reports the real global-hotkey registration state and
  marks Wayland sessions as experimental instead of ready.
- Repeated audible-but-empty transcripts publish structured
  `asr.empty_transcript` / `asr.worker_recycled` notices with the
  `empty_transcript` reason and restart the engine worker.
- Cached CI builds stay on a portable x86 baseline and no longer SIGILL on a
  different runner CPU.
- AI status reports a blocked cloud consent instead of claiming readiness.
- Short dictations on models that already punctuate and capitalize can skip
  the LLM cleanup call; the threshold and switch are configurable and the
  history records `cleanup_skipped` with its reason and a quality warning.
- Live end words: configurable per-language terminators stop a native
  live-streaming dictation when they appear at the tail of the committed
  prefix, with `stop_reason = end_word` stored on the history entry.
- `voicedeck --doctor --json` returns a versioned structured report with
  check IDs, statuses, messages and fix commands; the same check registry
  runs in the background at startup and collapses failures into one notice.
- Installer uninstall removes exactly the files recorded at install time
  (including future CPU modules) and no longer uses wildcards in a user
  folder; the local build version fallback is `0.0.0-dev`.
- Hardening after the 0.2.6 audit: AI and consent fields are blocked in
  imported settings bundles, legacy AI toggles stay in sync with the master
  switch, trailing commands require a real command phrase, Unicode-safe intent
  and calculator parsing no longer depend on lowercase byte offsets, file jobs
  hold the worker gate, MCP file tools respect read-only mode, cloud fallback
  decisions are audited, and recovery retry/notice state stays consistent.
- Hardening after the second 0.2.6 audit: end words ignore CJK/Unicode
  punctuation and quotes, support subtagged languages and multi-word tails;
  the streaming worker no longer races the hotkey lock and records the real
  stop reason (limit, vad_silence); cleanup skip is limited to untranslated
  default-style text with catalog-only model metadata; imported settings clamp
  new fields; the settings editor shows sanitized end words; doctor reports
  unreadable settings and bounds the startup probe; installer uninstall uses
  only the manifest when present; Windows CLI modes attach the parent console.

**Русский**

### Добавлено

- Единый переключатель обработки ИИ теперь охватывает полировку диктовки,
  команды ассистента, детерминированный калькулятор прямо в тексте и
  двуязычные ответы. Модели помечаются как полировка / перевод / оба, а
  выбор модели фильтруется по категории.
- Статистика ASR за сессию: p50/p95/max RTF, секунды аудио и инференса через
  `GET /asr-stats` и MCP-инструмент `voicedeck_asr_stats`.
- Буфер восстановления: неудачные и последние успешные диктовки доступны
  24 часа с повтором, копированием и удалением.
- Единый канал уведомлений: проблемы инференса, захвата, загрузки моделей и
  вставки собраны в один поток с дедупликацией и скрытием.
- Согласие на облако: удалённый AI-провайдер требует выбора «Никогда / Эта
  сессия / Всегда»; локальные адреса не спрашивают, а все решения пишутся в
  локальный журнал аудита.
- Очередь расшифровки файлов: перетащите или выберите аудио/видео, следите за
  прогрессом, отменяйте между чанками и получайте запись истории с исходным
  именем файла и статусом. Доступны защищённые токеном
  `POST /v1/transcriptions`, `GET /v1/transcriptions/{id}` и MCP-инструменты.

### Изменено

- Живая диктовка приостанавливает файловые чанки на границе чанка.
- Выбор файла принимает видеоконтейнеры, а очередь остаётся доступной, пока
  обрабатывается другой файл.

### Исправлено

- JSON-файлы правил пунктуации теперь учитывают поле `language`: правила с
  другим базовым языком пропускаются, а файлы без языка и `auto` применяются
  всегда; `zh-hans`/`en-US` сопоставляются с базовым языком.
- Чеклист настройки показывает реальное состояние регистрации глобального
  хоткея, а Wayland-сессия помечается как экспериментальная, а не готовая.
- Повторные «аудио есть, текста нет» публикуют структурированные уведомления
  `asr.empty_transcript` / `asr.worker_recycled` с причиной `empty_transcript`
  и перезапускают worker движка.
- Кэшированные CI-сборки используют переносимый x86-базис и больше не падают
  с SIGILL на другом процессоре runner'а.
- Статус ИИ сообщает о заблокированном облачном согласии вместо ложной
  готовности.
- Короткие диктовки на моделях, которые уже ставят пунктуацию и регистр,
  могут пропускать вызов ИИ-очистки; порог и переключатель настраиваются, а
  история хранит `cleanup_skipped`, причину и предупреждение о качестве.
- Голосовые end words: настраиваемые терминаторы по языкам останавливают
  native live-диктовку, когда слово оказывается в хвосте стабильного
  префикса; в истории сохраняется `stop_reason = end_word`.
- `voicedeck --doctor --json` возвращает версионированный структурированный
  отчёт с id проверок, статусами, сообщениями и fix-командами; тот же реестр
  проверок запускается в фоне при старте и сворачивает ошибки в одно
  уведомление.
- Uninstall установщика удаляет ровно файлы из манифеста установки
  (включая будущие CPU-модули) и не использует wildcard в папке
  пользователя; fallback версии локальной сборки — `0.0.0-dev`.
- Усиление после аудита 0.2.6: поля ИИ и согласия блокируются при импорте
  настроек, старые переключатели ИИ синхронизированы с мастер-переключателем,
  команды в хвосте требуют явной командной фразы, разбор интентов и
  калькулятора безопасен для Unicode-регистра, файловые задачи удерживают
  worker-gate, MCP-инструменты файлов уважают режим только-чтение, решения о
  cloud-fallback пишутся в аудит, а состояния повтора и уведомлений
  согласованы.
- Усиление после второго аудита 0.2.6: end words игнорируют пунктуацию и
  кавычки CJK/Unicode, поддерживают подтеги языков и длинные хвосты; потоковый
  worker больше не гоняется с hotkey-локом и пишет реальную причину остановки
  (limit, vad_silence); пропуск ИИ-очистки ограничен непереведённым текстом
  со стилем по умолчанию и метаданными только каталожных моделей; импорт
  настроек ограничивает новые поля; редактор настроек показывает очищенные
  end words; doctor сообщает о нечитаемых настройках и ограничивает стартовую
  проверку; uninstall использует только манифест при его наличии; CLI-режимы
  Windows подключают консоль родителя.

## 0.2.5 — 2026-12-14

**English**

### Added

- Voice editing: select text, press the edit shortcut (Ctrl+Alt+E by
  default), speak an instruction, and the edited text replaces the
  selection. Repeating the gesture refines the result.
- A Vocabulary page: suggestions drawn from your last 300 dictations,
  with counts and reasons, one-click Add/Ignore and an optional AI
  ranking from the configured cleanup model.
- Ask your history: a Chat page answers questions about your own
  dictations and cites the entries it used.
- User-editable punctuation rules: JSON files in the punctuation folder
  map spoken words to punctuation, support multi-word phrases and apply
  on the next dictation without a restart.
- A localhost-only HTTP API with a bearer token: status, last transcript
  and dictation start/stop/cancel/toggle for agents and scripts.
- An MCP endpoint at POST /mcp with read tools and separate, optional
  dictation control.
- Crash recovery: while recording, the raw input is spooled; after a
  crash the leftover spool becomes a History entry you can re-transcribe.
- Crash reports: a panic writes a sanitized local report that you can
  preview, copy, open as a prefilled GitHub issue or delete. Nothing is
  sent automatically.
- Update channels: stable and beta, staged rollout by percentage, and
  one-click rollback to an older signed release.
- Right-to-left support: Arabic and Hebrew locales; the layout direction
  follows the language. The navigation is translated and the remaining
  keys fall back to English until they are translated.
- Resumable cleanup-model downloads: interrupted downloads resume with
  an HTTP Range request, SHA-256 is verified, and the previous model
  file is restored if an update fails.
- The engine keeps the active model loaded while a recording or
  transcription is in progress, so a long session never pays for a
  reload of the same model.
- Snippet variables: `{{clipboard}}`, `{{date}}`, `{{first_name}}`
  and `{{email}}` expand inside snippets; the name and e-mail live in
  the cleanup settings.
- A setup checklist on the Overview: model, microphone, hotkey and
  session are checked after launch, with a one-click fix link and a
  dismiss button. The checklist is a guide, not a gate.
- Undo the last dictation with Ctrl+Alt+Z, and restore the raw
  transcript of the last insertion (without cleanup) from the flyout.
- A reproducible speech-to-text benchmark harness
  (`scripts/stt-bench.py`) with WER/CER and RTF, plus a Benchmarks
  section in the README.
- A Hugging Face mirror setting: model downloads can go through an
  https mirror while the catalog keeps its original URLs.
- License labels on model cards, so the license of every downloadable
  model is visible before the download.

### Changed

- The Tauri commands and events shared by the core and the UI are
  checked against a single contract in CI.
- Very short phrases (fewer than three words) and models without the
  cleanup capability skip the cleanup round-trip instead of paying for
  a request that cannot improve them.
- Settings now carry an explicit schema version; older files migrate
  the legacy `translate_to_english` flag to `translate_to` on the first
  load and are rewritten once.
- The translation worker is checked against its packaged SHA-256 at
  every spawn, and the local LLM runtime records a hash manifest of
  every file at install and verifies it before starting. A replaced
  runtime component is refused with a reinstall hint.
- CI and release jobs use the repository-pinned Rust 1.99.1 instead of
  whichever stable release happens to be current.
- Update checks go through `voicedeck.dev` first and fall back to
  GitHub Releases. The site redirect can be repointed later without
  shipping a new build.
- Security hardening from the release audit: sensitive commands are
  Studio-only, settings bundles can no longer enable providers, hooks
  or a model mirror, and a failed settings read never overwrites the
  file.
- Crash recovery writes only the active session and never while the
  microphone is muted; a recovered clip is stored before its spool is
  removed, and a crash report no longer embeds the log tail.
- A private-app dictation never creates a crash-recovery spool, so its
  audio cannot appear in History after an unexpected exit.
- A local-LLM status check removes only the dead process it inspected;
  a newer launch keeps its process and endpoint.

### Fixed

- Linux release builds now use a portable SSE4.2/AVX/F16C CPU floor and
  CI refuses native C/C++ builds. The 0.2.4 Linux binary could crash
  with "Illegal instruction" on CPUs without AVX-512.
- The engine now recycles the worker after repeated silent
  transcripts, so a wedged decoder no longer produces empty dictations
  until the app is restarted.
- Worker recycling and idle unload no longer leave queued requests
  waiting for their full timeout, and the panic hook cannot deadlock on
  the logger.
- Linux device discovery no longer probes every ALSA PCM on the command
  thread; playback-only devices are hidden and capture falls back to any
  working input.

**Русский**

### Добавлено

- Голосовая правка: выделите текст, нажмите хоткей правки (по
  умолчанию Ctrl+Alt+E), скажите, что изменить, — результат заменит
  выделение. Повтор жеста дорабатывает текст.
- Страница «Словарь»: рекомендации по последним 300 диктовкам с
  частотой и причиной, добавление и игнорирование в один клик и
  опциональный отбор моделью очистки.
- «Спросить историю»: страница чата отвечает на вопросы по вашим
  диктовкам и цитирует использованные записи.
- Пользовательские правила пунктуации: JSON-файлы в папке punctuation
  сопоставляют произнесённые слова и знаки, поддерживают фразы из
  нескольких слов и применяются со следующей диктовки без перезапуска.
- Локальный HTTP API только на localhost с bearer-токеном: статус,
  последний транскрипт и управление диктовкой для агентов и скриптов.
- MCP-эндпоинт POST /mcp: инструменты чтения и отдельное опциональное
  управление диктовкой.
- Восстановление после краха: во время записи звук пишется в
  spool-файл; после краха он превращается в запись истории, которую
  можно расшифровать заново.
- Отчёты о крашах: паника сохраняет очищенный локальный отчёт, который
  можно посмотреть, скопировать, открыть как заполненный GitHub issue
  или удалить. Ничего не отправляется автоматически.
- Каналы обновлений: stable и beta, поэтапный rollout по проценту и
  откат на более старый подписанный релиз в один клик.
- Поддержка RTL: арабская и ивритская локали; направление интерфейса
  следует за языком. Навигация переведена, остальные ключи до перевода
  показываются на английском.
- Возобновляемая загрузка моделей очистки: прерванная загрузка
  продолжается по HTTP Range, SHA-256 проверяется, предыдущий файл
  модели восстанавливается при ошибке обновления.
- Движок не выгружает активную модель, пока идёт запись или
  транскрипция, поэтому долгая сессия не платит за повторную загрузку.
- Переменные сниппетов: `{{clipboard}}`, `{{date}}`,
  `{{first_name}}` и `{{email}}` раскрываются внутри сниппета; имя и
  e-mail задаются в настройках очистки.
- Чеклист настройки на «Обзоре»: модель, микрофон, хоткей и сессия
  проверяются после запуска, рядом ссылка «Настроить» и кнопка
  «Скрыть». Чеклист — подсказка, а не блокировка.
- Отмена последней диктовки по Ctrl+Alt+Z и восстановление исходного
  текста последней вставки (без очистки) из пульта.
- Воспроизводимый бенчмарк распознавания речи (`scripts/stt-bench.py`)
  с WER/CER и RTF, а также раздел Benchmarks в README.
- Настройка зеркала Hugging Face: загрузки моделей могут идти через
  https-зеркало, а каталог сохраняет исходные ссылки.
- Метки лицензий на карточках моделей: лицензия видна до скачивания.

### Изменено

- Команды и события, общие для ядра и интерфейса, проверяются в CI по
  единому контракту.
- Очень короткие фразы (меньше трёх слов) и модели без поддержки
  очистки пропускают запрос очистки вместо оплаты заведомо
  бесполезного прохода.
- У настроек появилась явная версия схемы; старые файлы при первом
  чтении переносят устаревший флаг `translate_to_english` в
  `translate_to` и один раз перезаписываются.
- Worker перевода сверяется с упакованным SHA-256 при каждом
  спавне, а runtime локальной LLM при установке записывает манифест
  хэшей всех файлов и проверяет его перед стартом. Подменённый
  компонент отклоняется с подсказкой переустановить его.
- CI и релизные джобы используют закреплённый в репозитории Rust
  1.99.1, а не текущий stable.
- Проверка обновлений сначала идёт через `voicedeck.dev`, затем
  переключается на GitHub Releases. Цель редиректа на сайте можно
  поменять позже без выпуска новой сборки.
- Усиление безопасности по итогам аудита релиза: чувствительные
  команды доступны только из Studio, bundle настроек больше не может
  включить провайдера, внешний hook или зеркало моделей, а неудачное
  чтение настроек не перезаписывает файл.
- Восстановление после краха пишет только активную сессию и никогда —
  при выключенном микрофоне; клип сохраняется до удаления spool, а
  отчёт о крахе больше не содержит хвост лога.
- Диктовка в приватном приложении не создаёт spool аварийного
  восстановления, поэтому её аудио не может попасть в историю после
  неожиданного выхода.
- Проверка статуса локальной LLM удаляет только тот мёртвый процесс,
  который она проверила; новый запуск сохраняет процесс и адрес.

### Исправлено

- Linux-сборки используют переносимый CPU-порог SSE4.2/AVX/F16C, а CI
  запрещает native-сборку C/C++. Бинарник 0.2.4 на Linux мог падать с
  "Illegal instruction" на процессорах без AVX-512.
- Движок пересоздаёт worker после нескольких пустых распознаваний,
  поэтому «залипший» декодер больше не даёт пустые диктовки до
  перезапуска приложения.
- Пересоздание worker и idle-выгрузка больше не оставляют запросы
  ждать полный таймаут, а panic-hook не может заблокироваться на
  логгере.
- Поиск устройств в Linux больше не открывает каждый ALSA PCM в
  командном потоке; playback-only устройства скрыты, а захват
  переключается на любой рабочий вход.

## 0.2.4 — 2026-12-12

**English**

### Added

- The recording island shows a compact orange waveform on graphite in both themes; it follows the microphone level and keeps optional live text visible.
- Auto-stop after silence: a toggle recording ends by itself after a
  configurable pause (5 s by default, 0 disables) once speech has been
  detected, so dictation can run hands-free.
- Settings backup: every non-secret setting is exported to one JSON
  file and merged back on another PC; API keys, tokens and history are
  not included.
- A preset selector in the flyout switches the cleanup style without
  opening Studio.
- Re-transcribe a History entry with a different model while keeping
  the original recording and text.
- Pause and resume an active recording (Studio button and hotkey).
- If a live streaming session fails, the captured audio is salvaged
  through batch transcription instead of being dropped.
- `voicedeck --doctor` checks input devices, the log directory,
  settings, the active model file and the local LLM runtime, and exits
  non-zero on problems.
- Output volume ducking while recording from the microphone.
- A private-apps list: dictations made in listed applications are
  inserted but never saved to History.
- Workflow chains: several cleanup styles can be applied in order.
- Transient model-load failures are retried with 1/2/4 s backoff inside
  one 120 s deadline; permanent errors stop immediately.
- A 500 ms pre-buffer keeps the first word from being clipped.
- Prompt composer: tone, length, format and language are combined into
  one cleanup prompt.
- Curated cleanup models: GRMR-2B-Instruct (grammar specialist),
  Falcon3-3B-Instruct and LFM2-8B-A1B (8B total / 1.5B active MoE).
- SenseVoice Small joins the ASR catalog for Chinese, Japanese and
  Korean dictation.
- A dedicated SLM models section: the text-polishing models leave
  Components and show a cleanup-quality rating per language, the
  download size and an estimated RAM footprint. Four Russian-first
  models join: T-lite IT 1.0 8B, Saiga Llama 3 8B, Vikhr Gemma 2B and
  Vikhr Llama 3.2 1B.
- Transcription speed (RTF) is written to the log.

### Changed

- Spoken number runs: only composite values from 20 convert to digits,
  so counting sequences such as "one two three" stay words.

### Fixed

- Security and stability batch from the 0.2.4 audit: runtime
  `--api-key-file` detection, translate-worker path containment,
  provider error bodies kept out of the log, window-gated
  `set_app_behavior`, `CoTaskMemFree` on the clipboard path, legacy
  plaintext secrets cleared after migration, English fallback in the
  overlay, accessible names on every switch, and a warning when a
  custom model has no SHA-256.
- The Components tab no longer crashes with a stack overflow when a
  component is installed: file hashing moved to the heap and off the
  UI thread.
- Pressing the pause hotkey during a recording no longer freezes the
  app.
- The private-apps list keeps more than one entry, and the app the
  session was started in decides about History on every path — batch
  success, batch failure and both streaming modes.
- Re-transcribing a History record no longer changes the model used by
  a running or next dictation: the worker is owned exclusively for the
  swap and restored on every path.
- A streaming salvage no longer reports success without the text being
  inserted; a failed insertion puts the transcript on the clipboard and
  marks the History entry as failed.
- `voicedeck --doctor` checks the real capture inputs and the app's
  own settings and runtime paths.
- The LAN sync pairing code stays out of settings bundles, and an
  import cannot overwrite it.
- A settings import cannot switch on the post-transcription hook; the
  skipped executable settings are reported.
- A settings import applies the same live effects as a save (log
  level, tray icon, status file, theme, interface language, autostart)
  and reports what needs a restart.
- Re-binding any hotkey updates the OS registration atomically, with a
  rollback to the previous set on failure.
- The silence auto-stop timeout survives a reload and saves of other
  audio settings.
- `--stop` is processed in order with `--start`; the recording-limit
  and auto-stop signals are bound to the session they were armed for.
- A stopped local-server start can no longer publish a stale endpoint.
- Selecting a local model file works with Windows paths.
- Release hygiene: `SHA256SUMS` covers the complete published set and
  is verified after upload, winget manifests are generated from the
  published installer with a hash check in CI, and CodeQL runs on
  Action v4.
- CI is green again: the workflow no longer contains an empty `with:`
  block that invalidated every run, application commands are registered
  in the permission lists, and Linux clippy/rustfmt warnings are fixed.

**Русский**

### Добавлено

- Во время записи в обеих темах видна компактная оранжевая волна на графитовом фоне; она реагирует на громкость голоса, а при включённом предпросмотре под ней остаётся текст.
- Авто-стоп по тишине: запись в режиме переключения завершается сама
  после настраиваемой паузы (по умолчанию 5 с, 0 — выключено), как
  только была распознана речь — диктовка работает без клавиатуры.
- Бэкап настроек: все настройки без секретов экспортируются в один
  JSON-файл и восстанавливаются на другом ПК; API-ключи, токены и
  история в файл не попадают.
- Переключатель пресетов в пульте меняет стиль очистки без открытия
  студии.
- Повторная транскрипция записи из истории другой моделью с
  сохранением исходного аудио и текста.
- Пауза и продолжение активной записи (кнопка в студии и хоткей).
- Если живая streaming-сессия срывается, захваченный звук спасается
  пакетной транскрипцией, а не теряется.
- `voicedeck --doctor` проверяет устройства ввода, каталог логов,
  настройки, файл активной модели и runtime локальной LLM и
  завершается с ошибкой при проблемах.
- Приглушение громкости вывода во время записи с микрофона.
- Список приватных приложений: диктовки в них вставляются, но не
  сохраняются в историю.
- Цепочки стилей: несколько пресетов очистки применяются по порядку.
- Повтор загрузки модели при временных сбоях с паузами 1/2/4 с.
- Предбуфер 500 мс, чтобы не обрезалось первое слово.
- Конструктор промпта: тон, длина, формат и язык собираются в один
  промпт очистки.
- Курируемые модели очистки: GRMR-2B-Instruct (специалист по
  грамматике), Falcon3-3B-Instruct и LFM2-8B-A1B (MoE, 8 млрд всего /
  1,5 млрд активных).
- SenseVoice Small в каталоге ASR для диктовки на китайском, японском
  и корейском.
- Отдельный раздел «Модели SLM»: модели полировки переезжают из
  «Компонентов» и показывают оценки качества по языкам, размер загрузки
  и расчётную память в работе. Добавлены четыре модели с русским в
  приоритете: T-lite IT 1.0 8B, Saiga Llama 3 8B, Vikhr Gemma 2B и
  Vikhr Llama 3.2 1B.
- Скорость распознавания (RTF) пишется в лог.

### Изменено

- Серии числительных: в цифры переводятся только составные значения
  от 20, поэтому последовательности вроде «раз два три» остаются
  словами.

### Исправлено

- Пакет безопасности и стабильности аудита 0.2.4: определение
  `--api-key-file` во время работы, containment пути
  translate-worker, тела ошибок провайдеров не попадают в лог,
  `set_app_behavior` только из окна, `CoTaskMemFree` на пути буфера,
  очистка legacy-секретов после миграции, английский fallback в
  оверлее, доступные имена у всех переключателей и предупреждение
  для своей модели без SHA-256.
- Вкладка «Компоненты» больше не падает с переполнением стека при
  установленном компоненте: хеширование файлов перенесено в кучу и
  с главного потока.
- Хоткей паузы во время записи больше не зависает приложение.
- Список приватных приложений сохраняет несколько записей, а решение
  об истории принимает приложение, в котором началась сессия, на всех
  путях — успешная и неудачная пакетная диктовка и оба режима
  стриминга.
- Повторная транскрипция записи больше не меняет модель рабочей или
  следующей диктовки: воркер занят целиком на время подмены и
  восстанавливается на любом пути.
- Восстановление стриминга больше не сообщает об успехе без вставки
  текста; неудачная вставка кладёт транскрипт в буфер обмена и помечает
  запись в истории как неудачную.
- `voicedeck --doctor` проверяет реальные устройства захвата и
  собственные пути настроек и runtime приложения.
- Код сопряжения синхронизации не попадает в бэкап настроек, и импорт
  не может его перезаписать.
- Импорт настроек не может включить внешний хук после расшифровки;
  пропущенные исполняемые настройки сообщаются пользователю.
- Импорт настроек применяет те же живые эффекты, что и сохранение
  (уровень лога, иконка трея, status-файл, тема, язык интерфейса,
  автозапуск) и сообщает, что требует перезапуска.
- Переназначение любого хоткея обновляет регистрацию в системе
  атомарно, с откатом к прежнему набору при ошибке.
- Таймаут авто-стопа по тишине переживает перезапуск и сохранение
  других аудионастроек.
- `--stop` обрабатывается в порядке очереди с `--start`; сигналы
  лимита записи и авто-стопа привязаны к своей сессии.
- Остановленный запуск локального сервера больше не публикует
  устаревший endpoint.
- Выбор локального файла модели работает с путями Windows.
- Гигиена релиза: `SHA256SUMS` покрывает весь публикуемый набор и
  проверяется после загрузки, манифесты winget генерируются из
  опубликованного установщика с проверкой хеша в CI, CodeQL работает
  на Action v4.
- CI снова зелёный: в workflow больше нет пустого блока `with:`,
  который ломал каждый запуск, команды приложения зарегистрированы в
  списках разрешений, исправлены предупреждения clippy и rustfmt на
  Linux.

## 0.2.3 — 2026-12-11

**English**

### Added

- Any-to-any translation: source and target languages are picked in
  Input & Output, and every hint mirrors the selected pair instead of
  the old fixed "Translate → EN" label.
- Ten more curated cleanup models (19 in total): five 2–5B models and
  five text-biased models, each with a short description, verified
  SHA-256 and a pinned revision.
- Spoken numbers after voice commands: runs of number words become
  digits ("сто сорок два" → 142, "one hundred twenty three" → 123),
  while standalone units keep their prose form.
- Stop word: a configured word is stripped from the end of every
  transcript before the hook, History and paste.
- Hold Space during a recording to mute the microphone without
  stopping the dictation (Windows).
- Dictation search: a field in the flyout filters saved transcripts
  with copy and insert actions, and the tray menu opens it directly.
- A one-shot translate hotkey (Ctrl+Alt+T) and a re-paste hotkey
  (Ctrl+Alt+V) for the last transcript.
- Fix last dictation in the tray: the cleanup assistant rewrites the
  most recent entry, stores the corrected text and copies it.
- Dictionary export and import: custom words, filler words, dismissed
  suggestions, snippets and the prompt library travel as one JSON
  file; imports merge case-insensitively.
- The flyout shows dictation volume for the last 24 hours.
- Copy-only dictation: every transcript goes to the clipboard
  instead of the cursor; live streaming falls back to phrase mode.
- Command mode (Ctrl+Alt+C): a spoken phrase becomes an app action —
  copy, paste, translate or fix the last dictation, open Studio,
  search, or cancel.
- The search hotkey (Ctrl+Alt+S) opens the flyout focused on the
  dictation search field.
- What's New cards: the update notice lists structured release
  highlights and can be reopened from About.
- Failed recognition keeps the recording: the entry stays in History
  tagged as failed and can be transcribed again.
- The built-in cleanup model warms up while you speak, so cleanup
  starts right after the key is released.
- A dedicated "no speech detected" island state replaces the generic
  error for silent recordings.
- Statistics card in Studio Overview: dictations, words, minutes and
  favorites for today and all time.
- Audio is properly low-pass filtered on the way to the 16 kHz ASR
  band (48/96 kHz devices): high-frequency energy no longer aliases
  into recognition.
- Hold-Space mute no longer fights the dictation hotkey: Ctrl+Space
  (push-to-talk) works as before, only a bare Space during a
  recording mutes the input; with a bare-Space hotkey the feature is
  disabled.
- Process presets for dictations: four new LLM styles — sales
  message, dev agent prompt, social post agent prompt and task
  brief. Say «продажи - …», «разработка - …», «пост - …» or
  «задача - …» before the text and this dictation is formatted by
  the matching prompt even with post-processing off; picking a
  style in settings formats every dictation.

### Fixed

- Opening Components no longer hangs or crashes the app: GPU and
  device enumeration runs on a guarded worker thread with a dedicated
  stack, and the related commands are async.
- A corrupted settings file no longer resets every preference: valid
  keys are salvaged one by one.
- A dictation is never typed into a window that took focus while the
  transcription was running: the transcript goes to the clipboard
  and the island explains what happened.
- The built-in cleanup server no longer overwrites the stored API
  key of the custom provider, and the custom key survives stopping
  the local server.
- Sync envelopes expire after 48 hours, so a captured payload cannot
  roll settings back; sync relay URLs are validated properly.
- Streaming phrases are kept in History even when the focus moved
  before insertion, and a respawned worker no longer loses the tail
  of a live dictation.
- Leaving the transcript on the clipboard no longer destroys images
  or file lists that were there: non-text content is kept alongside
  the text.
- Sync pairing codes no longer accept the weak legacy 9-digit
  format; older devices simply generate a new code to re-pair.
- After installing an update the app starts detached, so the updater
  no longer waits for the tray application.
- The README gains a downloads badge, and the package metadata and
  lockfiles move to 0.2.3.

**Русский**

### Добавлено

- Перевод из любого языка в любой: исходный и целевой языки
  выбираются в «Вводе и выводе», подсказки показывают выбранную пару
  вместо прежнего жёсткого «Перевод → EN».
- Ещё десять курируемых моделей очистки (всего 19): пять моделей
  2–5B и пять текстовых, у каждой описание, проверенный SHA-256 и
  закреплённая ревизия.
- Числа словами после голосовых команд: серии числительных
  превращаются в цифры («сто сорок два» → 142), одиночные единицы
  остаются словами.
- Стоп-слово: заданное слово удаляется с конца расшифровки до
  внешнего hook, истории и вставки.
- Удержание Space во время записи выключает микрофон, не прерывая
  диктовку (Windows).
- Поиск по диктовкам: поле в пульте фильтрует сохранённые
  расшифровки с копированием и вставкой, пункт трея открывает его
  сразу.
- Хоткей одноразового перевода (Ctrl+Alt+T) и хоткей повторной
  вставки последней расшифровки (Ctrl+Alt+V).
- «Исправить последнюю диктовку» в трее: ассистент очистки
  переписывает последнюю запись, сохраняет исправленный текст и
  копирует его.
- Экспорт и импорт словаря: свои слова, слова-паразиты, скрытые
  подсказки, сниппеты и библиотека промптов в одном JSON-файле;
  импорт объединяет записи без учёта регистра.
- Пульт показывает объём диктовки за последние 24 часа.
- Диктовка «только в буфер»: каждая расшифровка попадает в буфер
  обмена вместо вставки в курсор; живой стриминг переходит в
  фразовый режим.
- Режим команд (Ctrl+Alt+C): произнесённая фраза становится
  действием — скопировать, вставить, перевести или исправить
  последнюю диктовку, открыть студию, поиск или отмена.
- Хоткей поиска (Ctrl+Alt+S) открывает пульт с фокусом в поле
  поиска по диктовкам.
- Карточки «Что нового»: уведомление об обновлении показывает
  структурированные highlights, их можно открыть заново из «О
  программе».
- Неудачное распознавание сохраняет запись: элемент остаётся в
  истории с меткой failed и доступен для повторной транскрипции.
- Встроенная модель очистки прогревается, пока вы говорите, поэтому
  очистка стартует сразу после отпускания клавиши.
- Отдельное состояние острова «Речь не обнаружена» вместо общей
  ошибки для тихих записей.
- Карточка статистики в обзорной вкладке Studio: диктовки, слова,
  минуты и избранное — за сегодня и за всё время.
- Звук корректно фильтруется перед приведением к 16 кГц (микрофоны
  48/96 кГц): высокочастотная энергия больше не алиасится в полосу
  распознавания.
- Hold-Space mute не конфликтует с горячей клавишей диктовки:
  Ctrl+Space (push-to-talk) работает как раньше, глушит только
  голый Space во время записи; при хоткее из чистого Space фича
  отключается.
- Пресеты процессов для диктовки: четыре новых LLM-стиля —
  сообщение клиенту, промт разработчику, промт для поста и
  постановка задачи. Скажите «продажи - …», «разработка - …»,
  «пост - …» или «задача - …» перед текстом — эта диктовка будет
  отформатирована соответствующим промтом даже при выключенной
  постобработке; выбранный в настройках стиль форматирует каждую
  диктовку.

### Исправлено

- Открытие «Компонентов» больше не подвешивает и не роняет
  приложение: перечисление GPU и устройств идёт в защищённом
  worker-потоке с отдельным стеком, связанные команды асинхронны.
- Повреждённый settings.json больше не сбрасывает все настройки:
  корректные ключи спасаются по одному.
- Диктовка никогда не вставится в окно, получившее фокус во время
  распознавания: текст отправляется в буфер обмена, а остров
  объясняет, что произошло.
- Встроенный сервер очистки больше не перезаписывает сохранённый
  API-ключ custom-провайдера: ключ переживает остановку локального
  сервера.
- Синк-конверты живут 48 часов: перехваченный пакет не сможет
  откатить настройки; адрес relay проверяется корректно.
- Фразы стриминга остаются в истории даже при смене фокуса до
  вставки, а респавн воркера больше не теряет хвост живой диктовки.
- Режим «оставить в буфере» больше не уничтожает картинки и списки
  файлов: нетекстовое содержимое сохраняется вместе с расшифровкой.
- Коды синхронизации больше не принимают слабый легаси-формат из
  9 цифр; старым устройствам достаточно сгенерировать новый код.
- После установки обновления приложение стартует независимо от
  установщика — апдейтер больше не ждёт трей-приложение.
- В README добавлен бейдж загрузок, версия пакета и lockfile
  обновлены до 0.2.3.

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
