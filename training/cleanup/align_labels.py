#!/usr/bin/env python3
"""Stage 1: align raw ASR text to the clean target and emit atom labels.

The model works on word/opaque-protected units rather than raw punctuation:
each raw unit gets delete / punct_after / case labels from schema.py and the
decoder rebuilds cleaned text from those labels (allowed edits only).
"""
from __future__ import annotations

import argparse
import difflib
import json
import re
from collections import Counter
from pathlib import Path

import schema

WORD_RE = re.compile(r"\w+(?:['’\-]\w+)*", re.UNICODE)
VOCAL_FILLERS = {
    "эм", "э", "ээ", "э-э", "мм", "м", "um", "uh", "uhh", "erm", "ah", "oh",
}
DISCOURSE_PHRASES = (
    ("как", "бы"),
    ("you", "know"),
    ("i", "mean"),
    ("sort", "of"),
)
DISCOURSE_SINGLE = {
    "ну", "типа", "вот", "короче",
    "like", "well", "actually", "kinda",
}

# Words that only open a sentence: when one of them starts the dictation it is
# an opener and is dropped as such, not as a discourse filler.
OPENER_WORDS = {
    "ну", "вот", "короче", "значит", "смотри", "смотрите", "слушай", "слушайте",
    "так", "ладно",
}
OPENER_PHRASES = (("в", "общем"), ("так", "вот"), ("ну", "вот"))

# Function words that stay lowercase mid-sentence even if the case head
# over-predicts capitalization on unseen context.
LOWERCASE_FUNCTION_WORDS = {
    "я", "ты", "он", "она", "оно", "мы", "вы", "они",
    "меня", "тебя", "его", "её", "ее", "нас", "вас", "их",
    "мне", "тебе", "ему", "ей", "нам", "вам", "им", "мной",
    "тобой", "собой", "себя", "себе",
    "не", "ни", "и", "а", "но", "в", "во", "на", "с", "со", "к", "ко", "по",
    "из", "от", "до", "за", "у", "о", "об", "что", "как", "же", "бы", "ли",
    "то", "для", "при", "про", "через", "после", "перед", "под", "над",
    "между", "или", "если", "когда", "где", "чем", "тем", "это", "этот",
    "эта", "эти", "тот", "та", "те", "уже", "ещё", "еще", "только", "даже",
    "так", "там", "тут", "здесь", "потом", "поэтому", "потому", "зачем",
    "почему", "который", "которая", "которое", "которые",
    "один", "одна", "одно", "два", "две", "три", "четыре", "пять",
    "шесть", "семь", "восемь", "девять", "десять", "одиннадцать",
    "двенадцать", "тринадцать", "четырнадцать", "пятнадцать",
    "шестнадцать", "семнадцать", "восемнадцать", "девятнадцать",
    "двадцать", "тридцать", "сорок", "пятьдесят", "шестьдесят",
    "семьдесят", "восемьдесят", "девяносто", "сто", "тысяча",
    "значит", "наоборот", "наконец", "кстати", "например", "конечно",
    "следовательно", "впрочем", "вчера", "сегодня", "завтра", "утром",
    "вечером", "днём", "днем", "ночью", "сейчас", "спасибо", "правду",
    "напиши", "отправь", "проверь", "найди", "позвони", "перезвони",
    "скажи", "купи", "запиши", "напомни", "подготовь", "оплати",
    "забронируй", "удали", "открой", "запусти", "обнови", "сохрани",
    "поставь", "скинь", "зарезервируй", "выбери", "исправь", "добавь",
    "сравни", "объясни", "перенеси", "настрой", "сделай", "дай",
    "покажи", "презентуй", "пришли",
    "the", "a", "an", "and", "or", "but", "to", "of", "in", "on", "at",
    "for", "with", "from", "by", "as", "is", "are", "was", "were", "be",
    "not", "no", "that", "this", "these", "those", "it", "we", "you", "they",
    "i", "he", "she", "his", "her", "their", "our", "my", "your",
}

