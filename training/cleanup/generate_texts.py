#!/usr/bin/env python3
"""Stage 1: synthetic text-scenario generator for cleanup training data.

Produces deterministic (raw_text, target_text) pairs with calibrated fillers,
punctuation/case noise, protected spans and RU+EN code-switching. Stage 0's
benchmark is loaded only to exclude its exact targets (no leakage); Stage 1
audio/ASR streams extend this text-only prototype.
"""
from __future__ import annotations

import argparse
import json
import random
import re
from pathlib import Path

import generate_benchmark as bench
import schema

SAFETY_TEMPLATES = {
    "ru": [
        "Открой https://github.com/example/repo-{n}/issues/{issue} и проверь статус.",
        "Отправь письмо на user{n}@example.com до {day}.",
        "Запусти `cargo test --package crate{n}` и пришли хвост лога.",
        "Проверь файл /home/user/project{n}/config.yaml и порт {port}.",
        "Обнови README.md и CHANGELOG.md перед релизом v0.{minor}.{patch}.",
        "Сравни {n1} рублей, {p} процента и {n2} шагов.",
        "Не удаляй файл backup-{n}.tar.gz из папки /mnt/backup/{n}.",
        "Позвони по номеру +7 495 {phone_a}-{phone_b}-{phone_c} после {time}.",
        "Проверь IP-адрес 192.168.1.{host} и порт {port}.",
        "Напиши на Rust функцию `fn task_{n}() {{ return {n}; }}` и запусти cargo test.",
        "Открой https://docs.rs/tauri/latest/tauri/ и найди раздел {n} про updater.",
        "Скажи {name_d}, что версия v0.{minor}.{patch} уже собрана на macOS и Linux.",
        "Проверь, что {flag} не отключает MCP-сервер в {tool}.",
        "Скопируй файл /var/log/app-{n}.log в /tmp/report-{n}.txt и не меняй его.",
        "Запусти `npm run build`.",
        "Проверь порт {port}.",
        "Отправь письмо на user{n}@example.com.",
        "Сверь версию v0.{minor}.{patch}.",
        "Проверь дату 2026-12-{day2} в календаре.",
        "Проверь файл /home/user/project{n}/config.yaml, пожалуйста.",
        "Открой https://example.com/docs/{n} в браузере.",
        "Напиши тест на Python и Node для {tool}.",
        "Он решил задачу в два счёта.",
        "Мы поговорим один на один.",
        "Она пришла первой, а ушла последней.",
        "В первом ряду сидели студенты.",
        "В две тысячи двадцать пятом году мы начали проект.",
        "Это стоит три тысячи двести рублей и пятьдесят копеек.",
        "Спасибо большое, всё работает отлично.",
        "Напиши тест для `module_{n}.py`.",
        "Проверь дату 2026-12-{day2}.",
        "Сверь контрольную сумму файла `build-{n}.zip`.",
        "Отправь письмо на support@example.com.",
        "Открой https://example.com/release/{n}.",
    ],
    "en": [
        "Open https://github.com/example/repo-{n}/issues/{issue} and check the status.",
        "Send an email to user{n}@example.com before {day}.",
        "Run `cargo test --package crate{n}` and paste the log tail.",
        "Check /home/user/project{n}/config.yaml and port {port}.",
        "Update README.md and CHANGELOG.md before release v0.{minor}.{patch}.",
        "Compare {n1} dollars, {p} percent, and {n2} steps.",
        "Do not delete backup-{n}.tar.gz from /mnt/backup/{n}.",
        "Call +1 415 {phone_a}-{phone_b} after {time}.",
        "Check IP address 192.168.1.{host} and port {port}.",
        "Write a Rust function `fn task_{n}() {{ return {n}; }}` and run cargo test.",
        "Open https://docs.rs/tauri/latest/tauri/ and find section {n} about updater.",
        "Tell {name} that version v0.{minor}.{patch} is built on macOS and Linux.",
        "Verify that {flag} does not disable the MCP server in {tool}.",
        "Copy /var/log/app-{n}.log to /tmp/report-{n}.txt and leave it untouched.",
        "Run `npm run build`.",
        "Verify port {port}.",
        "Send an email to user{n}@example.com.",
        "Check version v0.{minor}.{patch}.",
        "Check date 2026-12-{day2} on the calendar.",
        "Check /home/user/project{n}/config.yaml, please.",
        "Open https://example.com/docs/{n} in the browser.",
        "Write a test in Python and Node for {tool}.",
        "He solved the puzzle in two seconds flat.",
        "We will talk one on one.",
        "She arrived first and left last.",
        "In the first row sat students.",
        "In two thousand twenty-five we started the project.",
        "It costs three thousand two hundred dollars and fifty cents.",
        "Thank you very much, everything works great.",
    ],
}

