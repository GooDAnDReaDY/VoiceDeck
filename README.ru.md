<div align="center">
  <img src=".github/assets/banner.png" alt="VoiceDeck — оффлайн-ввод голосом для Windows, Linux и macOS" width="100%" />
</div>

<div align="center">
  <p>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest"><img src="https://img.shields.io/github/v/release/GooDAnDReaDY/VoiceDeck?style=for-the-badge&labelColor=1e1b4b&color=6366f1" alt="Latest release" /></a>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/releases"><img src="https://img.shields.io/github/downloads/GooDAnDReaDY/VoiceDeck/total?style=for-the-badge&labelColor=1e3a8a&color=3b82f6" alt="Downloads" /></a>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/stargazers"><img src="https://img.shields.io/github/stars/GooDAnDReaDY/VoiceDeck?style=for-the-badge&labelColor=451a03&color=f59e0b" alt="Stars" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL%20v3-blue?style=for-the-badge&labelColor=1e3a8a" alt="GPL-3.0-or-later license" /></a>
    <img src="https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-x64%20%2F%20arm64-8b5cf6?style=for-the-badge&labelColor=2e1065" alt="Windows x64, Linux x64, macOS arm64" />
  </p>
  <p>
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/GooDAnDReaDY/VoiceDeck/ci.yml?branch=main&style=for-the-badge&label=build&labelColor=27272a&color=52525b" alt="Build status" /></a>
    <a href="src-tauri/src/catalog.json"><img src="https://img.shields.io/badge/Модели-99%20ASR-0ea5e9?style=for-the-badge&labelColor=082f49" alt="99 ASR-моделей" /></a>
    <a href="https://huggingface.co/goodandready"><img src="https://img.shields.io/badge/Hugging%20Face-Cleanup%20ONNX-ffcc00?style=for-the-badge&logo=huggingface&logoColor=black&labelColor=1c1917" alt="Модели полировки VoiceDeck ONNX на Hugging Face" /></a>
    <a href="https://goodandready.app/"><img src="https://img.shields.io/badge/Все_проекты_автора-goodandready.app-ff4500?style=for-the-badge&logo=rocket&logoColor=white&labelColor=1a1a2e" alt="Все проекты автора" /></a>
  </p>
  <a id="readme-languages"></a>
  <p><sub>
    <strong lang="ru">🇷🇺 Русский</strong> · <a href="README.md" lang="en">🇬🇧 English</a>
  </sub></p>
  <p>
    <a href="https://voicedeck.dev/ru/"><b>Сайт</b></a> ·
    <a href="https://voicedeck.dev/ru/blog/"><b>Гайды</b></a> ·
    <a href="https://voicedeck.dev/ru/workflows/"><b>Сценарии</b></a> ·
    <a href="https://voicedeck.dev/ru/choose/"><b>Сравнения</b></a> ·
    <a href="https://voicedeck.dev/ru/benchmarks/"><b>Бенчмарки</b></a> ·
    <a href="https://voicedeck.dev/ru/docs/"><b>Вики / FAQ</b></a> ·
    <a href="https://goodandready.github.io/VoiceDeck/"><b>Демо</b></a> ·
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest"><b>Скачать</b></a> ·
    <a href="https://github.com/GooDAnDReaDY/VoiceDeck/discussions"><b>Обсуждения</b></a>
  </p>
  <br />
</div>

<p align="center">
  <img src=".github/assets/voicedeck-demo-ru.gif" alt="Работа VoiceDeck: горячая клавиша, локальное распознавание, локальная полировка ONNX на CPU и вставка в курсор" width="92%" /><br />
  <sub>Горячая клавиша → локальное распознавание → собственная ONNX-полировка на CPU → чистый текст в курсоре (0 байт в сеть)</sub>
</p>

<p align="center">
  <img src=".github/assets/voicedeck-ui-showcase-ru.png" alt="VoiceDeck Studio — светлая тема Alabaster Studio" width="92%" /><br />
  <sub>VoiceDeck Studio · flyout трея · светлая тема Alabaster Studio · раздел «Модели SLM»</sub>
</p>