# Deterministic brand/tech surface restoration for lowercased raw input.
# Applied only to unprotected units; protected mixed-case spans already keep
# their exact bytes.
CANONICAL_SURFACE = {
    "python": "Python", "node": "Node", "rust": "Rust", "docker": "Docker",
    "linux": "Linux", "windows": "Windows", "macos": "macOS", "github": "GitHub",
    "gitlab": "GitLab", "fastapi": "FastAPI", "postgresql": "PostgreSQL",
    "redis": "Redis", "kubernetes": "Kubernetes", "terraform": "Terraform",
    "vllm": "vLLM", "gigaam": "GigaAM", "whisper": "Whisper",
    "parakeet": "Parakeet", "llama": "Llama", "qwen": "Qwen",
    "mistral": "Mistral", "ollama": "Ollama", "claude": "Claude",
    "openai": "OpenAI", "telegram": "Telegram", "whatsapp": "WhatsApp",
    "youtube": "YouTube", "iphone": "iPhone", "excel": "Excel",
    "powerpoint": "PowerPoint", "pdf": "PDF", "api": "API", "sdk": "SDK",
    "cli": "CLI", "json": "JSON", "yaml": "YAML", "sql": "SQL", "url": "URL",
    "llm": "LLM", "mcp": "MCP", "ui": "UI", "ai": "AI", "pr": "PR",
    "ci": "CI", "cd": "CD", "ооо": "ООО", "ип": "ИП", "ндс": "НДС",
}
CANONICAL_SURFACE.update({
    "москва": "Москва", "москве": "Москве", "казань": "Казань", "казани": "Казани",
    "новосибирск": "Новосибирск", "новосибирске": "Новосибирске", "сочи": "Сочи",
    "екатеринбург": "Екатеринбург", "екатеринбурге": "Екатеринбурге",
    "самара": "Самара", "самаре": "Самаре", "тула": "Тула", "туле": "Туле",
    "омск": "Омск", "омске": "Омске", "пермь": "Пермь", "перми": "Перми",
    "уфа": "Уфа", "уфе": "Уфе", "тверь": "Тверь", "твери": "Твери",
    "курск": "Курск", "курске": "Курске",
    "анна": "Анна", "анне": "Анне", "анну": "Анну", "анной": "Анной", "анны": "Анны",
    "иван": "Иван", "ивану": "Ивану", "ивана": "Ивана", "иваном": "Иваном",
    "мария": "Мария", "марии": "Марии", "марию": "Марию", "марией": "Марией",
    "алексей": "Алексей", "алексею": "Алексею", "алексея": "Алексея", "алексеем": "Алексеем",
    "ольга": "Ольга", "ольге": "Ольге", "ольгу": "Ольгу", "ольгой": "Ольгой",
    "маргарита": "Маргарита",
    "сергей": "Сергей", "сергею": "Сергею", "сергея": "Сергея", "сергеем": "Сергеем",
    "екатерина": "Екатерина", "екатерине": "Екатерине", "екатерину": "Екатерину", "екатериной": "Екатериной",
    "павел": "Павел", "павлу": "Павлу", "павла": "Павла", "павлом": "Павлом",
    "дмитрий": "Дмитрий", "дмитрию": "Дмитрию", "дмитрия": "Дмитрия", "дмитрием": "Дмитрием",
    "наталья": "Наталья", "наталье": "Наталье", "наталью": "Наталью", "натальей": "Натальей",
    "елена": "Елена", "елене": "Елене", "елену": "Елену", "еленой": "Еленой",
    "виктор": "Виктор", "виктору": "Виктору", "виктора": "Виктора", "виктором": "Виктором",
    "ирина": "Ирина", "ирине": "Ирине", "ирину": "Ирину", "ириной": "Ириной",
})
# Russian name forms used as capitalized proper nouns; keep their case when
# raw ASR capitalization follows a colon/dash.
PROPER_CASE_WORDS = {
    "анна", "анне", "анну", "анной", "анны",
    "иван", "ивану", "ивана", "иваном",
    "мария", "марии", "марию", "марией",
    "сергей", "сергею", "сергея", "сергеем",
    "ольга", "ольге", "ольгу", "ольгой",
    "дмитрий", "дмитрию", "дмитрия", "дмитрием",
    "екатерина", "екатерине", "екатерину", "екатериной",
    "павел", "павлу", "павла", "павлом",
    "алексей", "алексею", "алексея", "алексеем",
    "наталья", "наталье", "наталью", "натальей", "дон", "маргарита",
    "иван сергеевич", "иван петрович", "павел андреевич",
    "сергей владимирович", "алексей николаевич", "дмитрий александрович",
    "анна сергеевна", "мария ивановна", "ольга николаевна",
    "екатерина павловна",
}
REPAIR_MARKERS = {
    "вернее", "точнее", "то", "есть", "нет",
    "actually", "rather", "no", "sorry", "mean",
}
PUNCT_CHARS = {
    ".": ".", "?": "?", "!": "!", ":": ":", ";": ";", ",": ",",
    "—": "—", "–": "—", "-": "—", "\n": "\n",
}
IGNORED_GAP_CHARS = set(" \t\r\n«»\"'()[]{}“”‘’")
CLAUSE_COMMA_NEXT = {
    "а", "но", "что", "чтобы", "если", "когда", "пожалуйста", "однако",
    "поэтому", "потому", "хотя", "который", "которая", "которое", "которые",
    "где", "куда", "причём", "причем",
}
INTRO_COMMA_WORDS = {
    "во-первых", "во-вторых", "в-третьих", "в-четвёртых", "в-четвертых", "в-пятых",
    "наконец", "например", "конечно", "кстати", "впрочем", "значит",
    "следовательно", "наоборот", "пожалуйста", "сожалению",
}
# Intro words that are unambiguously followed by a comma on unpunctuated
# dictation. Ambiguous words ("наконец", "значит", "наоборот") are left to
# the model: they can be sentence members without a comma.
INTRO_ALWAYS_COMMA_WORDS = {
    "во-первых", "во-вторых", "в-третьих", "в-четвёртых", "в-четвертых", "в-пятых",
    "например", "конечно", "кстати", "впрочем", "следовательно",
}
SENTENCE_PERIOD_NEXT = {
    "купи", "проверь", "отправь", "напиши", "найди", "позвони", "скажи",
    "подготовь", "оплати", "забронируй", "зарезервируй", "удали", "открой",
    "запусти", "обнови", "сохрани", "поставь", "скинь", "выбери", "исправь",
    "добавь", "сравни", "объясни", "перенеси", "настрой", "сделай", "дай",
    "покажи", "напомни", "помни", "передай", "запиши", "принеси", "список",
    "важно", "тихий",
    "война", "анна", "мастер", "однажды", "много", "поздним", "поздней",
}
COLON_CUE_WORDS = {"дел", "важно", "помни", "цитату"}
SEMICOLON_NEXT_WORDS = {"потом"}
DASH_CUE_WORDS = {"дон", "каренина", "товарища", "мир", "маргарита", "ночь"}
SPEECH_VERBS = {"сказал", "сказала", "сказали", "спросил", "спросила", "ответил", "ответила", "произнёс", "произнес", "добавил", "добавила", "воскликнул", "воскликнула", "заметил", "заметила", "подумал", "подумала", "говорит", "говорят", "гласит", "сказано", "передай", "скажи", "напиши", "прочитай", "спроси", "ответь", "повтори", "крикни", "прошепчи"}
COMPANY_CUE_WORDS = {"компания", "компании", "компанию", "компанией", "фирма", "фирмы", "фирму", "фирмой"}
COMPANY_ACTION_VERBS = {
    "открыла", "открыл", "открыли", "представила", "представил", "представили",
    "запустила", "запустил", "запустили", "подписала", "подписал", "подписали",
    "арендовала", "арендовал", "арендовали", "купила", "купил", "купили",
    "создала", "создал", "создали", "основала", "основал", "основали",
    "выпустила", "выпустил", "выпустили", "переехала", "переехал", "переехали",
    "получила", "получил", "получили", "объявила", "объявил", "объявили",
    "сообщила", "сообщил", "сообщили", "начала", "начал", "начали",
    "стала", "стал", "стали", "вышла", "вышел", "вышли", "заключила", "заключил",
    "выиграла", "выиграл", "показала", "показал", "заняла", "занял", "вошла", "вошел",
    "вернулась", "вернулся", "разработала", "разработал", "внедрила", "внедрил",
    "строит", "строят", "планирует", "планируют", "заявила", "заявил",
}
PASSWORD_CUES = {"пароль", "пароля"}
PASSWORD_CONNECTORS = {"от", "для", "wi-fi", "вай-фай", "вайфай", "входа", "кодовое", "слово", "код", "доступа"}
PASSWORD_STOP_WORDS = {"телефон", "потом", "пожалуйста", "если", "а", "но", "и"}
DASH_VERB_BEFORE_THIS = {
    "сделал", "сделала", "сделали", "сказал", "сказала", "сказали",
    "спросил", "спросила", "спросили", "ответил", "ответила", "ответили",
    "увидел", "увидела", "увидели", "услышал", "услышала", "услышали",
    "понял", "поняла", "поняли", "решил", "решила", "решили", "заметил",
    "заметила", "заметили", "подумал", "подумала", "подумали", "написал",
    "написала", "написали", "прочитал", "прочитала", "прочитали",
}
TITLE_FALLBACK_CUES = {
    "книга", "книге", "книгу", "роман", "романе", "романа", "фильм",
    "фильма", "фильме", "статья", "статье", "статью", "журнал", "журнале",
    "журнала", "произведение", "повесть", "повести", "рассказ", "рассказе",
    "сериал", "сериале", "альбом", "альбоме", "песня", "песне", "спектакль",
    "спектакле", "опера", "опере", "проект", "проекта", "проекте",
}
TITLE_CONNECTORS = {
    "и", "в", "во", "на", "из", "с", "со", "к", "ко", "о", "об", "от", "до",
    "для", "под", "над", "при", "без", "не", "а", "но", "или", "что", "как",
    "чем", "по", "за", "у", "про", "между", "через", "после", "перед",
    "вокруг", "около", "против", "ради", "сквозь",
}
TITLE_STOP_WORDS = COMPANY_ACTION_VERBS | {
    "есть", "был", "была", "было", "были", "будет", "будут", "находится",
    "рассказывается", "говорится", "пишется", "написано", "можно", "нужно",
    "который", "которая", "которое", "которые", "чтобы", "если", "когда",
    "где", "куда", "почему",
}
NUMBER_WORD_TOKENS = {
    "ноль", "один", "одна", "одно", "два", "две", "три", "четыре", "пять",
    "шесть", "семь", "восемь", "девять", "десять", "одиннадцать", "двенадцать",
    "тринадцать", "четырнадцать", "пятнадцать", "шестнадцать", "семнадцать",
    "восемнадцать", "девятнадцать", "двадцать", "тридцать", "сорок",
    "пятьдесят", "шестьдесят", "семьдесят", "восемьдесят", "девяносто",
    "сто", "двести", "триста", "четыреста", "пятьсот", "шестьсот", "семьсот",
    "восемьсот", "девятьсот", "тысяча", "тысячи", "тысяч",
}
WIFI_QUOTE_PREV = {"wi-fi", "wifi", "вайфай", "вай-фай"}
# Cues that introduce a quoted title/name directly, without punctuation
# before the opening quote ("файл «...»", "компания «...»"). "цитату" is not
# here: "Прочитай цитату: «...»" keeps its colon.
QUOTE_INTRO_CUES = {
    "компания", "компании", "компанию", "проект", "файл", "файла", "файлу",
    "книга", "книге", "книгу", "фильм", "фильма", "фильме", "статья", "статье",
    "статью", "журнал", "журнале", "журнала", "слово", "слова", "словом",
    "текст", "текста", "текстом", "названием", "документ",
    "документа", "документом",
}
# Cues after which the first word inside a quoted title/name is capitalized.
# "слово «интернет»" stays lowercase; it is only a quote-intro cue.
QUOTE_TITLE_CUES = (QUOTE_INTRO_CUES - {"слово", "слова", "словом"}) | {
    "проекта",
}
# Cues that make a single-word quote legitimate ("слово «интернет»",
# "компания «Ромашка»", "пароль ... «роза»"). Single-word quotes without a
# cue or a colon are almost always quote-head false positives.
QUOTE_SINGLE_WORD_CUES = QUOTE_TITLE_CUES | {
    "слово", "слова", "словом", "входа", "пароль",
}
# Prepositions/conjunctions that cannot directly follow a colon unless the
# colon is licensed by an explicit cue word.
COLON_BAD_NEXT = {
    "с", "со", "на", "в", "во", "к", "ко", "по", "из", "от", "до", "за", "у",
    "о", "об", "для", "при", "про", "через", "после", "перед", "под", "над",
    "между", "и", "а", "но", "или",
}
SUBORDINATE_COMMA_NEXT = {
    "что", "чтобы", "как", "если", "когда", "где", "куда", "почему", "зачем",
    "который", "которая", "которое", "которые", "хотя", "потому", "поэтому",
    "причем", "причём",
}
# Objects that turn "сказал ..." into ordinary speech rather than direct speech.
NON_DIRECT_OBJECTS = {"правду", "спасибо", "несколько"}
# Trailing words that usually belong outside a quoted title/name span.
TRIM_TRAILING_QUOTE_WORDS = COLON_BAD_NEXT | {
    "вчера", "сегодня", "завтра", "утром", "вечером", "днём", "днем", "ночью", "сейчас",
}
DATIVE_NAMES = {
    "анне", "ивану", "марии", "алексею", "ольге", "сергею", "екатерине",
    "павлу", "дмитрию", "наталье", "елене", "виктору", "ирине",
}
TRIM_QUOTE_TAIL_CONJUNCTIONS = {"и", "а", "но"}
TRIM_QUOTE_CONTINUATION_VERBS = {
    "улыбнулся", "улыбнулась", "вышла", "вышел", "повесил", "кивнул",
    "пожал", "добавил", "заметил", "ответил", "сказал",
}
TRIM_TITLE_TAIL_VERBS = {
    "арендовала", "арендовал", "открыла", "открыл", "запустила", "запустил",
    "представила", "представил", "подписала", "подписал", "переехала", "переехал",
    "купила", "купил", "создала", "создал", "основала", "основал", "выпустила",
    "выпустил", "начала", "начал", "стала", "стал", "была", "был", "есть",
}
TRIM_TITLE_TAIL_PHRASES = {
    ("в", "каталоге"), ("в", "библиотеке"), ("в", "списке"),
}
# Fixed comma placement inside well-known Russian proverbs/phrases.
COMMA_PHRASE_RULES: list[tuple[tuple[str, ...], int]] = [
    (("тише", "едешь", "дальше", "будешь"), 1),
    (("лучше", "один", "раз", "увидеть", "чем", "сто", "раз", "услышать"), 3),
    (("семь", "раз", "отмерь", "один", "раз", "отрежь"), 2),
    (("все", "хорошо", "что", "хорошо", "кончается"), 1),
    (("доверяй", "но", "проверяй"), 0),
    (("делу", "время", "потехе", "час"), 1),
    (("кончил", "дело", "гуляй", "смело"), 1),
    (("сделал", "дело", "гуляй", "смело"), 1),
    (("не", "спеши", "языком", "торопись", "делом"), 2),
    (("слово", "не", "воробей", "вылетит", "не", "поймаешь"), 2),
    (("любишь", "кататься", "люби", "и", "саночки", "возить"), 1),
    (("что", "посеешь", "то", "и", "пожнешь"), 1),
    (("как", "аукнется", "так", "и", "откликнется"), 1),
    (("не", "имей", "сто", "рублей", "а", "имей", "сто", "друзей"), 3),
    (("в", "гостях", "хорошо", "а", "дома", "лучше"), 2),
    (("не", "все", "то", "золото", "что", "блестит"), 3),
    (("утро", "вечера", "мудренее"), -1),
    (("повторение", "мать", "учения"), -1),
]
COMPOUND_NUMBER_WORDS = {
    "один", "одна", "одно", "одной", "одном", "одного",
    "два", "две", "двух", "двум", "двумя",
    "три", "трёх", "трех", "трём", "трем", "тремя",
    "четыре", "четырёх", "четырех", "четырём", "четырем", "четырьмя",
    "пять", "пяти", "пятью", "шесть", "шести", "шестью",
    "семь", "семи", "семью", "восемь", "восьми", "восемью",
    "девять", "девяти", "девятью", "десять", "десяти", "десятью",
    "одиннадцать", "одиннадцати", "двенадцать", "двенадцати",
    "тринадцать", "тринадцати", "четырнадцать", "четырнадцати",
    "пятнадцать", "пятнадцати", "шестнадцать", "шестнадцати",
    "семнадцать", "семнадцати", "восемнадцать", "восемнадцати",
    "девятнадцать", "девятнадцати", "двадцать", "двадцати",
    "тридцать", "тридцати", "сорок", "сорока", "пятьдесят",
    "пятидесяти", "шестьдесят", "шестидесяти", "семьдесят",
    "семидесяти", "восемьдесят", "восьмидесяти", "девяносто",
    "девяноста", "сто", "ста", "двести", "двухсот", "триста",
    "трёхсот", "трехсот", "четыреста", "четырёхсот", "четырехсот",
    "пятьсот", "пятисот", "шестьсот", "шестисот", "семьсот",
    "семисот", "восемьсот", "восьмисот", "девятьсот", "девятисот",
    "тысяча", "тысячи", "тысяч", "тысяче", "тысячу", "тысячах",
    "тысячей", "миллион", "миллиона", "миллионов", "миллионе",
    "миллиард", "миллиарда", "миллиардов",
    "первом", "первый", "втором", "второй", "третьем", "третий",
    "четвёртом", "четвертом", "четвёртый", "четвертый",
    "пятом", "пятый", "шестом", "шестой", "седьмом", "седьмой",
    "восьмом", "восьмой", "девятом", "девятый", "десятом", "десятый",
    "двадцатом", "двадцатый", "двадцать", "тридцатом", "тридцатый",
}