PROFILE_WEIGHTS = (
    ("raw_unpunctuated", 0.33),
    ("e2e_punctuated", 0.43),
    ("e2e_clean", 0.14),
    ("gigaam_dev", 0.10),
)
EXTRA_TEMPLATES = {
    "ru": [
        "Сначала проверь {doc}, потом отправь {doc2} {name_d}.",
        "Список дел: {item} и {item2}.",
        "Важно: {clause}.",
        "Проверь {doc}; потом отправь {doc2} {name_d}.",
        "Помни: {name_d} позвонить до {time_until}.",
        "Сделай {action} в {branch}; потом открой pull request.",
        "Сравни {model_a} и {model_b}: выводы почти совпали.",
        "Запусти {tool} — проверь логи после старта.",
    ],
    "en": [
        "First check {doc}, then send {doc2} to {name}.",
        "To-do list: {item} and {item2}.",
        "Important: {clause}.",
        "Check {doc}; then send {doc2} to {name}.",
        "Remember: call {name} before {time}.",
        "Do a {action} in {branch}; then open a pull request.",
        "Compare {model_a} and {model_b}: the outputs are close.",
        "Run {tool} — check the logs after startup.",
    ],
}
EXTRA_TEMPLATES["ru"].extend([
    "На втором этаже открылась новая кофейня.",
    "На четвёртом этаже работает новый офис.",
    "На пятом этаже открылась выставка.",
    "На шестом этаже находится читальный зал.",
    "В {n} километрах от города есть озеро.",
    "В {n} километрах от города находится {project}.",
    "В {n} словах объясни, что случилось.",
    "В {n} словах опиши {doc}.",
    "{n} раз проверь, один раз отправь.",
    "Он за {n} минут решил задачу.",
    "Он {n} раз повторил одну и ту же фразу.",
    "Она {n} раз проверила {doc_short}.",
    "Однажды тихим летним вечером мы вышли к реке.",
    "Однажды ранним утром она открыла окно.",
    "Как-то раз поздней осенью мы поехали в горы.",
    "Поздним вечером мы вернулись домой и сразу легли спать.",
    "Три товарища — любимая книга брата.",
    "Война и мир — любимая книга отца.",
    "Двадцать тысяч лье под водой — любимая книга сына.",
    "Тихий Дон — любимый роман нашего отца.",
    "В {time} у нас встреча с {name_d}.",
    "Утром мы поговорили с {name_d}, а вечером снова созвонились.",
    "Скажи {name_d}, что Иван Петрович перезвонит после обеда.",
    "Передай {name_d}, что Анна Сергеевна приедет завтра.",
    "Скажи {name_d}, что Павел Андреевич уже купил билеты.",
    "Передай {name_d}, что Мария Ивановна ждёт звонка.",
    "Скажи {name_d}, что Сергей Владимирович вернётся вечером.",
    "Принеси свои извинения {name_d}.",
    "Он не принял извинений и ушёл.",
    "Прими тысячу извинений за опоздание.",
    "Забронируй столик на {people} на {day} в {time}, телефон 8 (999) 123-45-67.",
    "Закажи такси на {time}, телефон 8 (999) 765-43-21.",
    "Позвони на номер +7 495 222-33-44 после {time}.",
    "Напиши в поддержку на {email}.",
    "Отправь письмо на {email} до {date}.",
    "Открой https://example.com/release/42.",
    "Проверь письмо от team@example.com.",
    "Запусти тест для `module_42.py`.",
    "Проверь файл /home/user/project42/config.yaml, пожалуйста.",
])
EXTRA_TEMPLATES["ru"].extend([
    "Он {verb_m} первым, а {verb_m2} последним.",
    "Она пришла {ordinal_f}, а ушла последней.",
    "На дворе уже {num_nom} {ordinal_nom} век, а мы всё ещё ждём.",
    "На {floor} этаже открылся новый {place_nom}.",
    "На {floor} этаже открылась новая {place_fem}.",
    "В {num_loc} километрах от города есть {place_acc}.",
    "В {num_loc} километрах от города находится {place_nom}.",
    "В {num_loc} словах объясни, что случилось.",
    "Он два раза повторил одну и ту же фразу.",
    "Он три раза повторил одну и ту же фразу.",
    "Он решил задачу за три минуты.",
    "Он решил задачу за пять минут.",
    "Он решил задачу за десять минут.",
    "{book_title} — любимая книга {relative}.",
    "Скажи {name_d}, что {patronymic} перезвонит после {time}.",
    "Удали только {noun_acc}, остальные файлы не трогай.",
    "Мне не нужен {item}, но нужен {item2}.",
    "Я хотел {doc}, но передумал.",
    "Проверь {doc}, но не отправляй.",
    "Скинь, пожалуйста, ссылку на {email}.",
    "Напиши, пожалуйста, {name_d} и отправь {doc}.",
    "К сожалению, {doc} ещё не готов.",
    "Во-первых, проверь {doc}, а во-вторых, отправь {doc2} {name_d}.",
    "Забронируй столик на {people} на {day} в {time}, телефон +7 999 123-45-{tail}.",
    "Однажды холодным зимним утром мы вышли к реке.",
    "Однажды поздней осенней порой она вернулась домой.",
    "Однажды ранним летним утром мы поехали в горы.",
    "Однажды тихим зимним вечером я открыл окно.",
    "Однажды {adj_loc} {season_loc} порой мы уходили в лес.",
    "Встреча с {name_d} перенесена на {date_num} в {time_digits}.",
    "Зарезервируй столик на {date_num} в {time_digits} на {people}.",
    "Запиши напоминание на {date_num} в {time_digits}.",
    "Проверь порт {port} после обновления.",
    "Запусти {short_tool} в {time_digits}.",
    "Позвони {name_d} в {time_digits}.",
    "В {time_digits} начинается встреча с {name_d}.",
    "После {time_digits} позвони {name_d}.",
    "Версия Python {version} и Node {version2} уже установлены.",
    "Python {version} и Node {version2} установлены на macOS.",
    "Удали только {noun_acc} {file}, остальные файлы не трогай.",
    "Проверь только {file}, остальные файлы не трогай.",
    "Открой {file}, но ничего не меняй.",
    "С тех пор прошло {n} лет.",
    "С тех пор прошло уже {n} лет.",
    "Много лет прошло с тех пор.",
    "Несколько лет прошло с тех пор.",
    "Семь раз примерь, один раз отрежь.",
    "Пять раз проверь, один раз отправь.",
    "Три раза отмерь, один раз отрежь.",
    "Семь раз проверь, один раз запусти.",
    "К сорока процентам скидки добавили ещё пять.",
    "К тридцати процентам скидки добавили ещё семь.",
    "К шестидесяти процентам скидки добавили ещё десять.",
    "К пятнадцати процентам скидки добавили ещё два.",
    "Скинь, пожалуйста, {doc} {name_d}.",
    "Найди, пожалуйста, {doc}.",
    "Отправь, пожалуйста, {doc} {name_d}.",
    "Проверь, пожалуйста, {doc} и напиши {name_d}.",
])
EXTRA_SLOTS = {
    "ru": {
        "name_nom": ["Иван", "Павел", "Сергей", "Алексей", "Дмитрий"],
        "verb_m": ["пришёл", "ушёл", "ответил", "вернулся", "закончил", "позвонил", "прибежал", "улыбнулся"],
        "ordinal_f": ["первой", "второй", "третьей", "четвёртой"],
        "adj_loc": ["холодной", "поздней", "ранней", "тихой", "снежной"],
        "season_loc": ["зимней", "осенней", "весенней", "летней"],
        "date_num": ["16.12.2026", "17.12.2026", "18.12.2026", "19.12.2026", "20.12.2026"],
        "time_digits": ["09:00", "10:15", "11:30", "14:45", "18:20", "19:45"],
        "num_nom": ["двадцать", "тридцать", "сорок"],
        "ordinal_nom": ["первый", "второй", "третий", "четвёртый"],
        "floor": ["втором", "третьем", "четвёртом", "пятом", "шестом"],
        "place_nom": ["офис", "магазин", "музей", "ресторан", "спортзал", "читальный зал", "клуб"],
        "place_fem": ["кофейня", "библиотека", "выставка", "мастерская", "парикмахерская"],
        "place_acc": ["озеро", "поле", "здание", "помещение"],
        "num_loc": ["двух", "трёх", "пяти", "десяти", "двадцати"],
        "book_title": ["Три товарища", "Война и мир", "Тихий Дон", "Анна Каренина", "Мастер и Маргарита"],
        "relative": ["брата", "отца", "сестры", "матери", "сына", "дочери", "друга"],
        "patronymic": ["Иван Петрович", "Павел Андреевич", "Сергей Владимирович", "Алексей Николаевич", "Дмитрий Александрович", "Анна Сергеевна", "Мария Ивановна", "Ольга Николаевна", "Екатерина Павловна"],
        "noun_acc": ["черновик", "документ", "архив", "файл", "конспект", "отчёт"],
        "tail": ["11", "23", "45", "67", "78", "89", "90"],
        "tech_file": [
            "cleanup int 8", "module int 4", "build log 2", "release candidate",
            "config local 7", "app config 7", "sync worker 3", "audio test 9",
        ],
        "branch_name": [
            "cleanup runtime", "release branch", "feature test", "main branch",
            "sync branch", "audio branch", "desktop branch", "core branch",
        ],
    }
}
QUOTE_TEMPLATES = {
    "ru": [
        "Запиши, что пароль от Wi-Fi — «{password}».",
        "Кодовое слово для входа — «{password}».",
        "Название проекта — «{project}».",
        "Компания «{company}» открыла новый офис в {city}.",
        "В книге «{title}» есть интересная глава.",
        "Мы посмотрели фильм «{film}» вчера вечером.",
        "Он сказал: «{phrase}».",
        "Слово «{word}» пишется с двумя буквами.",
        "В статье «{title}» говорится о {topic}.",
        "Найди книгу «{title}» в библиотеке.",
        "Отправь сообщение с текстом «{phrase}» {name_d}.",
        "Сохрани документ под названием «{project}».",
        "В отчёте упоминается компания «{company}» и её проект «{project}».",
        "Он открыл файл «{project}» и проверил настройки.",
        "Напомни, что пароль от Wi-Fi — «{password}».",
        "Она сказала: «{phrase}» и вышла из комнаты.",
        # More direct-speech contexts: the first quote dataset had only two
        # direct-speech templates, so the quote head barely saw them.
        "Она сказала: «{phrase}».",
        "Он ответил: «{phrase}».",
        "Она ответила: «{phrase}».",
        "Он произнёс: «{phrase}».",
        "Она прошептала: «{phrase}».",
        "Я подумал: «{phrase}».",
        "Скажи: «{phrase}».",
        "Передай: «{phrase}».",
        "Он сказал: «{phrase}» и улыбнулся.",
        "Он сказал: «{phrase}» и повесил трубку.",
        "В письме написано: «{phrase}».",
        "На экране появилось сообщение: «{phrase}».",
        "Мы обсудили фильм «{film}».",
        "Компания «{company}» представила новый продукт.",
        "Проект «{project}» запущен в работу.",
        "В книге «{title}» рассказывается о {topic}.",
        "Мы посмотрели фильм «{film}» и обсудили его.",
        "Он открыл файл «{project}».",
        "Сохрани документ под названием «{project}» и отправь {name_d}.",
        "Прочитай цитату: «{phrase}».",
        "Он прочитал цитату: «{phrase}».",
        "В журнале «{title}» вышла статья.",
        "Он прочитал статью «{title}».",
        "Мы обсудили фильм «{film}» и книгу «{title}».",
        "Найди фильм «{film}» в каталоге.",
        "Он включил фильм «{film}».",
        "Компания «{company}» арендовала помещение в {city}.",
        "Компания «{company}» запустила новый сервис.",
        "Компания «{company}» подписала договор с партнёрами.",
        "Мы посмотрели фильм «{film}» вчера вечером.",
        "Мы обсудили фильм «{film}» вчера вечером.",
        "Он включил фильм «{film}» вчера вечером.",
        "Найди фильм «{film}» в каталоге и включи.",
        "Передай {name_d} сообщение с текстом «{phrase}».",
        "Напиши {name_d} сообщение с текстом «{phrase}».",
        "Компания «{company}» и проект «{project}» упомянуты в отчёте.",
        "Он открыл файл «{project}» и сохранил документ «{project2}».",
        "Он сказал: «{comma_phrase}».",
        "Она сказала: «{comma_phrase}».",
        "Прочитай цитату: «{comma_phrase}».",
        "Он прочитал цитату: «{comma_phrase}».",
        "В письме написано: «{comma_phrase}».",
        "На экране появилось сообщение: «{comma_phrase}».",
        "Отправь сообщение с текстом «{comma_phrase}» {name_d}.",
        "Запиши, что пароль от Wi-Fi «{password}», телефон офиса: {phone}.",
        "Напомни, что пароль от Wi-Fi «{password}», телефон офиса: {phone}.",
        "Пароль от Wi-Fi «{password}», телефон офиса: {phone}.",
        "Компания «{company}» представила проект «{project}».",
        "Компания «{company}» запустила проект «{project}».",
        "Компания «{company}» подписала договор с компанией «{company2}».",
        "В отчёте упоминаются компания «{company}» и проект «{project}».",
        "Открой файл «{project}» и папку «{project2}».",
        "Мы обсудили фильм «{film}» и книгу «{title}».",
    ],
    "en": [
        "Write down that the Wi-Fi password is «{password}».",
        "Save the document as «{project}».",
        "The company «{company}» opened a new office.",
        "He said: «{phrase}».",
        "Find the book «{title}» in the library.",
        "The article «{title}» discusses {topic}.",
        "The word «{word}» is spelled with two letters.",
        "She said: «{phrase}» and left the room.",
        "He answered: «{phrase}».",
        "She replied: «{phrase}».",
        "He said: «{phrase}» and smiled.",
        "We discussed the film «{film}».",
    ],
}

