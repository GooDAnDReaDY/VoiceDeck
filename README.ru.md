# VoiceDeck

Локальный voice-to-text для Windows и Linux. Нажмите горячую клавишу,
продиктуйте текст — VoiceDeck распознает его на вашем компьютере и вставит в
позицию курсора в активном приложении.

Распознавание и локальный перевод работают офлайн. Текст покидает компьютер
только если вы явно настроили удалённого LLM-провайдера или relay для
синхронизации. Аккаунтов, телеметрии и облачных зависимостей нет.

> **Статус:** ранняя разработка (`0.1.x`). Основная платформа — Windows;
> Linux X11 работает как preview, поддержка Wayland зависит от композитора.
> macOS запланирован, но пока не выпускается. Сборки не подписаны, поэтому
> SmartScreen может показать предупреждение.

## Скачать

Последняя сборка — в [Releases](https://github.com/goodandready/voicedeck/releases/latest).

- **Windows:** `VoiceDeck_<version>_x64-setup.exe` — установка для текущего
  пользователя, без прав администратора.
- **Linux:** `.deb` для Debian/Ubuntu или переносимый `.AppImage`.

При первом запуске приложение скачивает выбранную модель распознавания.

## Возможности

- Диктовка в курсор: push-to-talk, toggle и hold-or-toggle, надёжная вставка,
  режимы восстановления/сохранения буфера обмена и fallback на набор текста.
- Захват микрофона и системного звука, выбор устройств, mute вывода и
  звуковые сигналы начала/конца записи.
- Каталог из 79 записей (78 ASR-моделей и детектор языка) с оценками по языкам и бейджами
  возможностей (Live, перевод, определение языка); свои GGUF по ссылке.
- Нативный live-streaming для Parakeet, Moonshine Streaming, Nemotron и
  Voxtral Realtime; остальные модели используют фразовую сегментацию.
- Длинные файлы: VAD-чанки, настраиваемое перекрытие, склейка без дублей и
  потоковое декодирование.
- Перевод: Whisper→English, локальные OPUS-MT / M2M100 / NLLB или любой язык
  через локальный/удалённый LLM.
- Постобработка и ассистент: пресеты OpenAI-совместимых API и Anthropic,
  ключи и модели по провайдерам, библиотека промптов, второй хоткей. В
  «Компонентах» есть локальный runtime llama.cpp с пятью моделями и
  опциональный онлайн-fallback при временной недоступности локальной LLM.
- Внешний hook: JSON на stdin, заменённый текст на stdout.
- История с записями и retention; ключи API — в системном хранилище секретов.
- Семь языков интерфейса: EN, RU, DE, ES, FR, ZH, JA.

## Приватность

- Аудио и транскрипты по умолчанию остаются на компьютере.
- Удалённая постобработка и перевод выключены, пока вы не настроите провайдера
  и не включите их явно.
- Ключи API хранятся в Windows Credential Manager или Linux Secret Service.
- LAN-синхронизация включается вручную; публичный relay по умолчанию не задан.
  Relay получает непрозрачный lookup-id и AES-256-GCM контейнер, а не код
  сопряжения и не открытые настройки.
- Аналитики и фоновой телеметрии нет.

## Установка

Windows: запустите per-user installer и откройте VoiceDeck из меню «Пуск».
Приложение устанавливается в `%LOCALAPPDATA%\VoiceDeck`.

Linux (Debian/Ubuntu):

```bash
sudo apt install ./VoiceDeck_<version>_amd64.deb
```

AppImage:

```bash
chmod +x VoiceDeck_<version>_amd64.AppImage
./VoiceDeck_<version>_amd64.AppImage
```

Для `.deb` нужны WebKitGTK 4.1 и GTK 3:

```bash
sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0 \
  libayatana-appindicator3-1 libasound2
```

Для вставки в X11 установите `xdotool` и `xclip`/`xsel`; для Wayland —
`wtype` и `wl-clipboard`, а `voicedeck --toggle` привяжите как shortcut
композитора. Системный звук использует `parec` из `pulseaudio-utils`.

## Сборка из исходников

Нужны Node.js 22+, Rust stable и системные зависимости Tauri 2.

```bash
npm ci
npm run build
npm run tauri dev
npm run tauri build
```

Linux дополнительно:

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev \
  libayatana-appindicator3-dev librsvg2-dev libasound2-dev
```

GPU-сборки опциональны: включите Cargo-фичи `vulkan` или `cuda` и установите
соответствующий SDK. CPU-сборка работает по умолчанию.

## Лицензии моделей

VoiceDeck не распространяет веса моделей. Они скачиваются по ссылкам каталога
и могут иметь собственные лицензии — проверяйте upstream-репозиторий. Состав
третьих сторон и условия GigaAM, NVIDIA Parakeet, OPUS-MT, M2M100 и NLLB —
в [THIRD_PARTY.md](THIRD_PARTY.md).

## Участие

Перед PR прочитайте [CONTRIBUTING.md](CONTRIBUTING.md). Об уязвимостях
сообщайте приватно по [SECURITY.md](SECURITY.md), не через публичный issue.

## Лицензия

MIT — см. [LICENSE](LICENSE).