def checked_path(raw: str, must_exist: bool) -> Path:
    """Resolve a CLI path while refusing parent-directory traversal."""
    candidate = Path(raw).expanduser()
    if ".." in candidate.parts:
        raise SystemExit("parent-directory traversal is not allowed")
    resolved = candidate.resolve()
    if must_exist and not resolved.is_file():
        raise SystemExit(f"input file not found: {resolved}")
    return resolved


def normalize_unit(text: str) -> str:
    return text.lower().replace("ё", "е")


def extract_units(text: str) -> list[dict]:
    """Return word and protected-span units in reading order (no punctuation)."""
    spans = schema.protected_spans(text)
    units: list[dict] = []

    def add_plain(chunk: str, offset: int) -> None:
        for match in WORD_RE.finditer(chunk):
            units.append(
                {
                    "text": match.group(0),
                    "start": offset + match.start(),
                    "end": offset + match.end(),
                    "protected": False,
                }
            )

    cursor = 0
    for start, end in spans:
        if start < cursor:
            continue
        add_plain(text[cursor:start], cursor)
        if end > start:
            units.append(
                {"text": text[start:end], "start": start, "end": end, "protected": True}
            )
        cursor = end
    add_plain(text[cursor:], cursor)
    return units


def _gap_punct(text: str, start: int, end: int) -> str:
    gap = text[start:end]
    for ch in gap:
        if ch in IGNORED_GAP_CHARS:
            continue
        if ch in PUNCT_CHARS:
            return PUNCT_CHARS[ch]
        if not ch.isspace():
            # Unknown punctuation (quote-like or symbol): keep scanning.
            continue
    return "none"


def _gap_line(text: str, start: int, end: int) -> str:
    gap = text[start:end]
    if "•" in gap:
        return "bullet"
    if "\n" in gap:
        return "newline"
    return "none"


def target_punctuation(target_text: str, target_units: list[dict]) -> list[str]:
    punct = []
    for index, unit in enumerate(target_units):
        next_start = (
            target_units[index + 1]["start"]
            if index + 1 < len(target_units)
            else len(target_text)
        )
        punct.append(_gap_punct(target_text, unit["end"], next_start))
    return punct


def case_label(raw: str, target: str) -> str:
    if target == raw:
        return "keep"
    if target == raw.lower():
        return "lower"
    if target == raw.upper() and raw != raw.lower():
        return "upper"
    if target == raw.capitalize():
        return "capitalize"
    if target.lower() == raw.lower():
        return "keep" if target[0].islower() == raw[0].islower() else "capitalize"
    return "keep"


def _filler_class_map(raw_units: list[dict]) -> dict[int, str]:
    """Classify known filler tokens/phrases in raw units."""
    norms = [normalize_unit(unit["text"]) for unit in raw_units]
    labels: dict[int, str] = {}
    index = 0
    while index < len(norms):
        matched_phrase = False
        for phrase in DISCOURSE_PHRASES:
            length = len(phrase)
            if tuple(norms[index : index + length]) == phrase:
                for offset in range(length):
                    labels[index + offset] = "FILLER_DISCOURSE"
                index += length
                matched_phrase = True
                break
        if matched_phrase:
            continue
        token = norms[index]
        if token in VOCAL_FILLERS:
            labels[index] = "FILLER_VOCAL"
        elif token in DISCOURSE_SINGLE:
            labels[index] = "FILLER_DISCOURSE"
        index += 1
    return labels


def _delete_fallback(raw_units: list[dict], index: int, run_start: int) -> str:
    norm = normalize_unit(raw_units[index]["text"])
    if index > 0 and normalize_unit(raw_units[index - 1]["text"]) == norm:
        return "REPEAT"
    if any(normalize_unit(raw_units[j]["text"]) in REPAIR_MARKERS for j in range(run_start, index)):
        return "B-REPAIR" if index == run_start else "I-REPAIR"
    return "B-REPAIR" if index == run_start else "I-REPAIR"


def _paired_quotes(text: str) -> list[tuple[int, int, str, str]]:
    """Return paired quote character positions outside protected spans."""
    spans = schema.protected_spans(text)

    def protected(position: int) -> bool:
        return any(start <= position < end for start, end in spans)

    pairs: list[tuple[int, int, str, str]] = []
    stack: list[tuple[int, str]] = []
    for position, char in enumerate(text):
        if protected(position):
            continue
        if char == '"':
            if stack and stack[-1][1] == '"':
                open_pos, open_char = stack.pop()
                pairs.append((open_pos, position, open_char, char))
            else:
                stack.append((position, char))
        elif char in ("«", "„", "“"):
            stack.append((position, char))
        elif char in ("»", "”"):
            expected = "«" if char == "»" else "“"
            for depth in range(len(stack) - 1, -1, -1):
                if stack[depth][1] == expected or (
                    char == "”" and stack[depth][1] == "„"
                ):
                    open_pos, open_char = stack.pop(depth)
                    pairs.append((open_pos, position, open_char, char))
                    break
    return pairs