QUOTE_SLOTS = {
    "ru": {
        "password": ["роза 7 7", "сосна 42", "северный ветер 88", "кот 2026", "звёздный путь 5", "ключ 314", "весна 2025"],
        "project": ["Северный ветер", "Новый горизонт", "Тихий сад", "Вектор роста", "Умный дом", "Утренний свет"],
        "company": ["Ромашка", "Северный ветер", "Горизонт", "Вектор", "Импульс", "Альфа", "Тёплый дом"],
        "city": ["Москве", "Казани", "Новосибирске", "Сочи", "Екатеринбурге", "Самаре", "Туле"],
        "title": ["Мастер и Маргарита", "Тихий Дон", "Война и мир", "Анна Каренина", "Двадцать тысяч лье", "Белое солнце пустыни", "Унесённые ветром"],
        "film": ["Белое солнце пустыни", "Ирония судьбы", "Служебный роман", "Один дома", "Москва слезам не верит", "В бой идут одни старики"],
        "phrase": ["я вернусь завтра", "всё готово к встрече", "нужно проверить отчёт", "мы начинаем в девять", "да я согласен", "отчёт лежит на столе"],
        "word": ["интернет", "компилятор", "менеджер", "маркетинг", "процессор", "алгоритм", "документ"],
        "topic": ["экономике", "технологиях", "спорте", "путешествиях", "образовании", "истории", "музыке"],
        "name_d": ["Анне", "Ивану", "Марии", "Алексею", "Ольге", "Сергею"],
    },
    "en": {
        "password": ["rose 7 7", "pine 42", "north wind 88", "key 314", "summer 2025"],
        "project": ["North Wind", "New Horizon", "Quiet Garden", "Vector Growth", "Smart Home"],
        "company": ["Sunrise", "North Wind", "Horizon", "Vector", "Impulse"],
        "title": ["War and Peace", "Quiet Don", "Anna Karenina", "The White Sun", "Gone with the Wind"],
        "phrase": ["I will return tomorrow", "everything is ready", "we start at nine", "the report is on the table"],
        "word": ["internet", "compiler", "manager", "marketing", "processor"],
        "topic": ["economics", "technology", "sports", "travel", "education"],
        "name_d": ["Anna", "Ivan", "Maria", "Alex", "Olga"],
    },
}