<table align="center">
  <tr><td align="center">
    ⭐ <strong>Если VoiceDeck экономит вам время — поставьте звезду репозиторию</strong>: звёзды напрямую мотивируют автора развивать проект.<br /><br />
    🐛 <strong>Нашли баг или не хватает функции?</strong> Откройте <a href="https://github.com/GooDAnDReaDY/VoiceDeck/issues">issue</a> или напишите в <a href="https://github.com/GooDAnDReaDY/VoiceDeck/discussions">Discussions</a> — а pull request'ы с новым функционалом очень приветствуются.
  </td></tr>
</table>

**VoiceDeck — оффлайн-ввод голосом с открытым исходным кодом для Windows, Linux и macOS.** Зажмите клавишу, объясните задачу голосом, отпустите — чистый текст с пунктуацией появится в Codex, Claude Code, Cursor, Telegram или любом текстовом редакторе. Бесплатно, локально и без подписки.

Нажмите или удерживайте глобальную горячую клавишу и говорите — VoiceDeck распознаёт речь на вашем компьютере, прибирает текст собственными компактными локальными моделями полировки (RU и EN) и вставляет результат в позицию курсора. Можно записывать совещания с локальной диаризацией спикеров, переводить и редактировать текст локальным ИИ. Аудио и расшифровки остаются на устройстве, аккаунтов и телеметрии нет.

<p align="center">
  <img src=".github/assets/demo-ru.gif" alt="Удерживайте Ctrl+Space и говорите — VoiceDeck печатает текст в курсор" width="80%" />
</p>