def _units_inside(units: list[dict], open_pos: int, close_pos: int) -> list[int]:
    return [
        index
        for index, unit in enumerate(units)
        if open_pos < unit["start"] and unit["end"] <= close_pos
    ]


def _apply_quote_labels(
    raw_text: str,
    target_text: str,
    raw_units: list[dict],
    target_units: list[dict],
    target_to_raw: dict[int, int],
    labels: list[dict],
) -> None:
    """Attach quote-open/quote-close labels for quotes absent from raw text.

    Raw wrappers that already exist are preserved by the decoder, so we skip
    target quotes whose mapped span is already wrapped in raw text.
    """
    raw_pairs = _paired_quotes(raw_text)
    raw_ranges = []
    for open_pos, close_pos, _open_char, _close_char in raw_pairs:
        inside = _units_inside(raw_units, open_pos, close_pos)
        if inside:
            raw_ranges.append((inside[0], inside[-1]))
    for open_pos, close_pos, _open_char, _close_char in _paired_quotes(target_text):
        inside = _units_inside(target_units, open_pos, close_pos)
        if not inside:
            continue
        target_span = range(inside[0], inside[-1] + 1)
        mapped = [target_to_raw.get(index) for index in target_span]
        if any(index is None for index in mapped):
            continue
        raw_first, raw_last = mapped[0], mapped[-1]
        if any(
            first <= raw_first and raw_last <= last for first, last in raw_ranges
        ):
            continue
        started = False
        for raw_index in mapped:
            if raw_index is None or labels[raw_index].get("delete") != "KEEP":
                continue
            labels[raw_index]["quote"] = "B-QUOTE" if not started else "I-QUOTE"
            started = True


def align_pair(raw_text: str, target_text: str) -> list[dict]:
    """Return one label row per raw unit (delete, punct_after, case)."""
    raw_units = extract_units(raw_text)
    target_units = extract_units(target_text)
    target_punct = target_punctuation(target_text, target_units)
    labels = [
        {
            "delete": "KEEP",
            "punct_after": "none",
            "case": "keep",
            "quote": "O",
            "line": "none",
        }
        for _ in raw_units
    ]
    target_to_raw: dict[int, int] = {}
    filler_map = _filler_class_map(raw_units)

    raw_norm = [
        unit["text"] if unit["protected"] else normalize_unit(unit["text"])
        for unit in raw_units
    ]
    target_norm = [
        unit["text"] if unit["protected"] else normalize_unit(unit["text"])
        for unit in target_units
    ]
    matcher = difflib.SequenceMatcher(None, raw_norm, target_norm, autojunk=False)
    for tag, i1, i2, j1, j2 in matcher.get_opcodes():
        if tag == "equal":
            for offset in range(i2 - i1):
                ri = i1 + offset
                tj = j1 + offset
                raw_unit = raw_units[ri]
                target_unit = target_units[tj]
                target_to_raw[tj] = ri
                labels[ri] = {
                    "delete": "KEEP",
                    "punct_after": target_punct[tj],
                    "case": (
                        "keep"
                        if raw_unit["protected"] or target_unit["protected"]
                        else case_label(raw_unit["text"], target_unit["text"])
                    ),
                    "quote": "O",
                    "line": _gap_line(
                        target_text,
                        target_units[tj - 1]["end"] if tj > 0 else 0,
                        target_unit["start"],
                    ),
                }
        elif tag == "delete":
            for ri in range(i1, i2):
                if raw_units[ri]["protected"]:
                    labels[ri]["delete"] = "KEEP"
                    continue
                labels[ri] = {
                    "delete": filler_map.get(ri, _delete_fallback(raw_units, ri, i1)),
                    "punct_after": "none",
                    "case": "keep",
                }
        elif tag == "replace":
            # Keep raw words on real ASR substitutions; known fillers in the
            # block are still marked for deletion.
            for ri in range(i1, i2):
                if ri in filler_map and not raw_units[ri]["protected"]:
                    labels[ri] = {
                        "delete": filler_map[ri],
                        "punct_after": "none",
                        "case": "keep",
                    }
    # Adjacent repeated words: prefer keeping the first occurrence and label
    # later duplicates REPEAT. SequenceMatcher often aligns the last occurrence
    # to the following context, which otherwise leaves ambiguous repair labels.
    for index in range(len(raw_units)):
        if labels[index]["delete"] != "KEEP":
            continue
        start = index
        while (
            start > 0
            and labels[start - 1]["delete"] != "KEEP"
            and raw_norm[start - 1] == raw_norm[index]
        ):
            start -= 1
        if start == index:
            continue
        keep_punct = labels[index]["punct_after"]
        keep_case = labels[index]["case"]
        labels[start] = {
            "delete": "KEEP",
            "punct_after": keep_punct,
            "case": keep_case,
        }
        for duplicate in range(start + 1, index + 1):
            labels[duplicate] = {
                "delete": "REPEAT",
                "punct_after": "none",
                "case": "keep",
            }
    # A deleted token matching the last kept word is an adjacent repeat once
    # intervening fillers are removed.
    last_kept_norm: str | None = None
    for index, label in enumerate(labels):
        if label["delete"] == "KEEP":
            last_kept_norm = raw_norm[index]
        elif last_kept_norm is not None and raw_norm[index] == last_kept_norm:
            labels[index] = {
                "delete": "REPEAT",
                "punct_after": "none",
                "case": "keep",
                "quote": "O",
            }
    for label in labels:
        label.setdefault("quote", "O")
        label.setdefault("line", "none")
    # A sentence opener is its own class: a leading "ну", "смотри" or "в общем"
    # is dropped as an opener, not as a discourse filler.
    leading = 0
    while leading < len(raw_units) and labels[leading]["delete"] != "KEEP":
        leading += 1
    leading_norms = [normalize_unit(unit["text"]) for unit in raw_units[:leading]]
    for index, norm in enumerate(leading_norms):
        if norm in OPENER_WORDS:
            labels[index]["delete"] = "OPENER"
    for phrase in OPENER_PHRASES:
        size = len(phrase)
        for start in range(0, max(0, leading - size + 1)):
            if tuple(leading_norms[start : start + size]) == phrase:
                for offset in range(size):
                    labels[start + offset]["delete"] = "OPENER"
    _apply_quote_labels(
        raw_text, target_text, raw_units, target_units, target_to_raw, labels
    )
    return labels


def render_punctuation(label: str) -> str:
    if label == "none":
        return ""
    if label == "—":
        return " —"
    if label == "\n":
        return "\n"
    return label


def _is_numeric_like(text: str) -> bool:
    return any(ch.isdigit() for ch in text) and all(
        ch.isdigit() or ch in "+-().,:/\u00a0 \t" for ch in text
    )


def _raw_is_punctuated(raw_text: str, spans: list[tuple[int, int]]) -> bool:
    for index, ch in enumerate(raw_text):
        if any(start <= index < end for start, end in spans):
            continue
        if ch.isalpha() and ch.isupper():
            return True
        if ch in ".,!?;:—–":
            if ch == "." and not raw_text[index + 1 :].strip():
                # A lone trailing period (e.g. after a raw-unpunctuated URL
                # with a sentence dot) is not evidence of an E2E profile.
                continue
            return True
    return False


def _quote_wrappers(
    raw_text: str,
    spans: list[tuple[int, int]],
    units: list[dict],
    kept: list[bool],
) -> tuple[dict[int, str], dict[int, str]]:
    """Preserve paired quotation marks around kept words.

    The decoder only emits word units and sentence punctuation; quotation
    marks live between units, so they would otherwise be dropped from the
    cleaned text. Pair them in raw text and attach the opening mark to the
    first kept unit and the closing mark to the last kept unit in the span.
    """
    pairs: list[tuple[int, int, str, str]] = []
    stack: list[tuple[int, str]] = []

    def is_protected(position: int) -> bool:
        return any(start <= position < end for start, end in spans)

    for position, char in enumerate(raw_text):
        if is_protected(position):
            continue
        if char == '"':
            if stack and stack[-1][1] == '"':
                open_pos, open_char = stack.pop()
                pairs.append((open_pos, position, open_char, char))
            else:
                stack.append((position, char))
        elif char in ("«", "„", "“"):
            stack.append((position, char))
        elif char in ("»", "”"):
            expected_open = "«" if char == "»" else "“"
            for depth in range(len(stack) - 1, -1, -1):
                if stack[depth][1] == expected_open or (
                    char == "”" and stack[depth][1] == "„"
                ):
                    open_pos, open_char = stack.pop(depth)
                    pairs.append((open_pos, position, open_char, char))
                    break

    open_by: dict[int, list[tuple[int, str]]] = {}
    close_by: dict[int, list[tuple[int, str]]] = {}
    for open_pos, close_pos, open_char, close_char in pairs:
        inside = [
            i
            for i, unit in enumerate(units)
            if kept[i] and open_pos < unit["start"] and unit["end"] <= close_pos
        ]
        if not inside:
            continue
        open_by.setdefault(inside[0], []).append((open_pos, open_char))
        close_by.setdefault(inside[-1], []).append((close_pos, close_char))
    opens = {
        i: "".join(char for _, char in sorted(items)) for i, items in open_by.items()
    }
    closes = {
        i: "".join(char for _, char in sorted(items)) for i, items in close_by.items()
    }
    return opens, closes