# Composite Russian slots give the quote templates enough distinct word
# combinations for a 40k synthetic corpus without repeating targets.
_RU_COLORS = ["красная", "синяя", "белая", "зелёная", "тихая", "быстрая", "новая", "старая", "южная", "северная"]
_RU_NUMBERS = ["7 7", "42", "88", "2026", "314", "5", "19", "108", "73", "2025", "64", "11"]
_RU_ADJS = ["Северный", "Новый", "Тихий", "Умный", "Быстрый", "Ясный", "Добрый", "Ранний", "Летний", "Зимний", "Вольный", "Свежий"]
_RU_NOUNS = ["ветер", "горизонт", "сад", "дом", "путь", "свет", "берег", "город", "мост", "лес", "луг", "остров"]
_RU_COMPANIES = ["Ромашка", "Горизонт", "Вектор", "Импульс", "Альфа", "Восход", "Радуга", "Спутник", "Магнит", "Кварц", "Орбита", "Факел"]
_RU_EXTRA_COMPANIES = [
    "Заря", "Искра", "Пульс", "Эфир", "Комета", "Маяк", "Ритм", "Луч",
    "Зенит", "Мираж", "Волна", "Сфера", "Гранит", "Метеор", "Азимут",
    "Кедр", "Тайфун", "Торнадо", "Циклон", "Антей", "Альянс", "Прогресс",
    "Рубин", "Сапфир", "Топаз", "Агат", "Янтарь", "Нева", "Волга",
    "Днепр", "Ока", "Лена", "Енисей", "Байкал", "Кавказ", "Урал", "Сибирь",
    "Амур", "Туман", "Рассвет", "Закат", "Полдень", "Звезда", "Полярник",
    "Бриз", "Штиль", "Прибой", "Восход", "Салют", "Олимп", "Атлант",
    "Титан", "Кобальт", "Никель", "Медь", "Сталь", "Сплав", "Энергия",
    "Лазурь", "Изумруд", "Рубин", "Сатурн", "Нептун", "Плутон", "Юпитер",
    "Марс", "Венера", "Земля", "Луна", "Солнце", "Радуга", "Радужность",
    "Zoom", "Slack", "Figma", "Notion", "Trello", "Canva", "Dropbox",
    "GitLab", "GitHub", "Docker", "Jira", "Miro", "Asana", "Linear",
]
_RU_COMPANY_ROOTS = [
    "Вектор", "Орбита", "Импульс", "Горизонт", "Спутник", "Радуга",
    "Магнит", "Кварц", "Факел", "Ромашка", "Восход", "Альфа", "Заря",
    "Искра", "Пульс", "Комета", "Маяк", "Волна", "Сфера", "Гранит",
]
_RU_COMPANY_SUFFIXES = [
    "Тех", "Софт", "Пром", "Сервис", "Лаб", "Групп", "Трейд", "Логистик",
    "Медиа", "Финанс", "Телеком", "Энерго", "Строй", "Агро", "Моторс",
    "Диджитал", "Системс", "Технологии", "Решения", "Партнёр",
]
_RU_EXTRA_PROJECTS = [
    "Империя", "Легенда", "Престиж", "Ренессанс", "Панорама", "Перспектива",
    "Вершина", "Стрела", "Созвездие", "Равнина", "Мельница", "Лабиринт",
    "Каскад", "Пилигрим", "Форпост", "Цитадель", "Обитель", "Хранитель",
    "Эстафета", "Мозаика", "Палитра", "Симфония", "Мелодия", "Гармония",
    "Восхождение", "Путешествие", "Открытие", "Вдохновение", "Согласие",
    "Единство", "Наследие", "Достояние", "Причал", "Якорь", "Штурвал",
    "Парус", "Буревестник", "Горизонт", "Меридиан", "Экватор", "Полярис",
    "Альфа", "Бета", "Гамма", "Дельта", "Сигма", "Омега",
]
_RU_EXTRA_PROJECTS = list(dict.fromkeys(_RU_EXTRA_PROJECTS))
_RU_COMPANIES = list(dict.fromkeys(
    _RU_COMPANIES
    + _RU_EXTRA_COMPANIES
    + [f"{root} {suffix}" for root in _RU_COMPANY_ROOTS for suffix in _RU_COMPANY_SUFFIXES]
))
_RU_CITIES = ["Москве", "Казани", "Новосибирске", "Сочи", "Екатеринбурге", "Самаре", "Туле", "Омске", "Перми", "Уфе", "Твери", "Курске"]
_RU_PHONES = [
    "+7 495 123-45-67", "+7 812 456-78-90", "+7 495 765-43-21",
    "+7 499 111-22-33", "+7 903 555-44-55", "+7 916 777-88-99",
    "+7 495 222-33-44", "+7 812 987-65-43", "+7 495 314-15-92",
    "+7 926 123-45-67",
]
_RU_TITLES = ["Мастер и Маргарита", "Тихий Дон", "Война и мир", "Анна Каренина", "Двадцать тысяч лье", "Белое солнце пустыни", "Унесённые ветром", "Отцы и дети", "Герой нашего времени", "Преступление и наказание", "Вишнёвый сад", "Мёртвые души"]
_RU_FILMS = ["Белое солнце пустыни", "Ирония судьбы", "Служебный роман", "Один дома", "Москва слезам не верит", "В бой идут одни старики", "Карнавал", "Любовь и голуби", "Покровские ворота", "Жестокий романс", "Весна на Заречной улице", "Девчата"]
_RU_PHRASES = ["я вернусь завтра", "всё готово к встрече", "нужно проверить отчёт", "мы начинаем в девять", "да я согласен", "отчёт лежит на столе", "план уже утверждён", "перезвони после обеда", "встреча перенесена на пятницу", "данные сохранены", "задача выполнена", "проект готов к запуску", "я всё проверю вечером", "нужно купить билеты", "мы всё обсудим завтра", "решение уже принято", "тише едешь, дальше будешь", "семь раз отмерь, один раз отрежь", "всё хорошо, что хорошо кончается", "доверяй, но проверяй", "не спеши языком, торопись делом", "слово не воробей, вылетит не поймаешь", "любишь кататься, люби и саночки возить", "что посеешь, то и пожнёшь", "как аукнется, так и откликнется", "делу время, потехе час", "кончил дело, гуляй смело", "не имей сто рублей, а имей сто друзей", "в гостях хорошо, а дома лучше", "не всё то золото, что блестит", "сделал дело, гуляй смело", "утро вечера мудренее"]
_RU_PHRASE_WHEN = ["завтра", "вечером", "после обеда", "через час", "в пятницу", "утром", "в девять", "сегодня"]
_RU_PHRASES += [
    f"я {verb} {when}"
    for verb in ["вернусь", "приду", "позвоню", "проверю", "закончу", "отправлю", "перезвоню"]
    for when in _RU_PHRASE_WHEN
]
_RU_PHRASES += [
    f"мы {verb} {when}"
    for verb in ["вернёмся", "придём", "позвоним", "проверим", "закончим", "отправим", "перезвоним"]
    for when in _RU_PHRASE_WHEN
]
_RU_PHRASES += [
    f"он {verb} {when}"
    for verb in ["вернётся", "придёт", "позвонит", "проверит", "закончит", "отправит", "перезвонит"]
    for when in _RU_PHRASE_WHEN
]
_RU_PHRASES += [
    f"она {verb} {when}"
    for verb in ["вернётся", "придёт", "позвонит", "проверит", "закончит", "отправит", "перезвонит"]
    for when in _RU_PHRASE_WHEN
]
_RU_TITLES = list(_RU_TITLES) + [
    f"{adj} {noun}" for adj in _RU_ADJS for noun in _RU_NOUNS
]
_RU_FILMS = list(_RU_FILMS) + [
    f"{adj} {noun}" for adj in _RU_ADJS for noun in _RU_NOUNS
] + [
    "Карнавал", "Девчата", "Мимино", "Солярис", "Сталкер", "Зеркало",
    "Ностальгия", "Премьера", "Побег", "Встреча", "Гость", "Праздник",
    "История", "Легенда", "Тайна", "Дорога", "Мечта",
]
_RU_WORDS = [
    "интернет", "компилятор", "менеджер", "маркетинг", "процессор", "алгоритм",
    "документ", "сервер", "интерфейс", "протокол", "каталог", "терминал",
    "браузер", "редактор", "плагин", "модуль", "контейнер", "кластер",
    "маршрут", "запрос", "ответ", "ключ", "токен", "пароль", "профиль",
    "канал", "поток", "буфер", "архив", "отчёт", "договор", "проект",
    "сервис", "клиент", "агент", "бот", "скрипт", "шаблон", "формат",
]
_RU_TOPICS = [
    "экономике", "технологиях", "спорте", "путешествиях", "образовании",
    "истории", "музыке", "науке", "культуре", "политике", "медицине",
    "архитектуре", "литературе", "искусстве", "финансах", "маркетинге",
]
_RU_NAMES = ["Анне", "Ивану", "Марии", "Алексею", "Ольге", "Сергею", "Елене", "Павлу", "Дмитрию", "Наталье", "Виктору", "Ирине"]
QUOTE_SLOTS["ru"]["password"] = [f"{color} {number}" for color in _RU_COLORS for number in _RU_NUMBERS]
QUOTE_SLOTS["ru"]["project"] = [f"{adj} {noun}" for adj in _RU_ADJS for noun in _RU_NOUNS] + list(_RU_EXTRA_PROJECTS)
QUOTE_SLOTS["ru"]["company"] = list(_RU_COMPANIES) + [f"{adj} {noun}" for adj in _RU_ADJS for noun in _RU_NOUNS]
QUOTE_SLOTS["ru"]["company2"] = list(_RU_COMPANIES)
QUOTE_SLOTS["ru"]["phone"] = list(_RU_PHONES)
QUOTE_SLOTS["ru"]["city"] = list(_RU_CITIES)
QUOTE_SLOTS["ru"]["title"] = list(_RU_TITLES)
QUOTE_SLOTS["ru"]["film"] = list(_RU_FILMS)
QUOTE_SLOTS["ru"]["phrase"] = list(_RU_PHRASES)
QUOTE_SLOTS["ru"]["word"] = list(_RU_WORDS)
QUOTE_SLOTS["ru"]["topic"] = list(_RU_TOPICS)
QUOTE_SLOTS["ru"]["name_d"] = list(_RU_NAMES)
QUOTE_SLOTS["ru"]["project2"] = [f"{adj} {noun}" for adj in _RU_ADJS for noun in _RU_NOUNS] + list(_RU_EXTRA_PROJECTS)
_RU_COMMA_PHRASES = [
    "тише едешь, дальше будешь",
    "семь раз отмерь, один раз отрежь",
    "всё хорошо, что хорошо кончается",
    "доверяй, но проверяй",
    "любишь кататься, люби и саночки возить",
    "что посеешь, то и пожнёшь",
    "как аукнется, так и откликнется",
    "делу время, потехе час",
    "кончил дело, гуляй смело",
    "не имей сто рублей, а имей сто друзей",
    "в гостях хорошо, а дома лучше",
    "не всё то золото, что блестит",
    "сделал дело, гуляй смело",
    "не спеши языком, торопись делом",
    "слово не воробей, вылетит не поймаешь",
]
QUOTE_SLOTS["ru"]["comma_phrase"] = list(_RU_COMMA_PHRASES)


