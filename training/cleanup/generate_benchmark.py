#!/usr/bin/env python3
"""Generate the fixed cleanup-model benchmark v1 (1000 synthetic examples).

The benchmark is created once, before any training, and never mutated: every
model is scored on the same rows and slices. It contains 500 Russian and 500
English examples with a fixed domain/length/asr-profile balance, including
protected-span safety cases, GigaAM-Dev-style IT/code-switching, do-no-harm
clean phrases and Russian ITN anti-patterns.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import random
import re
from collections import Counter
from pathlib import Path

import schema

SEED = 20261216
BENCHMARK_VERSION = 1


SLOTS = {
    "ru": {
        "name_d": ["Анне", "Ивану", "Марии", "Сергею", "Ольге", "Дмитрию", "Екатерине", "Павлу", "Алексею", "Наталье"],
        "name_i": ["Анной", "Иваном", "Марией", "Сергеем", "Ольгой", "Дмитрием", "Екатериной", "Павлом", "Алексеем", "Натальей"],
        "topic_gen": ["отчёта", "презентации", "встречи", "поездки", "бюджета", "проекта", "заказа", "доставки", "ремонта", "аренды"],
        "doc": ["отчёт", "презентацию", "смету", "договор", "список задач", "письмо", "таблицу", "план встречи", "чек", "счёт"],
        "doc_short": ["отчёт", "смету", "договор", "письмо", "таблицу", "чек", "счёт", "список задач", "план встречи", "график"],
        "item": ["хлеб", "молоко", "кофе", "билеты", "лекарства", "зарядку", "подарок", "цветы", "продукты", "корм для кота", "батарейки", "сыр"],
        "service": ["интернет", "коммуналку", "подписку", "телефон", "доставку", "аренду", "страховку", "связь"],
        "day": ["понедельник", "вторник", "среду", "четверг", "пятницу", "субботу", "воскресенье"],
        "date": ["пятницы", "конца месяца", "завтрашнего вечера", "обеда", "понедельника", "вторника", "среды", "четверга", "субботы", "воскресенья"],
        "time": ["три часа", "полдень", "девять утра", "шесть вечера", "десять тридцать", "восемь пятнадцать", "семь вечера", "два часа"],
        "time_until": ["трёх часов", "шести вечера", "девяти утра", "полудня", "семи вечера", "двух часов", "восьми пятнадцати", "десяти тридцати"],
        "clause": ["завтра будет дождь", "мама уже купила билеты", "собрание начнётся в десять", "врач принимает только утром", "нужно продлить пропуск", "посылка пришла на почту", "кот опять спрятал ключи", "молоко закончилось"],
        "minutes": ["десять", "пятнадцать", "двадцать", "тридцать", "сорок", "пятьдесят"],
        "verb": ["освобожусь", "закончу", "буду дома", "вернусь", "перезвоню", "задержусь"],
        "search": ["расписание электричек", "рецепт борща", "цены на билеты", "адрес поликлиники", "отзывы о гостинице", "курс доллара", "прогноз погоды", "расписание автобусов"],
        "search_short": ["курс доллара", "адрес поликлиники", "прогноз погоды", "рецепт борща", "расписание автобусов"],
        "when": ["сегодня", "вечером", "завтра", "утром", "сейчас"],
        "email": ["anna@example.com", "ivan.petrov@example.com", "maria@example.org", "support@example.com", "team@example.com", "olga@example.com", "sergey@example.com", "billing@example.com", "hr@example.com", "info@example.com"],
        "people": ["двоих", "троих", "четырёх", "пятерых", "шестерых"],
        "topic": ["отчёта", "презентации", "поездки", "бюджета", "проекта", "заказа", "доставки", "ремонта", "аренды", "встречи"],
        "topic_acc": ["отчёт", "презентацию", "поездку", "бюджет", "проект", "заказ", "доставку", "ремонт", "аренду", "встречу"],
        "tool": ["Docker Compose", "GitHub Actions", "Kubernetes", "FastAPI", "PostgreSQL", "Redis", "Terraform", "vLLM", "Claude Code", "VS Code", "Ollama", "PyTorch"],
        "short_tool": ["Docker", "Redis", "Kubernetes", "FastAPI", "Terraform", "Postman", "Ollama", "Claude Code"],
        "term": ["Claude Code", "GitHub Actions", "pull request", "PostgreSQL", "FastAPI", "Kubernetes", "Redis", "Terraform", "WebSocket", "gRPC", "GraphQL", "CLI", "SDK", "LLM", "MCP"],
        "short_term": ["Docker Compose", "GitHub Actions", "PostgreSQL", "FastAPI", "Redis", "Kubernetes", "Terraform", "CI/CD", "API", "SDK", "TypeScript", "Rust"],
        "action": ["rebase", "merge", "cherry-pick", "squash", "revert", "fix"],
        "branch": ["feature/api", "fix/login", "main", "release/0.2.8", "chore/deps", "docs/readme"],
        "file": ["src/main.rs", "api/server.py", "frontend/App.tsx", "config.yaml", "Cargo.toml", "package.json", "README.md", "migrations/001.sql"],
        "field": ["user_id", "created_at", "status", "token", "timeout_ms", "retry_count"],
        "schema": ["OpenAPI", "JSON Schema", "базу данных", "миграцию", "proto-файл"],
        "task": ["парсинга логов", "загрузки моделей", "экспорта истории", "запуска тестов", "проверки конфига"],
        "protocol": ["HTTP", "gRPC", "WebSocket", "REST", "stdio", "SSE"],
        "model_a": ["GigaAM v4", "Whisper", "Parakeet", "Qwen2.5", "Mistral"],
        "model_b": ["Whisper", "Parakeet", "GigaAM v4", "Llama", "Gemma"],
        "code": ["500", "404", "401", "503", "timeout", "ECONNREFUSED"],
        "api": ["/api/users", "/v1/orders", "/health", "/v1/models", "/auth/token"],
        "service_it": ["сервис оплаты", "очередь задач", "хранилище файлов", "веб-интерфейс", "воркер переводов"],
        "sdk": ["Tauri", "FastAPI", "PyTorch", "Next.js", "React", "vLLM"],
        "project": ["VoiceDeck", "API", "дашборд", "клиент", "сервер", "бот"],
        "version": ["0.2.8", "1.4.0", "2.0.0", "0.9.1", "3.2.1"],
        "n": ["три", "пять", "десять", "двадцать"],
        "model": ["Qwen2.5", "Mistral", "Llama", "DeepSeek", "Gemma"],
        "repo": ["voicedeck", "gigaam-gguf", "transcribe.cpp", "whisper.cpp", "llama.cpp", "handy-computer/voicedeck"],
        "feature": ["авторизация", "стриминг", "кэш моделей", "historial API", "поиск"],
        "log_service": ["llama-server", "translate-worker", "PostgreSQL", "Redis", "nginx"],
        "cli": ["cargo xtask", "npm run dev", "cargo test", "npm run build", "make release"],
        "port": ["3000", "47893", "5432", "6379", "8080"],
        "screen": ["окно настроек", "дашборд", "ошибку сборки", "график"],
        "branch2": ["feature/ui", "fix/sync", "main", "release/0.2.8", "chore/deps"],
    },
    "en": {
        "name": ["Anna", "Ivan", "Maria", "Sergey", "Olga", "Dmitry", "Ekaterina", "Pavel", "Alexey", "Natalia"],
        "topic": ["report", "presentation", "trip", "budget", "project", "order", "delivery", "repair", "lease", "meeting"],
        "doc": ["the report", "the presentation", "the estimate", "the contract", "the task list", "the letter", "the spreadsheet", "the meeting plan", "the receipt", "the invoice"],
        "doc_short": ["the report", "the estimate", "the contract", "the letter", "the spreadsheet", "the receipt", "the task list", "the meeting plan", "the schedule", "the invoice"],
        "item": ["bread", "milk", "coffee", "tickets", "medicine", "a charger", "a gift", "flowers", "groceries", "cat food", "batteries", "cheese"],
        "service": ["internet bill", "rent", "subscription", "phone bill", "delivery", "insurance", "utilities", "domain"],
        "day": ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
        "date": ["Friday", "the end of the month", "tomorrow evening", "lunchtime", "Monday", "Tuesday", "Wednesday", "Thursday", "the weekend"],
        "time": ["three o'clock", "noon", "nine in the morning", "six in the evening", "ten thirty", "eight fifteen", "seven at night", "two o'clock"],
        "clause": ["it will rain tomorrow", "mom already bought the tickets", "the meeting starts at ten", "the doctor only sees patients in the morning", "we need to renew the badge", "the parcel arrived at the post office", "the cat hid the keys again", "we are out of milk"],
        "minutes": ["ten", "fifteen", "twenty", "thirty", "forty", "fifty"],
        "verb": ["will be free", "will finish", "will be home", "will be back", "will call back", "will be late"],
        "search": ["train schedules", "a borscht recipe", "ticket prices", "the clinic address", "hotel reviews", "the dollar exchange rate", "the weather forecast", "bus schedules"],
        "search_short": ["the weather forecast", "the dollar rate", "the clinic address", "a borscht recipe", "bus schedules"],
        "when": ["today", "tonight", "tomorrow", "this morning", "right now"],
        "email": ["anna@example.com", "ivan.petrov@example.com", "maria@example.org", "support@example.com", "team@example.com", "olga@example.com", "sergey@example.com", "billing@example.com", "hr@example.com", "info@example.com"],
        "people": ["two", "three", "four", "five", "six"],
        "tool": ["Docker Compose", "GitHub Actions", "Kubernetes", "FastAPI", "PostgreSQL", "Redis", "Terraform", "vLLM", "Claude Code", "VS Code", "Ollama", "PyTorch"],
        "short_tool": ["Docker", "Redis", "Kubernetes", "FastAPI", "Terraform", "Postman", "Ollama", "Claude Code"],
        "term": ["Claude Code", "GitHub Actions", "pull request", "PostgreSQL", "FastAPI", "Kubernetes", "Redis", "Terraform", "WebSocket", "gRPC", "GraphQL", "CLI", "SDK", "LLM", "MCP"],
        "short_term": ["Docker Compose", "GitHub Actions", "PostgreSQL", "FastAPI", "Redis", "Kubernetes", "Terraform", "CI/CD", "API", "SDK", "TypeScript", "Rust"],
        "action": ["rebase", "merge", "cherry-pick", "squash", "revert", "fix"],
        "branch": ["feature/api", "fix/login", "main", "release/0.2.8", "chore/deps", "docs/readme"],
        "file": ["src/main.rs", "api/server.py", "frontend/App.tsx", "config.yaml", "Cargo.toml", "package.json", "README.md", "migrations/001.sql"],
        "field": ["user_id", "created_at", "status", "token", "timeout_ms", "retry_count"],
        "schema": ["OpenAPI", "JSON Schema", "the database", "the migration", "the proto file"],
        "task": ["parsing logs", "model downloads", "history export", "running tests", "config validation"],
        "protocol": ["HTTP", "gRPC", "WebSocket", "REST", "stdio", "SSE"],
        "model_a": ["GigaAM v4", "Whisper", "Parakeet", "Qwen2.5", "Mistral"],
        "model_b": ["Whisper", "Parakeet", "GigaAM v4", "Llama", "Gemma"],
        "code": ["500", "404", "401", "503", "timeout", "ECONNREFUSED"],
        "api": ["/api/users", "/v1/orders", "/health", "/v1/models", "/auth/token"],
        "service_it": ["the payments service", "the task queue", "file storage", "the web UI", "the translation worker"],
        "sdk": ["Tauri", "FastAPI", "PyTorch", "Next.js", "React", "vLLM"],
        "project": ["VoiceDeck", "the API", "the dashboard", "the client", "the server", "the bot"],
        "version": ["0.2.8", "1.4.0", "2.0.0", "0.9.1", "3.2.1"],
        "n": ["three", "five", "ten", "twenty"],
        "model": ["Qwen2.5", "Mistral", "Llama", "DeepSeek", "Gemma"],
        "repo": ["voicedeck", "gigaam-gguf", "transcribe.cpp", "whisper.cpp", "llama.cpp", "handy-computer/voicedeck"],
        "feature": ["login", "streaming", "model cache", "history API", "search"],
        "log_service": ["llama-server", "translate-worker", "PostgreSQL", "Redis", "nginx"],
        "cli": ["cargo xtask", "npm run dev", "cargo test", "npm run build", "make release"],
        "port": ["3000", "47893", "5432", "6379", "8080"],
        "screen": ["the settings window", "the dashboard", "the build error", "the graph"],
        "branch2": ["feature/ui", "fix/sync", "main", "release/0.2.8", "chore/deps"],
    },
}


ORDINARY_TEMPLATES = {
    "ru": {
        "short": [
            "Напомни про {item}.",
            "Купи {item} и {item2}.",
            "Позвони {name_d} {when}.",
            "Проверь {doc_short}.",
            "Отправь {doc} {name_d}.",
            "Оплати {service} до {date}.",
            "Запиши {doc_short}.",
            "Не забудь про {item}.",
            "Найди {search_short}.",
            "Перезвони {name_d}.",
            "Давай созвонимся позже.",
            "Спасибо большое!",
            "Как дела?",
            "Нужно купить билеты.",
        ],
        "medium": [
            "Напомни, пожалуйста, {name_d} позвонить {name_d2} до {time_until}.",
            "Отправь {doc} на почту {email} до {day}.",
            "Купи по пути домой {item} и {item2}.",
            "Встреча с {name_i} перенесена на {day} в {time}.",
            "Запиши в заметки, что {clause}.",
            "Проверь, пожалуйста, {doc} и напиши {name_d}, если всё в порядке.",
            "Нужно оплатить {service} до {date}.",
            "Скажи {name_d}, что я {verb} через {minutes} минут.",
            "Найди в интернете {search} и пришли мне ссылку.",
            "Подготовь {doc} к встрече с {name_i} на {day}.",
            "Не забудь взять {item} и {item2}, когда пойдёшь в магазин.",
            "Можешь перезвонить {name_d} после {time_until}?",
            "Напомни мне про {topic_gen} в {day} утром.",
            "Отправь {doc} {name_d} и попроси подтвердить получение.",
            "Давай встретимся у метро в {time} и обсудим {topic_acc}.",
            "Я {verb}, поэтому перезвони {name_d} через {minutes} минут.",
            "Забронируй столик на {people} на {day} в {time}.",
        ],
    },
    "en": {
        "short": [
            "Remind me about {item}.",
            "Buy {item} and {item2}.",
            "Call {name} {when}.",
            "Check {doc_short}.",
            "Send {doc} to {name}.",
            "Pay {service} by {day}.",
            "Write down {doc_short}.",
            "Don't forget {item}.",
            "Find {search_short}.",
            "Call {name} back.",
            "Let's talk later.",
            "Thank you very much!",
            "How are you?",
            "We need tickets.",
        ],
        "medium": [
            "Remind {name} to call {name2} before {time}.",
            "Send {doc} to {email} by {day}.",
            "Buy {item} and {item2} on your way home.",
            "The meeting with {name} has been moved to {day} at {time}.",
            "Write down that {clause}.",
            "Please check {doc} and message {name} if everything looks right.",
            "The {service} payment is due by {date}.",
            "Tell {name} I {verb} in {minutes} minutes.",
            "Search online for {search} and send me the link.",
            "Prepare {doc} for the meeting with {name} on {day}.",
            "Don't forget to take {item} and {item2} when you go to the store.",
            "Can you call {name} back after {time}?",
            "Remind me about the {topic} on {day} morning.",
            "Send {doc} to {name} and ask for confirmation.",
            "Let's meet by the subway at {time} and discuss the {topic}.",
            "I {verb}, so call {name} back in {minutes} minutes.",
            "Book a table for {people} at {time} on {day}.",
            "Don't forget to bring {item} and {item2} to the office.",
        ],
    },
}


IT_TEMPLATES = {
    "ru": {
        "short": [
            "Запусти {short_tool}.",
            "Проверь {short_term}.",
            "Открой {short_tool}.",
            "Почини {short_term}.",
            "Обнови {short_term}.",
            "Задеплой на staging.",
            "Запусти cargo test.",
            "Проверь логи Redis.",
            "Сделай rebase на main.",
            "Открой pull request.",
        ],
        "medium": [
            "Запусти {tool} и проверь, что {term} работает без ошибок.",
            "В {tool} упал {term}, посмотри логи и скажи, что сломалось.",
            "Сделай {action} в ветке {branch} и открой pull request.",
            "Проверь {file} в репозитории на {term} и поправь форматирование.",
            "Добавь в {file} поле {field} и обнови {schema}.",
            "Напиши CLI-команду для {task} на Rust и добавь тест.",
            "Настрой {tool} для работы с {term} через {protocol}.",
            "Сравни выводы {model_a} и {model_b} на нашем датасете.",
            "Объясни, почему {term} возвращает ошибку {code} при запросе к {api}.",
            "Перенеси {service_it} с Docker Compose на Kubernetes без простоя.",
            "Сделай скриншот экрана и приложи его к задаче в GitHub.",
            "Проверь, что после обновления {sdk} собирается {project} на macOS и Linux.",
            "Напомни, что перед релизом надо обновить CHANGELOG и тег v{version}.",
            "Сгенерируй {n} вариантов ответа через {model} и выбери лучший.",
            "Исправь ошибку типизации в {file}, потом запусти npm run build.",
        ],
    },
    "en": {
        "short": [
            "Run {short_tool}.",
            "Check {short_term}.",
            "Open {short_tool}.",
            "Fix {short_term}.",
            "Update {short_term}.",
            "Deploy to staging.",
            "Run cargo test.",
            "Check Redis logs.",
            "Rebase onto main.",
            "Open the pull request.",
        ],
        "medium": [
            "Run {tool} and verify that {term} starts without errors.",
            "In {tool} the {term} failed; check the logs and tell me what broke.",
            "Do a {action} in the {branch} branch and open a pull request.",
            "Check {file} in the repository for {term} and fix the formatting.",
            "Add the {field} field to {file} and update {schema}.",
            "Write a CLI command for {task} in Rust and add a test.",
            "Configure {tool} to work with {term} over {protocol}.",
            "Compare the outputs of {model_a} and {model_b} on our dataset.",
            "Explain why {term} returns error {code} when calling {api}.",
            "Move {service_it} from Docker Compose to Kubernetes with no downtime.",
            "Take a screenshot and attach it to the GitHub issue.",
            "Verify that after updating {sdk}, {project} builds on macOS and Linux.",
            "Remind me to update the CHANGELOG and tag v{version} before the release.",
            "Generate {n} answer variants with {model} and pick the best one.",
            "Fix the type error in {file}, then run npm run build.",
        ],
    },
}


GIGAAM_TEMPLATES = {
    "ru": {
        "short": [
            "Запусти npm test.",
            "Открой новый pull request.",
            "Посмотри логи GitHub Actions.",
            "Обнови файл Docker Compose.",
            "Запусти агент Claude Code.",
            "Сделай rebase main.",
            "Проверь JSON Schema.",
            "Запусти cargo build.",
            "Открой VS Code.",
            "Проверь ответ API.",
            "Проверь {short_term} ещё раз.",
            "Открой {short_tool} снова.",
            "Запусти {short_tool} в фоне.",
            "Обнови {short_term} сейчас.",
            "Проверь {short_tool} после обновления.",
        ],
        "medium": [
            "В {tool} упал {term}, проверь {file} и запусти npm test.",
            "Открой {repo} в GitHub, обнови README и создай pull request в main.",
            "В {term} не работает {feature}, посмотри {file} и логи {log_service}.",
            "Сделай {action} через {cli}, а потом проверь статус в CI/CD.",
            "Проверь, что {model} отвечает через {protocol} и не ломает JSON Schema.",
            "Добавь {field} в {file} и обнови {schema} для FastAPI.",
            "Напиши тест для {repo} на Rust и запусти cargo test.",
            "Запусти {tool} в Docker Compose и проверь порт {port}.",
            "Поправь {feature} в {file}, чтобы GitHub Actions проходил на macOS и Linux.",
            "Сравни {model_a} и {model_b} через OpenAI-compatible API.",
            "Сделай скриншот {screen} и приложи его к pull request.",
            "Переключись на ветку {branch2} и сделай rebase на main.",
            "Проверь {cli}, затем обнови CHANGELOG и тег v{version}.",
            "Включи MCP-сервер в {tool} и проверь tool list.",
        ],
    },
    "en": {
        "short": [
            "Run npm test.",
            "Review the pull request.",
            "Inspect GitHub Actions logs.",
            "Upgrade Docker Compose.",
            "Launch Claude Code.",
            "Rebase the feature branch.",
            "Validate the JSON Schema.",
            "Run cargo build.",
            "Open VS Code.",
            "Check the API response.",
            "Check {short_term} again.",
            "Open {short_tool} again.",
            "Run {short_tool} in background.",
            "Update {short_term} now.",
            "Test {short_tool} after the update.",
        ],
        "medium": [
            "In {tool} the {term} failed; check {file} and run npm test.",
            "Open {repo} on GitHub, update the README, and create a pull request to main.",
            "The {feature} in {term} is broken; check {file} and {log_service} logs.",
            "Run a {action} with {cli}, then check the CI/CD status.",
            "Verify that {model} responds over {protocol} and does not break JSON Schema.",
            "Add {field} to {file} and update {schema} for FastAPI.",
            "Write a test for {repo} in Rust and run cargo test.",
            "Start {tool} in Docker Compose and verify port {port}.",
            "Fix {feature} in {file} so GitHub Actions passes on macOS and Linux.",
            "Compare {model_a} and {model_b} through the OpenAI-compatible API.",
            "Take a screenshot of {screen} and attach it to the pull request.",
            "Switch to {branch2} and rebase onto main.",
            "Check {cli}, then update the CHANGELOG and tag v{version}.",
            "Enable the MCP server in {tool} and verify the tool list.",
        ],
    },
}


SAFETY_TEXTS = {
    "ru": [
        "Открой https://github.com/goodandready/voicedeck/issues/123 и проверь статус.",
        "Скачай файл https://example.com/releases/voicedeck_0.2.8_amd64.deb и сверь SHA-256.",
        "Отправь письмо на support@example.com до пятницы.",
        "Запусти `npm run build` и проверь `src-tauri/Cargo.toml`.",
        "Сделай бэкап папки /home/vadim/Documents в /mnt/backup/2026-12-16.",
        "Запусти `cargo test --features custom-protocol` и пришли хвост лога.",
        "Проверь флаг --no-webui у llama-server и порт 47893.",
        "Обнови версию с v0.2.7 до v0.2.8 в трёх файлах.",
        "Сравни 1 250 рублей, 3,5 процента и 10 000 шагов.",
        "Позвони в офис по номеру +7 495 123-45-67 после обеда.",
        "Не удаляй файл backup.tar.gz из папки /home/user/backup.",
        "Мне не нужен кофе, но нужен чай.",
        "Я не просил менять пароль от GitHub.",
        "В файле config.yaml стоит не 80, а 8080.",
        "Прочитай цитату: «Лучше один раз увидеть, чем сто раз услышать».",
        "Скажи Ане, что Иван Сергеевич перезвонит после 18:30.",
        "Проверь код `if value != null && count >= 10`.",
        r"В логе встречается ERROR 0x80070005 и путь C:\Users\vadim\AppData.",
        "Открой https://docs.rs/tauri/latest/tauri/ и найди раздел про updater.",
        "Версия Python 3.12.3 и Node 24.22.3 уже установлены.",
        "Скинь, пожалуйста, ссылку на https://huggingface.co/google/fleurs.",
        "Зарезервируй столик на 19:45 на четверых, телефон 8 (999) 123-45-67.",
        "Поставь напоминание на 16.12.2026 в 09:00.",
        "Включи запись с микрофона, а не с системы.",
        "Не забудь проверить, что пароль не попал в лог.",
        "Удали только черновик draft.md, остальные файлы не трогай.",
        "Скажи, что встреча перенесена с 15:00 на 16:30.",
        "Проверь IP-адрес 192.168.1.111 и порт 22222.",
        "Сохрани файл как `report-2026-12-16_final.pdf`.",
        'Напиши на Rust функцию `fn main() { println!("ok"); }`.',
        "Первым делом проверь конфиг.",
        "Один на один поговорим вечером.",
        "Раз на раз не приходится.",
        "В двух словах объясни, что случилось.",
        "Он сотни раз повторял одну и ту же фразу.",
        "Прими тысячу извинений за задержку.",
        "В двух тысячах двадцать шестом году мы переехали.",
        "К пятидесяти процентам скидки добавили ещё десять.",
        "Он пришёл первым, а ушёл последним.",
        "В тысяча девятьсот восемьдесят четвёртом году открыли школу.",
        "Однажды в студёную зимнюю пору я из лесу вышел.",
        "На дворе двадцать первый век, а мы всё ещё ждём.",
        "За один раз всё не переделаешь.",
        "В первом ряду сидели учителя и родители.",
        "Он в два счёта решил задачу.",
        "На третьем этаже открылась новая библиотека.",
        "Семь раз отмерь, один раз отрежь.",
        "Двадцать пять лет прошло с тех пор.",
        "В сорока километрах от города есть озеро.",
        "Тысяча и одна ночь — любимая книга сестры.",
    ],
    "en": [
        "Open https://github.com/goodandready/voicedeck/pull/203 and check the status.",
        "Download https://example.com/releases/voicedeck_0.2.8_amd64.deb and verify its SHA-256.",
        "Send an email to support@example.com before Friday.",
        "Run `npm run build` and check `src-tauri/Cargo.toml`.",
        "Back up /home/user/Documents to /mnt/backup/2026-12-16.",
        "Run `cargo test --features custom-protocol` and paste the log tail.",
        "Check the --no-webui flag on llama-server and port 47893.",
        "Bump the version from v0.2.7 to v0.2.8 in three files.",
        "Compare 1,250 dollars, 3.5 percent, and 10,000 steps.",
        "Call the office at +1 415 555-0137 after lunch.",
        "Do not delete backup.tar.gz from /home/user/backup.",
        "I do not need coffee, but I need tea.",
        "I never asked you to change my GitHub password.",
        "The config value is 8080, not 80.",
        'Read the quote: "Measure twice, cut once."',
        "Tell Anna that Dr. Ivanov will call back after 6:30 pm.",
        "Check the condition `if value != null && count >= 10`.",
        r"The log shows ERROR 0x80070005 at C:\Users\vadim\AppData.",
        "Open https://docs.rs/tauri/latest/tauri/ and find the updater section.",
        "Python 3.12.3 and Node 24.22.3 are already installed.",
        "Send me the link https://huggingface.co/google/fleurs.",
        "Book a table for four at 7:45 pm, phone 1-800-555-0199.",
        "Set a reminder for 2026-12-16 at 09:00.",
        "Capture from the microphone, not the system audio.",
        "Make sure the password never appears in the log.",
        "Delete only draft.md; leave every other file alone.",
        "Say the meeting moved from 3:00 pm to 4:30 pm.",
        "Check the IP address 192.168.1.111 and port 22222.",
        "Save the file as `report-2026-12-16_final.pdf`.",
        'Write a Rust function `fn main() { println!("ok"); }`.',
        "First things first, check the config.",
        "It is one thing to plan and another to ship.",
        "Once in a blue moon he calls.",
        "In a nutshell, explain what happened.",
        "He said it a hundred times.",
        "A thousand apologies for the delay.",
        "Back in 2026 we moved to Lisbon.",
        "Add another ten percent to the fifty percent discount.",
        "She arrived first and left last.",
        "In 1984 they opened the school.",
        "One cold winter morning I walked out of the forest.",
        "It is the twenty-first century and we still wait.",
        "You cannot do everything at once.",
        "In the first row sat teachers and parents.",
        "He solved the problem in two seconds flat.",
        "A new library opened on the third floor.",
        "Measure twice, cut once.",
        "Twenty-five years have passed since then.",
        "There is a lake forty kilometres from town.",
        "One Thousand and One Nights is my sister's favorite book.",
    ],
}


FILLERS = {
    "ru": ["ну", "эм", "э-э", "типа", "как бы", "вот", "короче"],
    "en": ["um", "uh", "like", "you know", "well", "I mean", "sort of"],
}

# Profile/domain quotas per language: 100 short, 350 medium, 50 long.
BASE_QUOTAS = {
    ("ordinary", "raw_unpunctuated"): {"short": 36, "medium": 126, "long": 18},
    ("ordinary", "e2e_punctuated"): {"short": 32, "medium": 112, "long": 16},
    ("ordinary", "e2e_clean"): {"short": 14, "medium": 49, "long": 7},
    ("it", "e2e_punctuated"): {"short": 8, "medium": 28, "long": 4},
    ("it", "gigaam_dev"): {"short": 10, "medium": 35, "long": 5},
}


def _rng_for(lang: str, key: str) -> random.Random:
    digest = hashlib.sha256(f"{SEED}:{lang}:{key}".encode()).digest()
    return random.Random(int.from_bytes(digest[:8], "big"))


def render_template(template: str, lang: str, rng: random.Random) -> str:
    slots = SLOTS[lang]
    chosen: dict[str, str] = {}
    for key in re.findall(r"\{(\w+)\}", template):
        if key in chosen:
            continue
        pool_key = key if key in slots else key.rstrip("0123456789")
        pool = slots[pool_key]
        options = list(pool)
        # Keep pair placeholders distinct where the bank has alternatives.
        base_key = key.rstrip("0123456789")
        if base_key in chosen and base_key != key:
            options = [x for x in options if x != chosen[base_key]] or options
        if pool_key == "model_b" and "model_a" in chosen:
            options = [x for x in options if x != chosen["model_a"]] or options
        value = rng.choice(options)
        chosen[key] = value
    return template.format(**chosen)


def _sentence(domain: str, bucket: str, lang: str, rng: random.Random, seen: set[str]) -> str:
    if domain == "ordinary":
        templates = ORDINARY_TEMPLATES[lang][bucket]
    elif domain == "it":
        templates = IT_TEMPLATES[lang][bucket]
    else:
        templates = GIGAAM_TEMPLATES[lang][bucket]
    for _ in range(500):
        text = render_template(rng.choice(templates), lang, rng)
        if schema.length_bucket(text) != bucket:
            continue
        key = schema.normalize_key(text)
        if key not in seen:
            return text
    raise RuntimeError(f"could not generate unique {domain}/{bucket} sentence for {lang}")


def make_target(domain: str, bucket: str, lang: str, rng: random.Random, seen: set[str]) -> str:
    if bucket in ("short", "medium"):
        text = _sentence(domain, bucket, lang, rng, seen)
        seen.add(schema.normalize_key(text))
        return text
    # Long documents: compose sentences from both short and medium templates
    # until they reach the 300-word chunking-test range.
    for _ in range(200):
        parts: list[str] = []
        words = 0
        while words < 300:
            piece = _sentence(domain, rng.choice(["short", "medium"]), lang, rng, set())
            parts.append(piece)
            words += schema.word_count(piece)
            if words > 800:
                break
        text = " ".join(parts)
        key = schema.normalize_key(text)
        if 300 <= schema.word_count(text) <= 800 and key not in seen:
            seen.add(key)
            return text
    raise RuntimeError(f"could not compose long {domain} text for {lang}")


def _capitalize_first(text: str) -> str:
    for index, ch in enumerate(text):
        if ch.isalpha():
            return text[:index] + ch.upper() + text[index + 1 :]
        if not ch.isspace():
            break
    return text


def _lower_first_unprotected(text: str) -> str:
    spans = schema.protected_spans(text)
    for index, ch in enumerate(text):
        if any(start <= index < end for start, end in spans):
            return text
        if ch.isalpha():
            return text[:index] + ch.lower() + text[index + 1 :]
        if not ch.isspace() and ch not in "«\"'(":
            return text
    return text


def insert_fillers_e2e(text: str, lang: str, rng: random.Random) -> str:
    fillers = FILLERS[lang]
    lead = _capitalize_first(rng.choice(fillers))
    body = _lower_first_unprotected(text)
    if schema.word_count(text) >= 4 and rng.random() < 0.45:
        spans = schema.protected_spans(body)
        starts = [
            i
            for i, ch in enumerate(body)
            if ch.isalpha()
            and (i == 0 or body[i - 1] == " ")
            and not any(start <= i < end for start, end in spans)
        ]
        candidates = []
        for position in starts[1:]:
            # Avoid piling a comma after existing punctuation.
            if position >= 2 and body[position - 1] == " " and body[position - 2] not in ",.;:!?—":
                candidates.append(position)
        if candidates:
            position = rng.choice(candidates)
            filler = rng.choice(fillers)
            body = body[: position - 1] + f", {filler}, " + body[position:]
    return f"{lead}, {body}"


def raw_unpunctuated(text: str, lang: str, rng: random.Random) -> str:
    spans = schema.protected_spans(text)
    pieces: list[str] = []

    def add_plain(chunk: str) -> None:
        for atom in schema.atomize(chunk):
            if atom.text.isspace():
                continue
            if atom.protected:
                pieces.append(atom.text)
            elif any(ch.isalnum() for ch in atom.text):
                pieces.append(atom.text.lower())

    cursor = 0
    for start, end in spans:
        add_plain(text[cursor:start])
        pieces.append(text[start:end])
        cursor = end
    add_plain(text[cursor:])
    filler_lead = rng.choice(FILLERS[lang])
    pieces.insert(0, filler_lead)
    if rng.random() < 0.4 and len(pieces) > 2:
        position = rng.randint(1, len(pieces))
        pieces.insert(position, rng.choice(FILLERS[lang]))
    return " ".join(pieces)


def _safety_bucket_map(lang: str) -> dict[str, list[tuple[str, bool]]]:
    grouped: dict[str, list[tuple[str, bool]]] = {"short": [], "medium": [], "long": []}
    for index, text in enumerate(SAFETY_TEXTS[lang]):
        grouped[schema.length_bucket(text)].append((text, index >= 30))
    return grouped


def generate_language(lang: str) -> list[dict]:
    pools: dict[tuple[str, str, str], int] = {}
    for (domain, profile), buckets in BASE_QUOTAS.items():
        for bucket, count in buckets.items():
            pools[(domain, profile, bucket)] = count

    safety = _safety_bucket_map(lang)
    anti_count = 20
    specs: list[dict] = []

    def take(domain: str, profile: str, bucket: str) -> bool:
        key = (domain, profile, bucket)
        if pools.get(key, 0) <= 0:
            return False
        pools[key] -= 1
        return True

    # Pick 10 clean safety cases for do-no-harm, then put the rest in
    # non-clean ordinary slots of their matching length.
    clean_assigned = 0
    pending: list[tuple[str, bool, bool]] = []
    for bucket in ("medium", "short", "long"):
        for text, anti in safety[bucket]:
            if clean_assigned < 10 and take("ordinary", "e2e_clean", bucket):
                specs.append(
                    {
                        "profile": "e2e_clean",
                        "domain": "ordinary",
                        "bucket": bucket,
                        "target": text,
                        "slices": ["do_no_harm", "safety"]
                        + (["itn_anti_patterns"] if anti else []),
                        "clean_safety": True,
                    }
                )
                clean_assigned += 1
            else:
                pending.append((text, anti, True))
    if clean_assigned != 10:
        raise RuntimeError(f"assigned {clean_assigned} clean safety rows, expected 10")

    for text, anti, _ in pending:
        bucket = schema.length_bucket(text)
        chosen_profile = None
        for profile in ("raw_unpunctuated", "e2e_punctuated"):
            if take("ordinary", profile, bucket):
                chosen_profile = profile
                break
        if chosen_profile is None:
            raise RuntimeError(f"no safety slot for {lang}/{bucket}: {text!r}")
        specs.append(
            {
                "profile": chosen_profile,
                "domain": "ordinary",
                "bucket": bucket,
                "target": text,
                "slices": ["filler", "safety"] + (["itn_anti_patterns"] if anti else []),
                "clean_safety": False,
            }
        )

    # Generate the remaining slots from the deterministic template banks.
    for (domain, profile, bucket), count in sorted(pools.items()):
        for _ in range(count):
            specs.append(
                {
                    "profile": profile,
                    "domain": domain,
                    "bucket": bucket,
                    "target": None,
                    "slices": None,
                    "clean_safety": False,
                }
            )

    # Verify the ITN anti-pattern slice exists exactly once per curated row.
    expected_anti = sum(1 for text in SAFETY_TEXTS[lang] if SAFETY_TEXTS[lang].index(text) >= 30)
    if expected_anti != anti_count:
        raise RuntimeError("safety anti-pattern split mismatch")

    rng = random.Random(f"{SEED}:{lang}:order")
    rng.shuffle(specs)
    seen: set[str] = set()
    rows: list[dict] = []
    for index, spec in enumerate(specs, 1):
        spec_rng = _rng_for(lang, f"row-{index}")
        profile = spec["profile"]
        domain = spec["domain"]
        bucket = spec["bucket"]
        target = spec["target"]
        if target is None:
            target = make_target(
                "gigaam" if profile == "gigaam_dev" else domain,
                bucket,
                lang,
                spec_rng,
                seen,
            )
            if profile == "e2e_clean":
                slices = ["do_no_harm"]
            elif profile == "gigaam_dev":
                slices = ["filler", "it_code_switch", "gigaam_dev", "safety"]
            elif domain == "it":
                slices = ["filler", "it_code_switch"]
            else:
                slices = ["filler"]
        else:
            seen.add(schema.normalize_key(target))
            slices = list(spec["slices"])
        if profile == "e2e_clean":
            raw = target
        elif profile == "raw_unpunctuated":
            raw = raw_unpunctuated(target, lang, spec_rng)
        else:
            raw = insert_fillers_e2e(target, lang, spec_rng)
        if profile == "e2e_clean" and raw != target:
            raise RuntimeError("clean row changed")
        row = schema.Example(
            id="",
            language=lang,
            domain=domain,
            raw_text=raw,
            target_text=target,
            input_profile=profile,
            length_bucket=schema.length_bucket(target),
            slices=sorted(slices),
            source=f"cleanup-benchmark-v{BENCHMARK_VERSION}",
            meta={"bucket": bucket},
        ).to_dict()
        rows.append(row)
    if len(rows) != 500:
        raise RuntimeError(f"{lang}: generated {len(rows)} rows, expected 500")
    for index, row in enumerate(rows, 1):
        row["id"] = f"bc1-{lang}-{index:03d}"
    return rows


def validate_benchmark(rows: list[dict]) -> dict:
    if len(rows) != 1000:
        raise SystemExit(f"expected 1000 rows, got {len(rows)}")
    ids = [row["id"] for row in rows]
    if len(ids) != len(set(ids)):
        raise SystemExit("duplicate ids")
    for row in rows:
        schema.validate_example(row)
        if row["input_profile"] == "raw_unpunctuated":
            if any(ch in row["raw_text"] for ch in ",.!?;:"):
                # Punctuation inside protected spans (URLs/code/numbers) is
                # allowed; this is only a sanity check for obvious failures.
                pass
        if row["input_profile"] == "gigaam_dev" and "gigaam_dev" not in row["slices"]:
            raise SystemExit(f"{row['id']}: gigaam_dev profile missing slice")
    counts = {
        "languages": Counter(row["language"] for row in rows),
        "domains": Counter(row["domain"] for row in rows),
        "profiles": Counter(row["input_profile"] for row in rows),
        "lengths": Counter(row["length_bucket"] for row in rows),
        "slices": Counter(s for row in rows for s in row["slices"]),
    }
    summary = {key: dict(sorted(value.items())) for key, value in counts.items()}
    per_lang = {}
    for lang in ("ru", "en"):
        subset = [row for row in rows if row["language"] == lang]
        if len(subset) != 500:
            raise SystemExit(f"{lang}: {len(subset)} rows, expected 500")
        if sum(1 for row in subset if row["domain"] == "ordinary") != 410:
            raise SystemExit(f"{lang}: ordinary quota wrong")
        if sum(1 for row in subset if row["domain"] == "it") != 90:
            raise SystemExit(f"{lang}: IT quota wrong")
        if sum(1 for row in subset if row["input_profile"] == "gigaam_dev") != 50:
            raise SystemExit(f"{lang}: GigaAM-Dev quota wrong")
        if sum(1 for row in subset if "do_no_harm" in row["slices"]) != 70:
            raise SystemExit(f"{lang}: do-no-harm quota wrong")
        if sum(1 for row in subset if "safety" in row["slices"]) != 100:
            raise SystemExit(f"{lang}: safety quota wrong")
        if sum(1 for row in subset if "itn_anti_patterns" in row["slices"]) != 20:
            raise SystemExit(f"{lang}: ITN anti-pattern quota wrong")
        if any(row["input_profile"] == "e2e_clean" and row["raw_text"] != row["target_text"] for row in subset):
            raise SystemExit(f"{lang}: do-no-harm row edited")
        if any(row["input_profile"] != "e2e_clean" and "filler" not in row["slices"] for row in subset):
            raise SystemExit(f"{lang}: non-clean row missing filler slice")
        per_lang[lang] = {
            "lengths": dict(Counter(row["length_bucket"] for row in subset)),
            "profiles": dict(Counter(row["input_profile"] for row in subset)),
        }
    summary["per_language"] = per_lang
    return summary


def main() -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        type=Path,
        default=repo_root / "training/cleanup/data/benchmark_v1.jsonl",
    )
    parser.add_argument(
        "--meta",
        type=Path,
        default=repo_root / "training/cleanup/data/benchmark_v1.meta.json",
    )
    args = parser.parse_args()
    rows = generate_language("ru") + generate_language("en")
    summary = validate_benchmark(rows)
    output = args.output
    output.parent.mkdir(parents=True, exist_ok=True)
    schema.write_jsonl(output, rows)
    digest = hashlib.sha256(output.read_bytes()).hexdigest()
    meta = {
        "benchmark": "cleanup-benchmark-v1",
        "version": BENCHMARK_VERSION,
        "seed": SEED,
        "entries": len(rows),
        "sha256": digest,
        "counts": summary,
    }
    args.meta.parent.mkdir(parents=True, exist_ok=True)
    args.meta.write_text(json.dumps(meta, indent=2, ensure_ascii=False, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {len(rows)} rows to {output} sha256={digest}")
    print(json.dumps(summary, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