def cleanup_from_labels(raw_text: str, labels: list[dict]) -> str:
    units = extract_units(raw_text)
    if len(units) != len(labels):
        raise ValueError("unit/label count mismatch")
    allowed_fillers = _filler_class_map(units)
    raw_spans = schema.protected_spans(raw_text)
    raw_is_punctuated = _raw_is_punctuated(raw_text, raw_spans)
    repair_allowed: set[int] = set()
    block_index = 0
    while block_index < len(units):
        if labels[block_index]["delete"] == "KEEP":
            block_index += 1
            continue
        block_start = block_index
        while block_index < len(units) and labels[block_index]["delete"] != "KEEP":
            block_index += 1
        block = range(block_start, block_index)
        has_repair_label = any(
            labels[j]["delete"] in ("B-REPAIR", "I-REPAIR") for j in block
        )
        has_marker = any(
            normalize_unit(units[j]["text"]) in REPAIR_MARKERS for j in block
        )
        if has_repair_label and has_marker:
            last_marker = max(
                j
                for j in block
                if normalize_unit(units[j]["text"]) in REPAIR_MARKERS
            )
            deletable = list(range(block_start, last_marker + 1))
            content = [
                j
                for j in deletable
                if j not in allowed_fillers
                and normalize_unit(units[j]["text"]) not in REPAIR_MARKERS
            ]
            next_norms = [
                normalize_unit(units[j]["text"])
                for j in range(block_index, min(len(units), block_index + 8))
            ]
            repeated_after = False
            for j in content:
                token = normalize_unit(units[j]["text"])
                if token in next_norms:
                    repeated_after = True
                    break
                parts = token.split("-")
                if len(parts) > 1 and len(set(parts)) == 1 and any(
                    part in next_norms for part in parts
                ):
                    repeated_after = True
                    break
            # A restart corrects a false start: the corrected phrase after
            # the marker normally repeats at least one deleted content word.
            # Short corrections ("отправь ему, нет, ей") replace the whole
            # phrase without repeating a word, so a block of three units or
            # fewer is allowed while something still follows the marker.
            # A colon before the marker is reported speech ("там написано:
            # нет, у меня по-другому"), where "нет" is a real word.
            colon_before_marker = False
            previous = [j for j in deletable if j != last_marker]
            if previous:
                j = previous[-1]
                gap = raw_text[units[j]["end"] : units[last_marker]["start"]]
                colon_before_marker = ":" in gap
            short_repair = (
                len(deletable) <= 3
                and block_index < len(units)
                and not colon_before_marker
            )
            if not content or repeated_after or short_repair:
                # Never delete meaningful words after the repair marker; a
                # restart corrects the false start, it does not drop the suffix.
                repair_allowed.update(deletable)
    kept = [False] * len(units)
    previous_kept: str | None = None
    sentence_open = True
    for index, (unit, label) in enumerate(zip(units, labels)):
        delete = label["delete"]
        if delete != "KEEP" and not unit["protected"]:
            normalized = normalize_unit(unit["text"])
            # Hyphenated words repeat on purpose in speech ("так-то, так-то"):
            # the model's repeat label does not collapse them.
            allowed_repeat = (
                delete == "REPEAT"
                and previous_kept == normalized
                and "-" not in unit["text"]
            )
            allowed_filler = (
                delete in ("FILLER_VOCAL", "FILLER_DISCOURSE")
                and index in allowed_fillers
            )
            allowed_repair = (
                delete in ("B-REPAIR", "I-REPAIR") and index in repair_allowed
            )
            # An opener is dropped only where a sentence can start.
            allowed_opener = delete == "OPENER" and sentence_open
            # Decoder safety veto: only delete recognized fillers, an exact
            # adjacent repeat, or a repair block that contains a repair marker
            # ("нет", "точнее", "вернее"). This keeps the model from dropping
            # valid words on unseen context.
            if not (
                allowed_repeat
                or allowed_filler
                or allowed_repair
                or allowed_opener
            ):
                delete = "KEEP"
        if delete != "KEEP" and not unit["protected"]:
            continue
        kept[index] = True
        previous_kept = normalize_unit(unit["text"])
        sentence_open = label["punct_after"] in (".", "!", "?", "\n", "•")
    # A short repair can repeat the subject ("я хотел, вернее, я планировал");
    # deleting the false start then leaves "я я", so a word that starts a kept
    # run and repeats the last kept word before the gap is dropped as well.
    index = 1
    while index < len(units):
        if kept[index] and not kept[index - 1]:
            previous = next(
                (
                    normalize_unit(units[j]["text"])
                    for j in range(index - 1, -1, -1)
                    if kept[j]
                ),
                None,
            )
            if previous is not None and previous == normalize_unit(units[index]["text"]):
                kept[index] = False
        index += 1
    # A text where every unit is marked for deletion is a model failure, not
    # an edit: keep the words the speaker said.
    if not any(kept):
        kept = [True] * len(units)
    quote_opens, quote_closes = _quote_wrappers(raw_text, raw_spans, units, kept)
    predicted_opens: set[int] = set()
    predicted_closes: set[int] = set()
    in_quote = False
    last_kept_index: int | None = None
    for scan_index, scan_kept in enumerate(kept):
        if not scan_kept:
            continue
        tag = labels[scan_index].get("quote", "O")
        if tag == "B-QUOTE":
            if in_quote and last_kept_index is not None:
                predicted_closes.add(last_kept_index)
            predicted_opens.add(scan_index)
            in_quote = True
        elif tag == "I-QUOTE":
            if not in_quote:
                predicted_opens.add(scan_index)
                in_quote = True
        elif in_quote and last_kept_index is not None:
            predicted_closes.add(last_kept_index)
            in_quote = False
        last_kept_index = scan_index
    if in_quote and last_kept_index is not None:
        predicted_closes.add(last_kept_index)
    kept_indices = [i for i, value in enumerate(kept) if value]
    kept_position = {idx: pos for pos, idx in enumerate(kept_indices)}
    kept_norms = [normalize_unit(units[idx]["text"]) for idx in kept_indices]
    previous_kept_index: dict[int, int | None] = {}
    previous_idx: int | None = None
    for idx in kept_indices:
        previous_kept_index[idx] = previous_idx
        previous_idx = idx
    spans: list[tuple[int, int]] = []
    span_start: int | None = None
    span_last: int | None = None
    for idx in kept_indices:
        if idx in predicted_opens:
            if span_start is not None and span_last is not None:
                spans.append((span_start, span_last))
            span_start = idx
            span_last = idx
        elif span_start is not None:
            span_last = idx
        if idx in predicted_closes and span_start is not None and span_last is not None:
            spans.append((span_start, span_last))
            span_start = None
            span_last = None
    if span_start is not None and span_last is not None:
        spans.append((span_start, span_last))
    # Deterministic single-word quote fallback after "Компания X <verb>":
    # the tiny quote head overfits to training names, so a capitalized
    # single-word name followed by an action verb is quoted regardless of
    # whether the word appeared in training.
    covered = set()
    for covered_start, covered_last in spans:
        covered.update(
            kept_indices[
                kept_position[covered_start] : kept_position[covered_last] + 1
            ]
        )
    for pos in range(len(kept_indices) - 2):
        cue_idx = kept_indices[pos]
        cand_idx = kept_indices[pos + 1]
        next_idx = kept_indices[pos + 2]
        if kept_norms[pos] not in COMPANY_CUE_WORDS:
            continue
        cand_text = units[cand_idx]["text"]
        if not cand_text or not cand_text[0].isupper():
            continue
        if kept_norms[pos + 2] not in COMPANY_ACTION_VERBS:
            continue
        if cand_idx in covered:
            continue
        gap = raw_text[units[cue_idx]["end"] : units[cand_idx]["start"]]
        if any(ch in gap for ch in '«»"“”„'):
            continue
        spans.append((cand_idx, cand_idx))
        covered.add(cand_idx)
    # Deterministic title fallback after title cues such as "в книге":
    # quote an uppercase multi-word title until a verb/stop word. This keeps
    # long-dictation windows from losing quotes when the tiny model misses.
    for pos in range(len(kept_indices) - 1):
        if kept_norms[pos] not in TITLE_FALLBACK_CUES:
            continue
        cue_idx = kept_indices[pos]
        cand_idx = kept_indices[pos + 1]
        if cand_idx in covered:
            continue
        cand_text = units[cand_idx]["text"]
        if not cand_text or not cand_text[0].isupper():
            continue
        gap = raw_text[units[cue_idx]["end"] : units[cand_idx]["start"]]
        if any(ch in gap for ch in '«»"“”„'):
            continue
        if _gap_punct(raw_text, units[cue_idx]["end"], units[cand_idx]["start"]) != "none":
            continue
        end = pos + 1
        while end + 1 < len(kept_indices) and end - pos < 10:
            next_idx = kept_indices[end + 1]
            next_norm = kept_norms[end + 1]
            if next_norm in TITLE_STOP_WORDS:
                break
            next_text = units[next_idx]["text"]
            if next_text and next_text[0].isupper():
                end += 1
                continue
            if next_norm in TITLE_CONNECTORS:
                end += 1
                continue
            break
        if end <= pos + 1:
            continue
        spans.append((cand_idx, kept_indices[end]))
        covered.update(kept_indices[pos + 1 : end + 1])
    # Deterministic password value span after "пароль ...": the model
    # occasionally starts the quote on the digits only or misses it on a
    # longer clause. Explicit dash/colon forms stay do-no-harm exceptions.
    for pos in range(len(kept_indices)):
        if kept_norms[pos] not in PASSWORD_CUES:
            continue
        scan = pos + 1
        while (
            scan < len(kept_indices)
            and kept_norms[scan] in PASSWORD_CONNECTORS
            and scan - pos <= 5
        ):
            scan += 1
        if scan >= len(kept_indices):
            continue
        first_idx = kept_indices[scan]
        gap = raw_text[units[kept_indices[pos]]["end"] : units[first_idx]["start"]]
        if any(ch in gap for ch in '—–:«»"“”„'):
            continue
        end = scan
        while end + 1 < len(kept_indices):
            cur_idx = kept_indices[end]
            next_idx = kept_indices[end + 1]
            between = raw_text[units[cur_idx]["end"] : units[next_idx]["start"]]
            if any(ch in between for ch in ",.;:!?—–\n"):
                break
            if kept_norms[end + 1] in PASSWORD_STOP_WORDS:
                break
            if end - scan + 1 >= 6:
                break
            end += 1
        span_units = kept_indices[scan : end + 1]
        has_number = any(
            any(ch.isdigit() for ch in units[idx]["text"])
            or normalize_unit(units[idx]["text"]) in NUMBER_WORD_TOKENS
            for idx in span_units
        )
        if not has_number:
            continue
        spans.append((first_idx, kept_indices[end]))
    adjusted_spans: list[tuple[int, int]] = []
    accepted_ends: list[int] = []
    message_ranges: list[tuple[int, int]] = []
    for span_start, span_last in spans:
        start_pos = kept_position[span_start]
        last_pos = kept_position[span_last]
        prev_norm = (
            normalize_unit(units[kept_indices[start_pos - 1]]["text"])
            if start_pos > 0
            else ""
        )
        prev_gap = "none"
        if start_pos > 0:
            prev_gap = _gap_punct(
                raw_text,
                units[kept_indices[start_pos - 1]]["end"],
                units[kept_indices[start_pos]]["start"],
            )
        direct_speech_context = prev_norm in SPEECH_VERBS or prev_gap == ":"
        # Message content after "с текстом ..." starts right after the cue and
        # runs until the dative recipient name (or sentence end).
        message_cue_pos: int | None = None
        for scan_pos in range(start_pos - 1, max(-1, start_pos - 5), -1):
            if kept_norms[scan_pos] in {"текстом", "текст", "текста"}:
                message_cue_pos = scan_pos
                break
        if message_cue_pos is not None and not any(
            end > kept_indices[message_cue_pos] for end in accepted_ends
        ):
            start_pos = message_cue_pos + 1
            last_pos = min(len(kept_indices) - 1, start_pos + 15)
            for scan_pos in range(start_pos + 1, len(kept_indices)):
                if kept_norms[scan_pos] in DATIVE_NAMES:
                    last_pos = scan_pos - 1
                    break
            if start_pos <= last_pos:
                message_ranges.append((start_pos, last_pos))
                adjusted_spans.append((kept_indices[start_pos], kept_indices[last_pos]))
            continue
        # A quote model sometimes starts a span at the cue word itself:
        # "«компании. Орбита»" -> "компании «Орбита»". Do not trim the first
        # word of direct speech after a colon ("«Проект готов к запуску»").
        while (
            not direct_speech_context
            and start_pos < last_pos
            and normalize_unit(units[kept_indices[start_pos]]["text"]) in QUOTE_INTRO_CUES
        ):
            start_pos += 1
        prev_norm = (
            normalize_unit(units[kept_indices[start_pos - 1]]["text"])
            if start_pos > 0
            else ""
        )
        # Trailing prepositions/adverbs are outside a title/name:
        # "«Преступление и наказание в»", "«Девчата вчера»".
        if prev_norm in QUOTE_INTRO_CUES:
            while (
                start_pos < last_pos
                and normalize_unit(units[kept_indices[last_pos]]["text"])
                in TRIM_TRAILING_QUOTE_WORDS
            ):
                last_pos -= 1
            while start_pos < last_pos:
                tail = (kept_norms[last_pos - 1], kept_norms[last_pos])
                if tail in TRIM_TITLE_TAIL_PHRASES:
                    last_pos -= 2
                    continue
                break
            while (
                start_pos < last_pos
                and kept_norms[last_pos] in TRIM_TITLE_TAIL_VERBS
            ):
                last_pos -= 1
        # A direct-speech quote can overrun into "и улыбнулся"/"и вышла".
        while start_pos < last_pos and kept_norms[last_pos] in TRIM_QUOTE_TAIL_CONJUNCTIONS:
            last_pos -= 1
        if (
            start_pos + 1 < last_pos
            and kept_norms[last_pos - 1] in TRIM_QUOTE_TAIL_CONJUNCTIONS
            and kept_norms[last_pos] in TRIM_QUOTE_CONTINUATION_VERBS
        ):
            last_pos -= 2
        # Safety net for a message quote that still ends with the recipient.
        if (
            start_pos < last_pos
            and kept_norms[last_pos] in DATIVE_NAMES
            and any(
                word in {"текстом", "текст", "текста"}
                for word in kept_norms[max(0, start_pos - 8) : start_pos]
            )
        ):
            last_pos -= 1
        if start_pos <= last_pos:
            adjusted_spans.append((kept_indices[start_pos], kept_indices[last_pos]))
    # Extend spans that cover only part of a known proverb phrase.
    expanded_spans: list[tuple[int, int]] = []
    for span_start, span_last in adjusted_spans:
        start_pos = kept_position[span_start]
        last_pos = kept_position[span_last]
        for proverb_words, _ in COMMA_PHRASE_RULES:
            width = len(proverb_words)
            for pos in range(len(kept_indices) - width + 1):
                if tuple(kept_norms[pos : pos + width]) != proverb_words:
                    continue
                if pos <= last_pos and pos + width - 1 >= start_pos:
                    start_pos = min(start_pos, pos)
                    last_pos = max(last_pos, pos + width - 1)
        expanded_spans.append((kept_indices[start_pos], kept_indices[last_pos]))
    # Drop duplicate/nested spans (a quote model can predict an inner span
    # inside a message quote).
    unique_spans: list[tuple[int, int]] = []
    for candidate in sorted(
        set(expanded_spans),
        key=lambda pair: -(kept_position[pair[1]] - kept_position[pair[0]]),
    ):
        c_start = kept_position[candidate[0]]
        c_last = kept_position[candidate[1]]
        if any(
            kept_position[existing[0]] <= c_start
            and c_last <= kept_position[existing[1]]
            for existing in unique_spans
        ):
            continue
        unique_spans.append(candidate)
    unique_spans.sort(key=lambda pair: kept_position[pair[0]])
    spans = unique_spans
    filtered_opens: set[int] = set()
    filtered_closes: set[int] = set()
    accepted_ends = []
    for span_start, span_last in spans:
        keep_span = True
        prev_idx = previous_kept_index.get(span_start)
        after_colon = False
        raw_gap = "none"
        if prev_idx is not None:
            prev_unit = units[prev_idx]
            raw_gap = _gap_punct(raw_text, prev_unit["end"], units[span_start]["start"])
            after_colon = labels[prev_idx].get("punct_after") == ":" or raw_gap == ":"
            if (
                normalize_unit(prev_unit["text"]) in SPEECH_VERBS
                and raw_gap == "none"
                and normalize_unit(units[span_start]["text"]) in NON_DIRECT_OBJECTS
            ):
                keep_span = False
        # A false span before "с текстом ..." is not the message quote.
        if keep_span:
            last_position = kept_position[span_last]
            if (
                last_position + 2 < len(kept_indices)
                and kept_norms[last_position + 1] == "с"
                and kept_norms[last_position + 2] == "текстом"
                and prev_idx is not None
                and normalize_unit(units[prev_idx]["text"]) in SPEECH_VERBS
            ):
                keep_span = False
        if keep_span and (
            span_start in quote_opens
            or span_start in quote_closes
            or span_last in quote_opens
            or span_last in quote_closes
        ):
            # The raw text already carries paired quote marks around this
            # span; never add a nested quote pair for the same content.
            keep_span = False
        if keep_span and not after_colon:
            position = kept_position[span_start]
            lookback = kept_norms[max(0, position - 6) : position]
            if not any(
                word in QUOTE_SINGLE_WORD_CUES or word in SPEECH_VERBS
                for word in lookback
            ):
                # Reject uncued quote-head false positives such as
                # "а не «с системы»" and bare proverbs.
                keep_span = False
        if span_start == span_last and keep_span:
            position = kept_position[span_start]
            window = kept_indices[max(0, position - 4) : position]
            valid_cue = False
            for cue_idx in reversed(window):
                if normalize_unit(units[cue_idx]["text"]) not in QUOTE_SINGLE_WORD_CUES:
                    continue
                if not any(end > cue_idx for end in accepted_ends):
                    valid_cue = True
                    break
            if not after_colon and not valid_cue:
                keep_span = False
        if keep_span:
            filtered_opens.add(span_start)
            filtered_closes.add(span_last)
            accepted_ends.append(span_last)
    predicted_opens = filtered_opens
    predicted_closes = filtered_closes
    quote_member: set[int] = set()
    for span_start, span_last in spans:
        if span_start in filtered_opens:
            quote_member.update(
                kept_indices[kept_position[span_start] : kept_position[span_last] + 1]
            )
    next_kept: list[int | None] = [None] * len(units)
    upcoming: int | None = None
    for index in range(len(units) - 1, -1, -1):
        next_kept[index] = upcoming
        if kept[index]:
            upcoming = index
    proverb_punct: dict[int, str] = {}
    for proverb_words, comma_after in COMMA_PHRASE_RULES:
        width = len(proverb_words)
        for pos in range(len(kept_indices) - width + 1):
            if tuple(kept_norms[pos : pos + width]) != proverb_words:
                continue
            for offset, unit_index in enumerate(kept_indices[pos : pos + width]):
                proverb_punct[unit_index] = "," if offset == comma_after else "none"
    parts: list[str] = []
    sentence_start = True
    previous_kept = None
    previous_words: list[str] = []
    last_output_punct: str | None = None
    for index, (unit, label) in enumerate(zip(units, labels)):
        if not kept[index]:
            continue
        if label.get("line", "none") == "newline" and parts:
            # A new paragraph starts a new sentence; a list item after a colon
            # keeps the lowercase the speaker's list implies.
            sentence_start = True
        surface = unit["text"]
        case = label["case"]
        if not unit["protected"]:
            normalized_surface = normalize_unit(surface)
            if (
                case == "capitalize"
                and not sentence_start
                and normalized_surface in LOWERCASE_FUNCTION_WORDS
                and index not in predicted_opens
                and index not in quote_opens
            ):
                case = "keep"
            if (
                raw_is_punctuated
                and case == "capitalize"
                and not sentence_start
                and surface[:1].islower()
                and normalized_surface not in CANONICAL_SURFACE
                and normalized_surface not in PROPER_CASE_WORDS
            ):
                # On punctuated ASR output, trust its casing mid-sentence
                # unless the word is a known proper noun or brand.
                case = "keep"
            lower_after_punct = (
                last_output_punct == ":"
                and previous_kept in {"дел", "важно", "помни"}
            ) or (
                last_output_punct == ";" and normalized_surface == "потом"
            ) or (
                last_output_punct == "—"
                and normalized_surface
                in {"любимый", "любимая", "любимое", "любимые"}
            )
            if (
                case == "capitalize"
                and not sentence_start
                and last_output_punct == ","
                and index not in predicted_opens
                and index not in quote_opens
                and normalized_surface not in CANONICAL_SURFACE
                and normalized_surface not in PROPER_CASE_WORDS
            ):
                # Common nouns after a comma are lowercase mid-sentence.
                case = "keep"
            if (
                case != "lower"
                and not sentence_start
                and lower_after_punct
                and index not in predicted_opens
                and index not in quote_opens
                and surface[:1].isupper()
                and surface.lower() not in CANONICAL_SURFACE
                and surface.lower() not in PROPER_CASE_WORDS
            ):
                surface = surface[:1].lower() + surface[1:]
                case = "keep"
        if (
            not unit["protected"]
            and case == "lower"
            and (
                normalize_unit(surface) in PROPER_CASE_WORDS
                or normalize_unit(surface) in CANONICAL_SURFACE
            )
        ):
            # Proper names must not be lowercased by a model slip.
            case = "capitalize"
        if case == "lower":
            surface = surface.lower()
        elif case == "capitalize":
            surface = surface.capitalize()
        elif case == "upper":
            surface = surface.upper()
        if not unit["protected"]:
            canonical = CANONICAL_SURFACE.get(surface.lower())
            if canonical:
                surface = canonical
        if (
            not unit["protected"]
            and normalize_unit(unit["text"]) == "маргариты"
            and len(previous_words) >= 2
            and previous_words[-2:] == ["мастер", "и"]
            and (
                index in quote_member
                or index in quote_opens
                or index in quote_closes
            )
        ):
            # Known title inflection fix for ASR "Мастер и Маргариты".
            surface = "Маргарита"
        if sentence_start and not unit["protected"]:
            # Decoder rule: the first word after a leading filler or a
            # sentence-ending punctuation mark is capitalized even when the
            # small model is unsure about its case head.
            for position, ch in enumerate(surface):
                if ch.isalpha():
                    surface = surface[:position] + ch.upper() + surface[position + 1 :]
                    break
                if ch.isdigit():
                    break
        sentence_start = False
        if raw_is_punctuated:
            next_index = next_kept[index]
            model_punct = label["punct_after"]
            if next_index is None:
                # All remaining raw units are deleted fillers/repeats:
                # keep the utterance-final raw mark (or a terminal model mark).
                punct = _gap_punct(raw_text, units[-1]["end"], len(raw_text))
                if model_punct in (".", "!", "?") and model_punct != punct:
                    if punct == "none" or (punct == "?" and model_punct == "."):
                        punct = model_punct
            elif kept[index + 1]:
                punct = _gap_punct(
                    raw_text, unit["end"], units[index + 1]["start"]
                )
            else:
                # The next raw unit is a deleted filler/repair. Prefer the
                # raw mark when both marks end a sentence, so a model slip
                # cannot turn a dictated period into "?" across the removed
                # filler; otherwise trust the model for this boundary.
                raw_gap = _gap_punct(
                    raw_text, unit["end"], units[index + 1]["start"]
                )
                if raw_gap in (".", "!", "?") and model_punct in (".", "!", "?"):
                    punct = raw_gap
                else:
                    punct = model_punct
            # Selective restoration on punctuated input: trust raw marks
            # except where the model restores clause punctuation that ASR
            # commonly loses (colon/semicolon, comma before clause words or
            # after introductory words).
            if next_index is not None and model_punct != punct:
                next_norm = normalize_unit(units[next_index]["text"])
                cur_norm = normalize_unit(unit["text"])
                if model_punct == ":" and cur_norm in COLON_CUE_WORDS:
                    punct = ":"
                elif (
                    model_punct == ";"
                    and next_norm in SEMICOLON_NEXT_WORDS
                    and not quote_closes.get(index)
                    and index not in predicted_closes
                ):
                    punct = ";"
                elif model_punct == "—" and cur_norm in DASH_CUE_WORDS:
                    punct = "—"
                elif model_punct == "," and (
                    next_norm in CLAUSE_COMMA_NEXT
                    or cur_norm in INTRO_COMMA_WORDS
                ):
                    punct = ","
                elif model_punct == "." and next_norm in SENTENCE_PERIOD_NEXT:
                    punct = "."
        else:
            punct = label["punct_after"]
            next_index = next_kept[index]
            if next_index is not None:
                next_unit = units[next_index]
                next_norm = normalize_unit(next_unit["text"])
                cur_norm = normalize_unit(unit["text"])
                if (
                    cur_norm in COMPOUND_NUMBER_WORDS
                    and next_norm in COMPOUND_NUMBER_WORDS
                    and punct in (".", ",", ";", ":", "—", "?")
                ):
                    punct = "none"
                at_quote_end = bool(quote_closes.get(index)) or index in predicted_closes
                if (
                    next_norm == "пожалуйста"
                    and punct == "none"
                    and not at_quote_end
                ):
                    punct = ","
                if (
                    normalize_unit(unit["text"]) == "пожалуйста"
                    and punct in ("none", ",")
                    and not at_quote_end
                ):
                    punct = ","
                # Introductory words always take a following comma on
                # unpunctuated dictation, including at sentence start:
                # "Во-первых, проверь..." / "К сожалению, отчёт не готов."
                # "Конечно же" and "кстати говоря" keep the comma after the
                # second word, not between the two. A word that closes a quote
                # does not force a comma outside the quote: the model decides
                # the outer punctuation.
                if punct == "none" and not at_quote_end:
                    if cur_norm in INTRO_ALWAYS_COMMA_WORDS and not (
                        cur_norm == "конечно" and next_norm == "же"
                    ) and not (cur_norm == "кстати" and next_norm == "говоря"):
                        punct = ","
                    elif (
                        cur_norm == "же"
                        and previous_kept == "конечно"
                        and next_norm not in (".", ",", "!", "?", ";", ":", "—")
                    ):
                        punct = ","
                    elif (
                        cur_norm == "говоря"
                        and previous_kept == "кстати"
                        and next_norm not in (".", ",", "!", "?", ";", ":", "—")
                    ):
                        punct = ","
                    elif cur_norm == "сожалению" and previous_kept == "к":
                        punct = ","
                    elif next_norm == "потому":
                        next_next = next_kept[next_index]
                        if (
                            next_next is not None
                            and normalize_unit(units[next_next]["text"]) == "что"
                        ):
                            punct = ","
                    elif next_norm == "то":
                        next_next = next_kept[next_index]
                        if (
                            next_next is not None
                            and normalize_unit(units[next_next]["text"]) == "есть"
                        ):
                            punct = ","
                if (
                    normalize_unit(unit["text"]) == "забудь"
                    and previous_kept == "не"
                    and punct == ","
                    and next_norm
                    not in ("что", "как", "когда", "если", "где", "куда", "почему", "зачем")
                ):
                    punct = "none"
                if next_unit["protected"]:
                    if punct == ":" and normalize_unit(unit["text"]) in CANONICAL_SURFACE:
                        punct = "none"
                    if punct == "," and not _is_numeric_like(next_unit["text"]):
                        punct = "none"
        if next_index is not None:
            next_unit = units[next_index]
            if (
                punct == "."
                and unit["protected"]
                and next_unit["protected"]
                and _is_numeric_like(unit["text"])
                and _is_numeric_like(next_unit["text"])
            ):
                punct = "none"
            if punct == "—" and (quote_closes.get(index) or index in predicted_closes):
                next_norm = normalize_unit(next_unit["text"])
                if next_norm in {
                    "говорится", "рассказывается", "описывается",
                    "упоминается", "повествуется",
                }:
                    punct = "none"
            next_norm = normalize_unit(next_unit["text"])
            cur_norm = normalize_unit(unit["text"])
            if (
                punct == "—"
                and next_norm == "это"
                and cur_norm in DASH_VERB_BEFORE_THIS
            ):
                # "Он сделал это наоборот." — no dash after a finite verb.
                punct = "none"
            next_starts_quote = (
                next_index in predicted_opens or next_index in quote_opens
            )
            if next_starts_quote and cur_norm in WIFI_QUOTE_PREV and punct == ",":
                punct = "none"
            if (
                punct == "."
                and (unit["protected"] or cur_norm in CANONICAL_SURFACE)
                and next_norm in {"перед", "после"}
            ):
                # "Обнови Redis перед релизом." — a protected token or brand
                # followed by a lowercase preposition is one phrase.
                punct = "none"
            if (
                next_index in predicted_opens
                and cur_norm in SPEECH_VERBS
                and punct in ("none", ",", "—")
            ):
                # Direct speech after a speech verb takes a colon.
                punct = ":"
            if (
                punct == ":"
                and cur_norm in SPEECH_VERBS
                and next_norm in NON_DIRECT_OBJECTS
                and not next_starts_quote
            ):
                punct = "none"
            if punct == ":" and next_norm in SUBORDINATE_COMMA_NEXT and not next_starts_quote:
                punct = ","
            if (
                punct == ":"
                and next_norm in COLON_BAD_NEXT
                and cur_norm not in COLON_CUE_WORDS
                and not next_starts_quote
            ):
                punct = "none"
            if (
                next_starts_quote
                and cur_norm in QUOTE_INTRO_CUES
                and punct in (":", "—", ",", ".")
            ):
                punct = "none"
            if (
                next_starts_quote
                and cur_norm in {"сообщение", "сообщения", "сообщением"}
                and punct == ","
            ):
                punct = ":"
            if (
                index in quote_member
                and punct in (":", ";")
                and cur_norm not in COLON_CUE_WORDS
                and not (punct == ";" and next_norm == "потом")
            ):
                # A colon/semicolon inside a quoted phrase is almost always a
                # model artifact; keep it only for explicit cue words.
                punct = "none"
            if (
                punct == "."
                and (index in predicted_closes or quote_closes.get(index))
                and next_norm in DATIVE_NAMES
            ):
                # "... «Она перезвонит после обеда» Павлу."
                punct = "none"
            if punct == "," and cur_norm == "конечно" and next_norm == "же":
                punct = "none"
            if punct == "," and cur_norm == "кстати" and next_norm == "говоря":
                punct = "none"
            if punct == "," and cur_norm == "потому" and next_norm == "что":
                punct = "none"
            if index in proverb_punct:
                punct = proverb_punct[index]
        # A model-inserted quote span is a name, title or password: it never
        # contains sentence punctuation. The span's last unit keeps its mark,
        # because it renders after the closing quote as the sentence's mark.
        if index in quote_member and index not in predicted_closes and punct in (".", "!", "?"):
            punct = "none"
        open_mark = quote_opens.get(index, "") or ("«" if index in predicted_opens else "")
        close_mark = quote_closes.get(index, "") or ("»" if index in predicted_closes else "")
        quote_title_context = (
            index in predicted_opens
            and last_output_punct != ":"
            and any(word in QUOTE_TITLE_CUES for word in previous_words[-4:])
        )
        if (
            open_mark
            and (last_output_punct == ":" or quote_title_context)
            and not unit["protected"]
        ):
            for position, ch in enumerate(surface):
                if ch.isalpha():
                    surface = surface[:position] + ch.upper() + surface[position + 1 :]
                    break
                if ch.isdigit():
                    break
        surface = open_mark + surface + close_mark + render_punctuation(punct)
        line = label.get("line", "none")
        if line == "bullet":
            surface = "\n• " + surface
        elif line == "newline":
            surface = "\n" + surface
        parts.append(surface)
        previous_kept = normalize_unit(unit["text"])
        previous_words.append(previous_kept)
        if len(previous_words) > 8:
            previous_words.pop(0)
        last_output_punct = punct
        if punct in (".", "!", "?", "\n"):
            sentence_start = True
    text = " ".join(parts).replace(" \n", "\n").strip()
    raw_stripped = raw_text.rstrip()
    if raw_stripped and raw_stripped[-1] in ".?!":
        if not text.endswith((".", "?", "!", "…")):
            # Preserve existing sentence-final punctuation when the model
            # predicts none; important for do-no-harm / idempotency.
            text += raw_stripped[-1]
    elif not raw_is_punctuated and text:
        if not text.endswith((".", "?", "!", "…")):
            # Unpunctuated dictation is a sentence: close it with a period
            # when the punctuation head did not choose a final mark.
            text += "."
    if (
        raw_is_punctuated
        and units
        and not kept[-1]
        and text
        and not text.endswith((".", "?", "!", "…"))
    ):
        # Trailing filler deletion left no final mark (e.g. "домой вот").
        text += "."
    return text