# Rule-driven scenarios for Russian punctuation rules documented in
# RU_PUNCTUATION_RULES.md. They complement the quote scenarios and give the
# model enough examples of intro words, politeness commas, "потому что",
# "то есть" and compound clauses to learn the non-deterministic rules.
RULE_PUNCT_TEMPLATES = {
    "ru": [
        "Во-первых, {person} {action} {place}.",
        "Во-вторых, {person} {action} {place}.",
        "В-третьих, {person} {action} {place}.",
        "В-четвёртых, {person} {action} {place}.",
        "Например, {person} {action} {place}.",
        "Конечно, {person} {action} {place}.",
        "Конечно же, {person} {action} {place}.",
        "К сожалению, {person} не {action}.",
        "Кстати, {person} {action} {place}.",
        "Кстати говоря, {person} {action} {place}.",
        "Впрочем, {person} {action} {place}.",
        "Следовательно, {person} {action} {place}.",
        "Пожалуйста, проверь {doc} и {item}.",
        "Проверь, пожалуйста, {doc} и {item}.",
        "Отправь {doc} {name_d}, пожалуйста.",
        "Скажи, пожалуйста, где находится {project}.",
        "Мы остались дома, потому что {clause2}.",
        "Я не пришёл, потому что {clause2}.",
        "Проверь {doc}, то есть {doc2}.",
        "Проверь {doc}, а потом отправь {doc2} {name_d}.",
        "Проверь {doc}, но не отправляй.",
        "Купи {item} и {item2}, пожалуйста.",
        "Если {condition}, позвони {name_d}.",
        "Когда {condition}, позвони {name_d}.",
        "Список дел: {doc}, {item} и {item2}.",
        "Важно: проверь {doc} до {time_until}.",
        "Помни: {name_nom} позвонит после {time_until}.",
    ],
    "en": [
        "First, {person} {action} {place}.",
        "For example, {person} {action} {place}.",
        "Of course, {person} {action} {place}.",
        "Please check {doc} and {item}.",
        "Check {doc}, please.",
        "We stayed home because {clause2}.",
        "Check {doc}, that is, {doc2}.",
        "Check {doc}, but do not send it.",
    ],
}