Приложение написано на Rust, Tauri 2, React и TypeScript (`transcribe.cpp` / `ggml` + ONNX Runtime). Релизы выходят после серии аудитов безопасности, покрывших разграничение прав IPC, проверку SHA-256 и подписанные обновления с защитой от даунгрейда. Основная платформа — Windows; поддерживаются Linux X11 и Wayland (в Wayland хоткеи назначаются через системный портал, привязка клавиш в композиторе остаётся запасным вариантом). Для macOS на Apple Silicon (`arm64`) собирается экспериментальный DMG: он подписан ad-hoc и не нотаризован (без Apple Developer ID), поэтому Gatekeeper предупредит при первом запуске; включение сборки в конкретный релиз остаётся за мейнтейнерами. Установщик Windows не подписан код-подписью, поэтому возможны предупреждения SmartScreen — см. [политику подписания кода](#политика-подписания-кода).

## Что умеет VoiceDeck

| Функция | Что это даёт пользователю |
|---|---|
| Локальное распознавание на transcribe.cpp (ggml) и TinyASR (CPU SIMD) | Речь и текст по умолчанию остаются на компьютере без обязательных облачных аккаунтов |
| Собственные самообученные модели полировки текста (RU и EN, ONNX) | Убирают слова-паразиты, расставляют пунктуацию и регистр на CPU за миллисекунды без тяжёлой LLM; можно включить превью перед вставкой с выбором «исправленный / оригинал» |
| Каталог из 99 ASR-моделей + детектор языка + свои GGUF по URL (с SHA-256) | Можно подобрать модель под нужный язык и железо или подключить собственный проверенный файл GGUF |
| Нативный live-streaming (8 моделей) + фразовая сегментация | Предварительный текст выводится во время диктовки там, где модель это поддерживает, а остальные модели отдают готовые фразы. В поле вставляются только стабильные слова: `WordStream` пословно сверяет пересмотренные гипотезы и при неоднозначной правке перестаёт дописывать текст вместо перезаписи поля |
| Режим «Совещания» и локальная диаризация спикеров | Двухканальная запись микрофона и системного звука, разделение по спикерам на устройстве (Nemotron-3 до 8 голосов, запасной Sortformer) и экспорт в MD / SRT / VTT / TXT |
| Голосовое редактирование (`Ctrl+Alt+E`) и локальный контекст проекта | Правка выделенного текста голосом и извлечение терминов из рабочей папки, чтобы названия функций и проектов распознавались точнее |
| Захват микрофона и системного звука + пауза медиа и mute | Можно диктовать заметки или расшифровывать звук из окна, не перебивая музыку и видео на фоне |
| Silero VAD и long-form чанкинг с overlap | Длинные записи и аудиофайлы режутся по паузам без потери слов на границах фрагментов |
| История (2000 записей / без лимита), ранжированный поиск и чат | Поиск по диктовкам, воспроизведение WAV, повторная расшифровка другой моделью, локальный чат по истории и экспорт в MD / JSON / TXT |
| Локальные OPUS-MT / M2M100 / NLLB, модели перевода и llama.cpp ассистент | Локальный перевод работает в отдельном процессе CTranslate2 (`translate-worker`), устанавливаемом из раздела «Компоненты»; нейромодели перевода (Hy-MT3, Index-Translate, MiniTranslator) и встроенные ассистент и редактура работают на loopback-сервере llama.cpp с bearer-токеном и без веб-интерфейса |
| Локальный OpenAI-совместимый API (`/v1/audio/transcriptions`) и MCP | Подключайте локальное распознавание VoiceDeck напрямую к скриптам, редакторам и ИИ-агентам |
| Постобработка LLM (opt-in) + второй хоткей + JSON hook | Можно по второй клавише прогнать текст через пресет LLM или подключить собственный скрипт постобработки |
| PowerToys Run (`vd`), CLI-команды и LAN-sync (AES-256-GCM) | Быстрое управление с клавиатуры (PowerToys Run — Windows; CLI — на всех платформах, включая Wayland), плюс зашифрованный перенос настроек между своими ПК по коду |

## Установка

### Одной командой

Windows (PowerShell) — скачивает последний установщик, проверяет закреплённую подпись обновления и SHA-256 и запускает per-user установку без диалогов:

```powershell
irm https://raw.githubusercontent.com/GooDAnDReaDY/VoiceDeck/main/scripts/install.ps1 | iex
```

Linux (Debian/Ubuntu x86_64) — добавляет подписанный APT-репозиторий и устанавливает `voice-deck`; остальные x86_64-дистрибутивы получают последний AppImage с проверкой закреплённой подписи обновления и SHA-256 в `~/.local/bin/voicedeck`:

```bash
curl -fsSL https://goodandready.github.io/VoiceDeck/install.sh | sh
```

[Интерактивное демо](https://goodandready.github.io/VoiceDeck/) и подписанный APT-репозиторий размещены на GitHub Pages; скрипты установки — в каталоге [`scripts/`](scripts/).

### Windows

Скачайте `VoiceDeck_<версия>_x64-setup.exe` из [последнего релиза](https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest), запустите per-user установщик и откройте VoiceDeck из меню «Пуск». Приложение ставится в `%LOCALAPPDATA%\VoiceDeck`; настройки и история — в каталоге данных Tauri. Требуется WebView2, который уже есть на актуальных Windows 10/11.

Чтобы проверить установщик по контрольным суммам релиза перед запуском (остановитесь, если проверка не прошла):

```powershell
Invoke-WebRequest -UseBasicParsing https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v<версия>/SHA256SUMS -OutFile SHA256SUMS
$entry = Select-String -Path SHA256SUMS -Pattern '  VoiceDeck_<версия>_x64-setup\.exe$' | Select-Object -First 1
if (-not $entry) { throw "Установщик не указан в SHA256SUMS" }
$expected = ($entry.Line -split '\s+')[0]
$actual = (Get-FileHash .\VoiceDeck_<версия>_x64-setup.exe -Algorithm SHA256).Hash
if ($actual.ToLowerInvariant() -ne $expected.ToLowerInvariant()) { throw "Несовпадение SHA-256 — не запускайте установщик" }
```

### Linux

Debian/Ubuntu — можно использовать установку одной командой выше или подключить APT-репозиторий вручную:

Если проверка контрольной суммы ключа не прошла, остановитесь — не устанавливайте ключ.

```bash
sudo install -d /usr/share/keyrings
tmp_key="$(mktemp)"
curl -fsSL https://goodandready.github.io/VoiceDeck/apt/voicedeck.gpg -o "$tmp_key"
echo "8c0023ccdc04b4f3ad802f9f503413ac41ff770a92400718aaeb1b67d283d3b7  $tmp_key" | sha256sum -c - &&
sudo install -m 0644 "$tmp_key" /usr/share/keyrings/voicedeck-archive-keyring.gpg &&
rm -f "$tmp_key"
echo "deb [signed-by=/usr/share/keyrings/voicedeck-archive-keyring.gpg] https://goodandready.github.io/VoiceDeck/apt stable main" | sudo tee /etc/apt/sources.list.d/voicedeck.list
sudo apt update && sudo apt install voice-deck
```

Homebrew на Linux x86_64:

```bash
brew tap GooDAnDReaDY/voicedeck
brew install voicedeck
```

Или установите скачанный пакет — сначала проверьте его по `SHA256SUMS` релиза; обе проверки объединены с установкой и останавливают её при ошибке:

```bash
curl -fsSLO https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v<версия>/SHA256SUMS
grep -Eq "^[0-9a-f]{64}  VoiceDeck_<версия>_amd64\.deb$" SHA256SUMS &&
sha256sum -c --strict --ignore-missing SHA256SUMS &&
sudo apt install ./VoiceDeck_<версия>_amd64.deb
```

AppImage:

```bash
chmod +x VoiceDeck_<версия>_amd64.AppImage
./VoiceDeck_<версия>_amd64.AppImage
# Без FUSE:
./VoiceDeck_<версия>_amd64.AppImage --appimage-extract-and-run
```

<details>
<summary><strong>Зависимости и заметки про Wayland</strong></summary>

Для `.deb` нужны WebKitGTK 4.1 и GTK 3; для AppImage дополнительно
нужна библиотека ALSA — имя пакета различается между версиями Ubuntu
(`libasound2t64` на 24.04 и новее, `libasound2` на 22.04):

```bash
sudo apt update
sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0 \
  libayatana-appindicator3-1 libasound2t64
```

Для вставки через X11 установите `xdotool` и `xclip` или `xsel`. Для Wayland — `wtype` и `wl-clipboard`; VoiceDeck попросит системный портал назначить хоткеи в диалоге. KDE Plasma 6 привязывает клавиши; в KDE Plasma 5.27 (Ubuntu 24.04) портал GlobalShortcuts неполный, поэтому VoiceDeck сообщит, что привязка недоступна. Если в композиторе нет рабочего портала GlobalShortcuts, привяжите `voicedeck --toggle` к нажатию клавиши, а `voicedeck --record-stop` к отпущению (или используйте `voicedeck --toggle`). Системный звук захватывается через `parec` из `pulseaudio-utils`.

</details>

### macOS (Apple Silicon)

Установка через Homebrew Cask:

```bash
brew tap GooDAnDReaDY/voicedeck
brew install --cask voicedeck
```

Или скачайте `VoiceDeck_<версия>_aarch64.dmg` со страницы [Releases](https://github.com/GooDAnDReaDY/VoiceDeck/releases) и перетащите `VoiceDeck.app` в `/Applications`. Поскольку сборка подписана ad-hoc и не нотаризована, Gatekeeper покажет предупреждение при первом запуске — разрешите запуск в **Системные настройки → Конфиденциальность и безопасность → Открыть в любом случае**, либо снимите карантин после проверки контрольной суммы:

```bash
xattr -dr com.apple.quarantine /Applications/VoiceDeck.app
```

VoiceDeck нужны разрешения «Микрофон» и «Универсальный доступ» (Accessibility), чтобы записывать звук и вставлять текст в курсор. Карточка настройки запрашивает их и открывает нужный раздел **Системные настройки → Конфиденциальность и безопасность**, если разрешения не хватает. Доступ к экрану запрашивается при первом захвате системного звука. Базовая диктовка работает на macOS 11+, системный звук и «Совещания» — на macOS 13+ (Apple Silicon).

## Приватность

- Аудио и тексты по умолчанию остаются на компьютере.
- Встроенная полировка текста включена по умолчанию, поэтому первая диктовка скачивает локальную модель полировки с `files.voicedeck.dev` (открытые GPL-3.0 ONNX-веса также опубликованы на Hugging Face: [`voicedeck-cleanup-ru-v38`](https://huggingface.co/goodandready/voicedeck-cleanup-ru-v38) и [`voicedeck-cleanup-en-v3`](https://huggingface.co/goodandready/voicedeck-cleanup-en-v3)) (около 105 МБ для русского или 41 МБ для английского на Windows, включая токенизатор и ONNX Runtime; на других платформах объём отличается). Транскрипт никуда не отправляется. Чтобы избежать загрузки, переключите Studio в режим **Эксперт**, откройте **Словарь и правила → Конвейер обработки** и выключите **Очистка и филлеры** до первой диктовки. После установки русской модели полировки фоновая проверка ищет более новую подписанную модель не чаще одного раза в сутки.
- Проверка обновлений включена по умолчанию: примерно через 10 с после запуска и каждые 3 часа VoiceDeck запрашивает подписанный манифест обновлений с GitHub Releases, а при недоступности — с `voicedeck.dev`. Отключить можно в **Studio → Система и логи → Приложение → Проверять обновления автоматически**.
- Остальные загрузки (речевые модели, компоненты, runtime и модели локальной LLM) происходят только по нажатию кнопки скачивания и идут с Hugging Face, GitHub или `files.voicedeck.dev` (либо с вашего зеркала/URL).
- Удалённая постобработка и удалённый перевод выключены, пока вы не настроите провайдера и не включите opt-in.
- Ключи API хранятся в Windows Credential Manager, Linux Secret Service или macOS Keychain, не в `settings.json`.
- LAN-синхронизация opt-in, публичный релей по умолчанию не настроен. Релей получает только lookup id и AES-256-GCM контейнер, а не код сопряжения или настройки.
- Без аналитики, автоматического crash reporting и фоновой телеметрии. Crash-отчёты по умолчанию остаются локально на диске; ничего не отправляется, пока вы сами не скопируете отчёт или не откроете заполненный GitHub issue, а необязательный хвост лога выключен.

Полная политика конфиденциальности — в [PRIVACY.md](PRIVACY.md).

## Поддержка платформ

| | Windows 10/11 (x64) | Linux (x64) | macOS (Apple Silicon, arm64) |
|---|---|---|---|
| Диктовка → вставка в курсор | ✓ | ✓ (X11; Wayland через портал/CLI) | ✓ (нужен Accessibility) |
| Локальная полировка текста (RU и EN ONNX) | ✓ | ✓ | ✓ (ONNX, arm64) |
| Системный звук и режим «Совещания» | ✓ WASAPI loopback | ✓ PipeWire monitor | ✓ ScreenCaptureKit (macOS 13+) |
| Нативные live-streaming модели | ✓ | ✓ | ✓ (микрофон) |
| Локальный перевод (OPUS-MT / M2M100 / NLLB, Hy-MT3 / Index-Translate / MiniTranslator) | ✓ | ✓ | ✓ (arm64) |
| Локальный ассистент llama.cpp | ✓ | ✓ | ✓ Metal (arm64) |
| GPU-бэкенды | ✓ Vulkan / CUDA | ✓ Vulkan (CUDA — опционально) | Metal / CPU |
| Пауза медиа во время диктовки | ✓ GSMTC | ✓ MPRIS | ✓ MediaRemote (если доступно) |
| Подписанные автообновления | ✓ | ✓ | Ручной DMG с проверкой SHA-256 (ad-hoc подпись) |
| Глобальный хоткей | ✓ | X11 ✓ · Wayland: диалог портала + запасной `voicedeck --toggle` | ✓ (нужен Accessibility) |

macOS-сборка arm64 экспериментальная: подписана ad-hoc, не нотаризована, а
разрешения TCC могут сброситься после замены приложения. На macOS 11–12
работает базовая диктовка; системный звук, «Совещания» и runtime очистки/перевода
требуют macOS 13+ (arm64).

У пакетов CUDA есть требования к железу, которые проверяются до скачивания:
runtime CUDA 13 требует compute capability 7.5 или новее (Turing+) и драйвер
NVIDIA R580 или новее; Windows-бэкенд CUDA (`ggml-cuda.dll`) собран под Ada
Lovelace (sm_89, например RTX 40). VoiceDeck показывает причину и не даёт
скачать неподходящий пакет.

### Punto Switcher в Windows

Punto Switcher и похожие переключатели раскладки следят за каждым нажатием и
могут переписать слова, которые VoiceDeck вводит методом «Прямой ввод». Пока
процесс Punto Switcher (`Punto.exe`, `PuntoSwitcher.exe`) запущен, VoiceDeck
вводит текст через буфер обмена, а в настройках вставки появляется подсказка
добавить VoiceDeck в исключения Punto.

## Бенчмарки

Качество и скорость измеряются харнессом в
[`benchmarks/`](benchmarks/README.md): WER/CER по корпусу и RTF на фиксированном
манифесте, подсчёт по JSONL-результатам.

| Бенчмарк | Записей | WER | CER | RTF |
| --- | ---: | ---: | ---: | ---: |
| GigaAM v4 Q5_K_M · CPU Linux · FLEURS-ru | 100 | 3.94% | 1.09% | 0.020 |
| GigaAM v4 Q5_K_M · CPU Windows · FLEURS-ru | 100 | 3.99% | 1.06% | 0.020 |
| GigaAM v4 Q5_K_M · CUDA Windows · FLEURS-ru | 100 | 4.04% | 1.05% | 0.012 |
| GigaAM v4 Q5_K_M · CPU Linux · FLEURS-en | 100 | 5.59% | 2.59% | 0.019 |
| GigaAM v4 Q5_K_M · CPU Windows · FLEURS-en | 100 | 5.41% | 2.49% | 0.020 |
| GigaAM v4 Q5_K_M · CUDA Windows · FLEURS-en | 100 | 5.55% | 2.60% | 0.014 |
| GigaAM Multilingual v2 Q5_K_M · CPU Windows · FLEURS-ru | 100 | 3.73% | 1.16% | 0.061 |
| GigaAM Multilingual v2 Q5_K_M · CPU Windows · FLEURS-en | 100 | 4.85% | 2.13% | 0.061 |
| TinyASR EN/RU/UK INT4 · CPU Windows · FLEURS-ru | 100 | 6.78% | 1.95% | 0.007 |
| TinyASR EN/RU/UK INT4 · CPU Windows · FLEURS-en | 100 | 7.46% | 3.69% | 0.007 |
| TinyASR EN/RU/UK INT4 · CPU Windows · FLEURS-uk | 100 | 7.24% | 2.13% | 0.006 |
| Whisper Base Q5_K_M · CPU Linux · FLEURS-ru | 100 | 23.10% | 6.08% | 0.028 |
| Whisper Base Q5_K_M · CPU Linux · FLEURS-en | 100 | 10.58% | 5.22% | 0.029 |
| Whisper Tiny Q5_K_M · CPU Linux · FLEURS-ru | 100 | 34.65% | 8.95% | 0.018 |
| Whisper Tiny Q5_K_M · CPU Windows · FLEURS-ru | 100 | 34.49% | 8.77% | 0.014 |
| Whisper Tiny Q5_K_M · CUDA Windows · FLEURS-ru | 100 | 34.23% | 8.70% | 0.007 |
| Whisper Tiny Q5_K_M · CPU Linux · FLEURS-en | 100 | 14.63% | 6.69% | 0.017 |
| Whisper Tiny Q5_K_M · CPU Windows · FLEURS-en | 100 | 15.10% | 6.80% | 0.013 |
| Whisper Tiny Q5_K_M · CUDA Windows · FLEURS-en | 100 | 15.42% | 7.05% | 0.006 |
| GigaAM v4 Legal Q8_0 · CPU Windows · FLEURS-ru | 100 | 5.13% | 1.44% | 0.025 |
| Ribbon-1 Clean Q5_K_M · CPU Windows · FLEURS-en | 100 | 4.94% | 2.54% | 0.025 |
| Ribbon-1 Clean Q5_K_M · CPU Windows · FLEURS-ru | 100 | 5.23% | 1.36% | 0.025 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-en | 100 | 4.24% | 2.13% | 0.057 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-ru | 100 | 4.71% | 1.18% | 0.036 |
| Qwen3-ASR-Enhanced 0.6B Q8_0 · CPU Windows · FLEURS-en | 100 | 3.91% | 2.28% | 0.078 |
| Qwen3-ASR-Enhanced 0.6B Q8_0 · CPU Windows · FLEURS-ru | 100 | 9.01% | 3.06% | 0.096 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-en | 100 | 4.24% | 2.13% | 0.057 |
| Fluid Speech Pro Q8_0 · CPU Windows · FLEURS-ru | 100 | 4.71% | 1.18% | 0.036 |

Строки Linux: виртуальная машина Ubuntu 26.04, 4 vCPU, CPU-бэкенд. Строки Windows: ПК на Windows, CPU-бэкенд и NVIDIA CUDA на RTX 4070 Ti SUPER 16 GB. В каждой строке — 100 тестовых фраз FLEURS на язык (зафиксированный корпус и раннер в [`benchmarks/README.md`](benchmarks/README.md)).

## Лицензии моделей

VoiceDeck не поставляет веса моделей в составе приложения. Модели скачиваются по URL из каталога и имеют собственные лицензии — проверьте upstream-репозиторий перед использованием. Полный список — [THIRD_PARTY.md](THIRD_PARTY.md).

## Документация

| Документ | Содержимое |
|---|---|
| [Гайды на voicedeck.dev](https://voicedeck.dev/ru/blog/) | Оффлайн-диктовка на Windows и Linux, локальная полировка текста, выбор модели, локальный перевод, проверка сети и приватности |
| [Сценарии на voicedeck.dev](https://voicedeck.dev/ru/workflows/) | Диктовка промптов в Claude Code / Codex / Cursor, оффлайн-совещания, голосовой ввод для авторов, локальный голосовой ассистент |
| [Сравнения на voicedeck.dev](https://voicedeck.dev/ru/choose/) | VoiceDeck против Wispr Flow, Superwhisper, MacWhisper, Handy, Vibe, Speech Note и Windows Voice Access |
| [Каталог моделей](src-tauri/src/catalog.json) | Все 100 записей каталога (99 ASR + 1 детектор языка) с оценками по языкам и бейджами Live / translate / language ID |
| [CHANGELOG](CHANGELOG.md) | История релизов на английском и русском |
| [THIRD_PARTY](THIRD_PARTY.md) | Сторонние компоненты и лицензии |
| [CONTRIBUTING](CONTRIBUTING.md) | Как собрать, протестировать и внести вклад |
| [SECURITY](SECURITY.md) | Приватный канал сообщения об уязвимостях |

## Участие

Приветствуется вклад любого размера: код, документация, переводы, тестирование, идеи. Обратная связь формирует roadmap. Поделитесь VoiceDeck с тем, кто работает голосом.

По вопросам безопасности используйте приватный канал из [SECURITY.md](SECURITY.md), а не публичные issue.

## Политика подписания кода

VoiceDeck планирует использовать бесплатное подписание кода от [SignPath.io](https://about.signpath.io/) с сертификатом [SignPath Foundation](https://signpath.org/), когда проект достигнет требуемого фондом уровня публичной известности.

Сейчас проект не подписан. Заявка в open-source программу SignPath Foundation была рассмотрена и отклонена на текущем этапе публичной известности: фонд выдаёт сертификаты проектам с более широким принятием сообществом и внешними упоминаниями. Установщики Windows и Linux-пакеты остаются неподписанными, поэтому SmartScreen или антивирус может показать предупреждение; проект может подать заявку повторно по мере роста известности, а политика и конфигурация подписания сохранены на этот случай.

Подписываются только файлы, собранные из этого репозитория его GitHub Actions [release workflow](.github/workflows/release.yml), и каждый релиз перед подписанием утверждается вручную. Программы других проектов, поставляемые вместе с VoiceDeck, нами не подписываются.

- **Артефакты:** `voicedeck.exe` и установщик Windows NSIS `VoiceDeck_<версия>_x64-setup.exe`, собранные release workflow (конфигурации артефактов в [.signpath/](.signpath/)). Подписание запускается только при настроенных учётных данных проекта SignPath; иначе релиз остаётся неподписанным.
- **Коммиттеры, ревьюеры и утверждающие подписание:** [GooDAnDReaDY](https://github.com/GooDAnDReaDY) (Вадим). Pull request'ы других участников проверяются перед мержем.
- **Конфиденциальность:** у VoiceDeck нет телеметрии. Исходящие запросы ограничены загрузками, проверкой обновлений и необязательными провайдерами, перечисленными в [политике конфиденциальности](PRIVACY.md).

Linux-пакеты и релизные артефакты по-прежнему используют существующие minisign-подписи; манифесты обновлений ссылаются на эти подписанные артефакты и привязаны к подписанной версии, что и обеспечивает защиту от отката. Постквантовые подписи ML-DSA-65 для установщиков запланированы рядом с ними.

## Лицензия

GPL-3.0-or-later — см. [LICENSE](LICENSE). Сторонние компоненты перечислены в [THIRD_PARTY.md](THIRD_PARTY.md).