def label_counts(rows: list[dict]) -> dict:
    delete = Counter()
    punct = Counter()
    case = Counter()
    for row in rows:
        for label in row.get("labels", []):
            delete[label["delete"]] += 1
            punct[label["punct_after"]] += 1
            case[label["case"]] += 1
    return {
        "delete": dict(sorted(delete.items())),
        "punct_after": dict(sorted(punct.items())),
        "case": dict(sorted(case.items())),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", required=True, help="raw/target pairs JSONL")
    parser.add_argument("--out", required=True, help="labeled units JSONL")
    parser.add_argument(
        "--drop-mismatch",
        action="store_true",
        help="drop rows whose labels do not reconstruct target_text",
    )
    args = parser.parse_args()
    pairs_path = checked_path(args.pairs, must_exist=True)
    out_path = checked_path(args.out, must_exist=False)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    kept = 0
    total = 0
    out_rows = []
    with pairs_path.open(encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line:
                continue
            row = json.loads(line)
            total += 1
            labels = align_pair(row["raw_text"], row["target_text"])
            reconstructed = cleanup_from_labels(row["raw_text"], labels)
            if args.drop_mismatch and reconstructed != row["target_text"]:
                continue
            units = extract_units(row["raw_text"])
            out_rows.append(
                {
                    **{
                        key: value
                        for key, value in row.items()
                        if key not in ("raw_text", "target_text")
                    },
                    "raw_text": row["raw_text"],
                    "target_text": row["target_text"],
                    "units": [unit["text"] for unit in units],
                    "labels": labels,
                    "reconstructs": reconstructed == row["target_text"],
                }
            )
            kept += 1
    with out_path.open("w", encoding="utf-8") as handle:
        for row in out_rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    print(
        f"labeled {kept}/{total} rows; "
        f"counts={json.dumps(label_counts(out_rows), ensure_ascii=False)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