RULE_SLOTS = {
    "ru": {
        "person": [
            "Иван", "Анна", "Сергей", "Мария", "Алексей", "Ольга",
            "Павел", "Екатерина", "Дмитрий", "Наталья",
        ],
        "action": [
            "проверил отчёт", "позвонил Анне", "купил билеты",
            "отправил письмо", "закончил проект", "вернулся домой",
            "нашёл ключи", "подготовил презентацию", "проверил таблицу",
            "написал письмо",
        ],
        "place": [
            "в офисе", "дома", "на работе", "в Москве", "в Казани",
            "в библиотеке", "на почте", "в театре",
        ],
        "clause2": [
            "завтра будет дождь", "мама уже купила билеты",
            "собрание начнётся в десять", "врач принимает только утром",
            "нужно продлить пропуск", "посылка пришла на почту",
            "кот опять спрятал ключи", "молоко закончилось",
            "отчёт уже готов", "поезд приходит вечером",
        ],
        "condition": [
            "завтра будет дождь", "будет свободное время",
            "поезд придёт вечером", "отчёт будет готов",
            "собрание начнётся в десять",
        ],
    },
    "en": {
        "person": ["Anna", "Ivan", "Maria", "Sergey", "Olga", "Pavel"],
        "action": [
            "checked the report", "called Anna", "bought tickets",
            "sent the letter", "finished the project", "came home",
        ],
        "place": ["at the office", "at home", "at work", "in Moscow", "in Kazan"],
        "clause2": [
            "it will rain tomorrow", "mom already bought the tickets",
            "the meeting starts at ten", "the report is ready",
        ],
        "condition": ["it rains tomorrow", "the report is ready", "the train arrives tonight"],
    },
}

# Hard negatives for the quote head: realistic sentences containing names,
# brands, tools, documents and even "пароль от Wi-Fi" without quotation marks.
QUOTE_NEGATIVE_TEMPLATES = {
    "ru": [
        "Отправь {doc} {name_d} и попроси подтвердить получение.",
        "Обнови {tool} и проверь логи.",
        "Запусти {short_tool} после обновления.",
        "Проверь, что после обновления {tool} собирается сервер на macOS и Linux.",
        "Первым делом проверь {doc}.",
        "В двух тысячах двадцать шестом году мы начали проект.",
        "За один раз всё не переделаешь.",
        "Пароль от Wi-Fi — {password}.",
        "Пароль от Wi-Fi: {password}.",
        "Открой агент Claude Code и проверь настройки.",
        "Обнови Docker Compose перед релизом.",
        "Проверь сборку React после обновления.",
        "Запусти FastAPI и проверь логи.",
        "Обнови Redis перед релизом.",
        "Он сказал, что {clause2}.",
        "Она сказала, что {clause2}.",
        "Он ответил, что {clause2}.",
        "Он спросил, где находится {project}.",
        "Она спросила, когда начнётся встреча.",
        "Он сказал правду и ушёл.",
        "Она сказала спасибо и вышла из комнаты.",
        "Он сказал несколько слов и ушёл.",
        "Она сказала мне о встрече.",
        "Мы сказали ему о переносе.",
        "Он ответил на письмо.",
        "Она ответила на звонок.",
        "Он спросил дорогу до вокзала.",
        "Она спросила совета.",
        "Он подумал о поездке.",
        "Она подумала о завтрашнем дне.",
        "Он заметил ошибку в отчёте.",
        "Она заметила новую деталь.",
        "Он добавил сахар в чай.",
        "Она добавила ссылку в письмо.",
        "Он крикнул другу.",
        "Она прошептала ответ.",
        "Мы посмотрели фильм вчера вечером.",
        "Название проекта обсудим завтра.",
        "В книге есть интересная глава.",
        "Открой файл {tech_file} и проверь ветку {branch_name}.",
        "Обнови файл {tech_file} и проверь ветку {branch_name}.",
        "Проверь файл {tech_file} и отправь отчёт.",
        "Открой файл {tech_file} после обновления.",
        "Проверь ветку {branch_name} перед релизом.",
        "Скажи {name_d}, что {patronymic} перезвонит после {time_until}.",
        "Он сказал правду и ушёл.",
        "Она сказала спасибо и вышла из комнаты.",
        "Название проекта обсудим завтра.",
        "Мы посмотрели фильм вчера вечером.",
        "В книге есть интересная глава.",
        "Проверь {doc}, но не отправляй.",
        "Открой {doc} и пришли {name_d}.",
        "Мы обсудили {doc} и перешли к следующему пункту.",
        "Запусти {short_tool} и покажи хвост лога.",
        "Напиши {name_d}, что встреча перенесена на {day}.",
        "Сравни {doc} и {doc2} перед отправкой.",
    ],
    "en": [
        "Send {doc} to {name} and ask for confirmation.",
        "Update {tool} and check the logs.",
        "Run {short_tool} after the update.",
        "Check that {tool} builds on macOS and Linux after the update.",
        "First check {doc}.",
        "In two thousand twenty-six we started the project.",
        "He told the truth and left.",
        "She said thanks and left the room.",
        "We discussed the project name tomorrow.",
        "We watched a movie yesterday evening.",
        "Check {doc}, but do not send it.",
        "Open {doc} and send it to {name}.",
    ],
}
RULE_SLOTS["ru"]["password"] = QUOTE_SLOTS["ru"]["password"]
RULE_SLOTS["en"]["password"] = QUOTE_SLOTS["en"]["password"]

RULE_NEGATIVE_TEMPLATES = {
    "ru": [
        "Он сделал это наоборот.",
        "Он пришёл наконец.",
        "Мы закончили проект наконец.",
        "Она ушла наконец.",
        "Это значит, что встреча перенесена.",
        "Он всё сделал наоборот.",
    ],
    "en": [
        "He did it the other way around.",
        "He finally arrived.",
        "We finally finished the project.",
    ],
}


def strip_quote_marks(text: str) -> str:
    return text.replace("«", "").replace("»", "")


def capitalize_after_colon_quote(text: str) -> str:
    """Direct speech after a colon and message text after 'с текстом' start with a capital."""
    text = re.sub(r"(:\s*«)([а-яёa-z])", lambda m: m.group(1) + m.group(2).upper(), text)
    return re.sub(r"(с текстом\s+«)([а-яёa-z])", lambda m: m.group(1) + m.group(2).upper(), text)


def prequote_one_span(text: str, rng: random.Random) -> tuple[str, bool]:
    """Keep one quoted span as already straight-quoted ASR text.

    With two or more spans, this leaves the remaining spans unquoted in raw so
    the quote head learns to add only the missing quotation marks. With one
    span, it teaches do-no-harm on already quoted text.
    """
    matches = list(re.finditer(r"«[^«»]+»", text))
    if not matches:
        return text, False
    match = rng.choice(matches)
    replacement = '"' + match.group(0)[1:-1] + '"'
    return text[: match.start()] + replacement + text[match.end() :], True


def make_quote_target(
    language: str,
    rng: random.Random,
    seen: set[str],
    benchmark_keys: set[str],
    partial_quote_rate: float = 0.0,
) -> tuple[str, bool]:
    slots = QUOTE_SLOTS[language]
    fallback = None
    for _ in range(256):
        template = rng.choice(QUOTE_TEMPLATES[language])
        values = {}
        for key in re.findall(r"\{(\w+)\}", template):
            values[key] = rng.choice(slots[key])
        text = template.format(**values)
        text = capitalize_after_colon_quote(text)
        prequoted = False
        if partial_quote_rate > 0.0 and rng.random() < partial_quote_rate:
            text, prequoted = prequote_one_span(text, rng)
        key = schema.normalize_key(text)
        if key in benchmark_keys:
            continue
        if key not in seen:
            seen.add(key)
            return text, prequoted
        if fallback is None:
            fallback = (text, prequoted)
    if fallback is not None:
        # Templates with small slot pools are intentionally oversampled;
        # benchmark targets are still excluded above.
        return fallback
    raise RuntimeError(f"could not generate quote target for {language}")


BUCKET_WEIGHTS = (
    ("short", 0.20),
    ("medium", 0.70),
    ("long", 0.10),
)


def make_rule_punct_target(
    language: str,
    rng: random.Random,
    seen: set[str],
    benchmark_keys: set[str],
) -> str:
    templates = RULE_PUNCT_TEMPLATES[language]
    for _ in range(256):
        template = rng.choice(templates)
        text = render_template(template, language, rng)
        key = schema.normalize_key(text)
        if key in benchmark_keys or key in seen:
            continue
        seen.add(key)
        return text
    raise RuntimeError(f"could not generate unique rule-punctuation target for {language}")


def make_rule_negative_target(
    language: str,
    rng: random.Random,
    seen: set[str],
    benchmark_keys: set[str],
) -> str:
    templates = RULE_NEGATIVE_TEMPLATES[language]
    fallback = None
    for _ in range(128):
        text = rng.choice(templates)
        key = schema.normalize_key(text)
        if key in benchmark_keys:
            continue
        if key not in seen:
            seen.add(key)
            return text
        if fallback is None:
            fallback = text
    if fallback is not None:
        return fallback
    raise RuntimeError(f"could not generate rule-negative target for {language}")


def make_quote_negative_target(
    language: str,
    rng: random.Random,
    seen: set[str],
    benchmark_keys: set[str],
) -> str:
    templates = QUOTE_NEGATIVE_TEMPLATES[language]
    fallback = None
    for _ in range(256):
        template = rng.choice(templates)
        text = render_template(template, language, rng)
        key = schema.normalize_key(text)
        if key in benchmark_keys:
            continue
        if key not in seen:
            seen.add(key)
            return text
        if fallback is None:
            fallback = text
    if fallback is not None:
        # Hard negatives are intentionally oversampled; reuse is fine.
        return fallback
    raise RuntimeError(f"could not generate quote-negative target for {language}")


def render_template(template: str, language: str, rng: random.Random) -> str:
    slots = dict(bench.SLOTS[language])
    slots.update(EXTRA_SLOTS.get(language, {}))
    slots.update(RULE_SLOTS.get(language, {}))
    chosen: dict[str, str] = {}
    for key in re.findall(r"\{(\w+)\}", template):
        if key in chosen:
            continue
        pool_key = key if key in slots else key.rstrip("0123456789")
        if pool_key not in slots:
            raise KeyError(f"unknown template slot {key!r} in {template!r}")
        options = list(slots[pool_key])
        base_key = key.rstrip("0123456789")
        if base_key in chosen and base_key != key:
            options = [x for x in options if x != chosen[base_key]] or options
        if pool_key == "model_b" and "model_a" in chosen:
            options = [x for x in options if x != chosen["model_a"]] or options
        chosen[key] = rng.choice(options)
    return template.format(**chosen)


def checked_path(raw: str, must_exist: bool) -> Path:
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def weighted_choice(rng: random.Random, pairs):
    value = rng.random()
    total = 0.0
    for item, weight in pairs:
        total += weight
        if value <= total:
            return item
    return pairs[-1][0]


def make_safety_target(lang: str, rng: random.Random, seen: set[str]) -> str:
    slots = {
        "n": str(rng.randint(1, 99)),
        "issue": str(rng.randint(10, 999)),
        "day": rng.choice(["пятницы", "понедельника", "среды", "четверга"] if lang == "ru" else ["Friday", "Monday", "Wednesday", "Thursday"]),
        "port": str(rng.choice([3000, 4173, 5173, 8080, 8081, 8443, 9000, 47893])),
        "minor": str(rng.randint(2, 9)),
        "patch": str(rng.randint(1, 20)),
        "n1": str(rng.randint(100, 9999)),
        "n2": str(rng.randint(10, 1000)),
        "p": str(rng.choice([3, 5, 7, 10, 12, 15, 25])),
        "phone_a": str(rng.randint(100, 999)),
        "phone_b": str(rng.randint(10, 99)),
        "phone_c": str(rng.randint(10, 99)),
        "time": rng.choice(["обеда", "трёх часов", "шести вечера", "утра"] if lang == "ru" else ["lunch", "3 o'clock", "6 pm", "noon"]),
        "host": str(rng.randint(10, 250)),
        "name_d": rng.choice(bench.SLOTS[lang]["name_d"]) if lang == "ru" else rng.choice(bench.SLOTS["en"]["name"]),
        "name": rng.choice(bench.SLOTS["en"]["name"]),
        "flag": rng.choice(["--no-webui", "--api-key-file", "--host", "--port", "--features"]),
        "tool": rng.choice(bench.SLOTS[lang]["tool"]),
        "day2": f"{rng.randint(10, 28):02d}",
    }
    for _ in range(200):
        text = rng.choice(SAFETY_TEMPLATES[lang]).format(**slots)
        key = schema.normalize_key(text)
        if key not in seen:
            seen.add(key)
            return text
    raise RuntimeError("could not generate unique safety target")


def make_training_target(
    bank_domain: str,
    bucket: str,
    language: str,
    rng: random.Random,
    seen: set[str],
    benchmark_keys: set[str],
) -> str:
    banks = {
        "ordinary": bench.ORDINARY_TEMPLATES,
        "it": bench.IT_TEMPLATES,
        "gigaam": bench.GIGAAM_TEMPLATES,
    }
    if bucket == "long":
        templates = (
            banks[bank_domain][language]["short"]
            + banks[bank_domain][language]["medium"]
            + EXTRA_TEMPLATES[language]
        )
        for _ in range(32):
            parts = []
            words = 0
            while words < 300:
                piece = render_template(rng.choice(templates), language, rng)
                if schema.length_bucket(piece) not in ("short", "medium"):
                    continue
                parts.append(piece)
                words += schema.word_count(piece)
                if words > 600:
                    break
            text = " ".join(parts)
            key = schema.normalize_key(text)
            if key in benchmark_keys:
                continue
            if key not in seen:
                seen.add(key)
                return text
        raise RuntimeError(f"could not generate long target for {language}")
    templates = banks[bank_domain][language][bucket] + EXTRA_TEMPLATES[language]
    fallback = None
    for _ in range(128):
        text = render_template(rng.choice(templates), language, rng)
        if schema.length_bucket(text) != bucket:
            continue
        key = schema.normalize_key(text)
        if key in benchmark_keys:
            continue
        if key not in seen:
            seen.add(key)
            return text
        if fallback is None:
            fallback = text
    if fallback is not None:
        seen.add(schema.normalize_key(fallback))
        return fallback
    raise RuntimeError(f"could not generate {bank_domain}/{bucket} target for {language}")


def insert_repeat(raw: str, rng: random.Random) -> str:
    spans = schema.protected_spans(raw)
    candidates = []
    for match in re.finditer(r"\w+(?:['’\-]\w+)*", raw):
        if any(match.start() < end and match.end() > start for start, end in spans):
            continue
        if len(match.group(0)) >= 2:
            candidates.append(match)
    if not candidates:
        return raw
    match = rng.choice(candidates)
    return raw[: match.end()] + " " + match.group(0) + raw[match.end() :]


def generate_pairs(
    language: str,
    count: int,
    seed: int,
    benchmark_path: Path,
    quote_rate: float = 0.15,
    quote_negative_rate: float = 0.06,
    rule_rate: float = 0.06,
    rule_negative_rate: float = 0.02,
    partial_quote_rate: float = 0.25,
) -> list[dict]:
    benchmark_keys = {
        schema.normalize_key(row["target_text"])
        for row in schema.read_jsonl(benchmark_path)
    }
    seen = set(benchmark_keys)
    rng = random.Random(f"{seed}:{language}:text-v0")
    rows = []
    for index in range(count):
        domain = "it" if rng.random() < 0.18 else "ordinary"
        profile = weighted_choice(rng, PROFILE_WEIGHTS)
        if profile == "gigaam_dev":
            domain = "it"
        quote_case = rng.random() < quote_rate
        rule_case = (not quote_case) and rng.random() < rule_rate
        quote_negative_case = (
            (not quote_case) and (not rule_case) and rng.random() < quote_negative_rate
        )
        rule_negative_case = (
            (not quote_case)
            and (not rule_case)
            and (not quote_negative_case)
            and rng.random() < rule_negative_rate
        )
        is_safety = rng.random() < 0.12
        prequoted = False
        if quote_case:
            profile = weighted_choice(
                rng,
                (("raw_unpunctuated", 0.30), ("e2e_punctuated", 0.70)),
            )
            target, prequoted = make_quote_target(
                language, rng, seen, benchmark_keys, partial_quote_rate
            )
            if prequoted:
                profile = "e2e_punctuated"
            bucket = schema.length_bucket(target)
            is_safety = False
        elif rule_case:
            profile = weighted_choice(
                rng,
                (("raw_unpunctuated", 0.45), ("e2e_punctuated", 0.55)),
            )
            target = make_rule_punct_target(language, rng, seen, benchmark_keys)
            bucket = schema.length_bucket(target)
            is_safety = False
        elif quote_negative_case:
            profile = weighted_choice(
                rng,
                (("raw_unpunctuated", 0.45), ("e2e_punctuated", 0.55)),
            )
            target = make_quote_negative_target(language, rng, seen, benchmark_keys)
            bucket = schema.length_bucket(target)
            is_safety = False
        elif rule_negative_case:
            profile = weighted_choice(
                rng,
                (("raw_unpunctuated", 0.45), ("e2e_punctuated", 0.55)),
            )
            target = make_rule_negative_target(language, rng, seen, benchmark_keys)
            bucket = schema.length_bucket(target)
            is_safety = False
        elif is_safety:
            target = make_safety_target(language, rng, seen)
            domain = "ordinary"
            bucket = schema.length_bucket(target)
        else:
            bucket = weighted_choice(rng, BUCKET_WEIGHTS)
            target = make_training_target(
                "gigaam" if profile == "gigaam_dev" else domain,
                bucket,
                language,
                rng,
                seen,
                benchmark_keys,
            )
        if profile == "e2e_clean":
            raw = target
            slices = ["do_no_harm"] + (["safety"] if is_safety else [])
        elif profile == "raw_unpunctuated":
            raw = bench.raw_unpunctuated(target, language, rng)
            slices = ["filler"] + (["safety"] if is_safety else [])
        else:
            raw = bench.insert_fillers_e2e(target, language, rng)
            slices = ["filler"]
            if domain == "it":
                slices.append("it_code_switch")
            if profile == "gigaam_dev":
                slices.append("gigaam_dev")
            if is_safety:
                slices.append("safety")
        if quote_case:
            if profile != "e2e_clean":
                raw = strip_quote_marks(raw)
            slices.append("quotes")
            if prequoted:
                slices.append("quote_prequoted")
        if rule_case:
            slices.append("rule_punct")
        if quote_negative_case:
            slices.append("quote_negative")
        if rule_negative_case:
            slices.append("rule_negative")
        if profile != "e2e_clean" and not quote_case and rng.random() < 0.04:
            raw = insert_repeat(raw, rng)
            slices.append("repeat")
        row = schema.Example(
            id=f"syn-{language}-{index + 1:06d}",
            language=language,
            domain=domain,
            raw_text=raw,
            target_text=target,
            input_profile=profile,
            length_bucket=schema.length_bucket(target),
            slices=sorted(set(slices)),
            source="text-synthetic-v0",
            meta={},
        ).to_dict()
        rows.append(row)
    return rows

def main() -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--language", choices=["ru", "en"], default="ru")
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--seed", type=int, default=777)
    parser.add_argument("--out", required=True)
    parser.add_argument("--quote-rate", type=float, default=0.15)
    parser.add_argument("--quote-negative-rate", type=float, default=0.06)
    parser.add_argument("--rule-rate", type=float, default=0.06)
    parser.add_argument("--rule-negative-rate", type=float, default=0.02)
    parser.add_argument("--partial-quote-rate", type=float, default=0.25)
    parser.add_argument(
        "--benchmark",
        default=repo_root / "training/cleanup/data/benchmark_v1.jsonl",
    )
    args = parser.parse_args()
    benchmark_path = checked_path(args.benchmark, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    rows = generate_pairs(
        args.language,
        args.count,
        args.seed,
        benchmark_path,
        quote_rate=args.quote_rate,
        quote_negative_rate=args.quote_negative_rate,
        rule_rate=args.rule_rate,
        rule_negative_rate=args.rule_negative_rate,
        partial_quote_rate=args.partial_quote_rate,
    )
    schema.write_jsonl(out_path, rows)
    print(f"wrote {len(rows)} {args.language} pairs to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
