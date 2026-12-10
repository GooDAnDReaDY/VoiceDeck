using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Input;
using Wox.Plugin;

namespace VoiceDeck.PowerToys;

/// <summary>
/// PowerToys Run bridge for VoiceDeck. The plugin never talks to the Tauri
/// process directly: it reads the app's status/history/settings files and
/// starts voicedeck.exe with launcher commands (--toggle, --cancel,
/// --set-language, --set-model, --add-word, --studio).
/// </summary>
public class Main : IPlugin, IContextMenu
{
    public static string PluginID => "68E7536F20E246ABBA3936075F4F37D2";

    public string Name => "VoiceDeck";

    public string Description => "Control VoiceDeck dictation, history, models and language";

    private const string Icon = "Images/voicedeck.png";

    private static readonly (string Code, string Name)[] Languages =
    {
        ("auto", "Auto"),
        ("ru", "Russian"),
        ("en", "English"),
        ("uk", "Ukrainian"),
        ("de", "German"),
        ("fr", "French"),
        ("es", "Spanish"),
        ("it", "Italian"),
        ("pt", "Portuguese"),
        ("pl", "Polish"),
        ("tr", "Turkish"),
        ("zh", "Chinese"),
        ("ja", "Japanese"),
        ("ko", "Korean"),
    };

    public void Init(PluginInitContext context)
    {
        _ = context ?? throw new ArgumentNullException(nameof(context));
    }

    public List<Result> Query(Query query)
    {
        var search = (query.Search ?? string.Empty).Trim();
        var lower = search.ToLowerInvariant();

        if (lower.Length == 0 || lower == "status")
        {
            return StatusResults();
        }
        if (lower == "history" || lower.StartsWith("history "))
        {
            var limit = ParseLimit(lower, "history", 8);
            return HistoryResults(limit, null);
        }
        if (lower == "models" || lower.StartsWith("models "))
        {
            return ModelResults();
        }
        if (lower == "lang" || lower == "language" || lower.StartsWith("lang ") || lower.StartsWith("language "))
        {
            var prefix = lower.StartsWith("language") ? "language" : "lang";
            var code = search.Length > prefix.Length ? search[prefix.Length..].Trim() : "";
            return LanguageResults(code);
        }
        if (lower.StartsWith("word ") || lower.StartsWith("add "))
        {
            var word = search[(lower.StartsWith("word ") ? 5 : 4)..].Trim();
            return WordResults(word);
        }
        if (lower == "dict" || lower == "dictionary")
        {
            return DictionaryResults();
        }
        if (lower == "studio" || lower == "open")
        {
            return [StudioResult()];
        }

        // Free text searches the transcript history.
        return HistoryResults(8, search);
    }

    public List<ContextMenuResult> LoadContextMenus(Result selectedResult)
    {
        if (selectedResult.ContextData is not string text || string.IsNullOrWhiteSpace(text))
        {
            return [];
        }
        return
        [
            new ContextMenuResult
            {
                PluginName = Name,
                Title = "Copy to clipboard (Ctrl+C)",
                Glyph = "\xE8C8",
                FontFamily = "Segoe Fluent Icons,Segoe MDL2 Assets",
                AcceleratorKey = Key.C,
                AcceleratorModifiers = ModifierKeys.Control,
                Action = _ =>
                {
                    Copy(text);
                    return true;
                },
            },
        ];
    }

    private List<Result> StatusResults()
    {
        var status = ReadStatus();
        var state = !status.Running ? "not running" : status.Recording ? "recording" : "idle";
        var subtitle = status.Running
            ? $"{status.ModelName} · {status.Language}" + (status.Policy == "always" ? " · auto-detect" : "")
            : "Start VoiceDeck or open Studio";

        var results = new List<Result>
        {
            new()
            {
                Title = $"VoiceDeck: {state}",
                SubTitle = subtitle,
                IcoPath = Icon,
                Score = 110,
            },
        };

        if (status.Running)
        {
            results.Add(ActionResult(
                status.Recording ? "Stop dictation" : "Start dictation",
                status.Recording ? "Finish the current recording" : "Start recording from the microphone",
                status.Recording ? "Stop" : "Start",
                "--toggle"));
            if (status.Recording)
            {
                results.Add(ActionResult("Cancel dictation", "Discard the current recording", "Cancel", "--cancel"));
            }
        }
        results.Add(ActionResult("Open Studio", "History, models, settings", "Open", "--studio"));
        results.Add(InfoResult("Recent history", "Type  vd history  (optionally a count)", "Recent history"));
        results.Add(InfoResult("Models", "Type  vd models  to switch the active model", "Models"));
        results.Add(InfoResult("Language", "Type  vd lang ru  (or vd lang)", "Language"));
        results.Add(InfoResult("Dictionary", "Type  vd word <name>  to add a word", "Dictionary"));
        return results;
    }

    private List<Result> HistoryResults(int limit, string? filter)
    {
        var entries = ReadHistory()
            .Where(e => filter is null
                || e.Text.Contains(filter, StringComparison.OrdinalIgnoreCase)
                || (e.Translation?.Contains(filter, StringComparison.OrdinalIgnoreCase) ?? false))
            .TakeLast(Math.Clamp(limit, 1, 20))
            .Reverse()
            .ToList();

        if (entries.Count == 0)
        {
            return [InfoResult("No transcripts found", filter is null ? "Dictate something first" : $"No match for \"{filter}\"", "History")];
        }

        var results = new List<Result>();
        foreach (var entry in entries)
        {
            var text = string.IsNullOrWhiteSpace(entry.Translation) ? entry.Text : entry.Translation!;
            results.Add(new Result
            {
                Title = OneLine(text, 90),
                SubTitle = $"{entry.CreatedAt:g} · {entry.Source}" +
                           (string.IsNullOrWhiteSpace(entry.Translation) ? "" : " · translation"),
                IcoPath = Icon,
                Action = _ =>
                {
                    Copy(text);
                    return true;
                },
                ContextData = text,
                ToolTipData = new ToolTipData(OneLine(text, 60), text),
            });
        }
        return results;
    }

    private List<Result> ModelResults()
    {
        var settings = ReadSettings();
        var modelsDir = Path.Combine(AppDataDir, "models");
        if (!Directory.Exists(modelsDir))
        {
            return [InfoResult("No models installed", "Open Studio → Models to download one", "Models")];
        }

        var active = settings.ActiveModel;
        var files = Directory.EnumerateFiles(modelsDir)
            .Where(p => p.EndsWith(".gguf", StringComparison.OrdinalIgnoreCase)
                        || p.EndsWith(".bin", StringComparison.OrdinalIgnoreCase))
            .OrderBy(p => Path.GetFileName(p), StringComparer.OrdinalIgnoreCase)
            .Take(20)
            .ToList();
        if (files.Count == 0)
        {
            return [InfoResult("No models installed", "Open Studio → Models to download one", "Models")];
        }

        return files.Select(path =>
        {
            var isActive = string.Equals(active, path, StringComparison.OrdinalIgnoreCase);
            return new Result
            {
                Title = Path.GetFileName(path),
                SubTitle = isActive ? "Active model" : "Set as active model",
                IcoPath = Icon,
                Action = _ =>
                {
                    Run("--set-model", path);
                    return true;
                },
                ContextData = path,
            };
        }).ToList();
    }

    private List<Result> LanguageResults(string code)
    {
        var settings = ReadSettings();
        var active = string.IsNullOrWhiteSpace(settings.Language) ? "auto" : settings.Language;
        var matches = string.IsNullOrWhiteSpace(code)
            ? Languages
            : Languages.Where(l => l.Code.Equals(code, StringComparison.OrdinalIgnoreCase)
                                   || l.Name.Contains(code, StringComparison.OrdinalIgnoreCase)).ToArray();

        if (matches.Length == 0)
        {
            return [InfoResult("Unknown language", "Try: vd lang ru / en / de / auto", "Language")];
        }

        return matches.Select(lang => new Result
        {
            Title = $"{lang.Name} ({lang.Code})",
            SubTitle = lang.Code == active ? "Current dictation language" : "Set dictation language",
            IcoPath = Icon,
            Action = _ =>
            {
                Run("--set-language", lang.Code);
                return true;
            },
            ContextData = lang.Code,
        }).ToList();
    }

    private List<Result> WordResults(string word)
    {
        if (string.IsNullOrWhiteSpace(word))
        {
            return [InfoResult("Add a custom word", "Type: vd word VoiceDeck", "Dictionary")];
        }
        return
        [
            new Result
            {
                Title = $"Add \"{word}\"",
                SubTitle = "Add to VoiceDeck custom words",
                IcoPath = Icon,
                Action = _ =>
                {
                    Run("--add-word", word);
                    return true;
                },
                ContextData = word,
            },
        ];
    }

    private List<Result> DictionaryResults()
    {
        var words = ReadSettings().CustomWords;
        if (words.Count == 0)
        {
            return [InfoResult("Dictionary is empty", "Type: vd word <name>", "Dictionary")];
        }
        return words.Take(20).Select(word => new Result
        {
            Title = word,
            SubTitle = "Custom word · Enter to copy",
            IcoPath = Icon,
            Action = _ =>
            {
                Copy(word);
                return true;
            },
            ContextData = word,
        }).ToList();
    }

    private static Result ActionResult(string title, string subtitle, string queryText, string arg) => new()
    {
        Title = title,
        SubTitle = subtitle,
        QueryTextDisplay = queryText,
        IcoPath = Icon,
        Action = _ =>
        {
            Run(arg);
            return true;
        },
    };

    private static Result InfoResult(string title, string subtitle, string queryText) => new()
    {
        Title = title,
        SubTitle = subtitle,
        QueryTextDisplay = queryText,
        IcoPath = Icon,
    };

    private static Result StudioResult() => ActionResult("Open VoiceDeck Studio", "History, models, settings", "Studio", "--studio");

    private static int ParseLimit(string lower, string command, int fallback)
    {
        var rest = lower.Length > command.Length ? lower[command.Length..].Trim() : "";
        return int.TryParse(rest, out var value) ? Math.Clamp(value, 1, 20) : fallback;
    }

    private static string OneLine(string text, int max)
    {
        var line = text.ReplaceLineEndings(" ").Trim();
        return line.Length <= max ? line : line[..max] + "…";
    }

    private static void Copy(string text)
    {
        try
        {
            Clipboard.SetDataObject(text);
        }
        catch
        {
            // The launcher may run the action without a clipboard; ignore.
        }
    }

    private static void Run(params string[] args)
    {
        var exe = ResolveExe();
        if (!File.Exists(exe))
        {
            return;
        }
        var psi = new ProcessStartInfo(exe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        foreach (var arg in args)
        {
            psi.ArgumentList.Add(arg);
        }
        try
        {
            Process.Start(psi)?.Dispose();
        }
        catch
        {
            // Launcher actions must never crash PowerToys Run.
        }
    }

    private static string ResolveExe()
    {
        var env = Environment.GetEnvironmentVariable("VOICEDECK_EXE");
        if (!string.IsNullOrWhiteSpace(env) && File.Exists(env))
        {
            return env;
        }
        return Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "VoiceDeck",
            "voicedeck.exe");
    }

    private static string AppDataDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        "com.goodandready.voicedeck");

    private static Status ReadStatus()
    {
        try
        {
            var path = Path.Combine(AppDataDir, "status.json");
            using var doc = JsonDocument.Parse(File.ReadAllText(path));
            var root = doc.RootElement;
            var updated = root.TryGetProperty("updated_at", out var u) ? u.GetInt64() : 0;
            var fresh = DateTimeOffset.UtcNow.ToUnixTimeSeconds() - updated <= 12;
            return new Status(
                fresh,
                root.TryGetProperty("recording", out var r) && r.GetBoolean(),
                root.TryGetProperty("model_name", out var m) ? m.GetString() ?? "" : "",
                root.TryGetProperty("language", out var l) ? l.GetString() ?? "auto" : "auto",
                root.TryGetProperty("language_policy", out var p) ? p.GetString() ?? "" : "");
        }
        catch
        {
            return new Status(false, false, "", "auto", "");
        }
    }

    private static Settings ReadSettings()
    {
        try
        {
            var path = Path.Combine(AppDataDir, "settings.json");
            using var doc = JsonDocument.Parse(File.ReadAllText(path));
            var root = doc.RootElement;
            var words = new List<string>();
            if (root.TryGetProperty("custom_words", out var w) && w.ValueKind == JsonValueKind.Array)
            {
                words.AddRange(w.EnumerateArray()
                    .Select(x => x.GetString())
                    .Where(x => !string.IsNullOrWhiteSpace(x))
                    .Select(x => x!));
            }
            return new Settings(
                root.TryGetProperty("active_model", out var a) ? a.GetString() ?? "" : "",
                root.TryGetProperty("dictation_language", out var l) ? l.GetString() ?? "auto" : "auto",
                words);
        }
        catch
        {
            return new Settings("", "auto", []);
        }
    }

    private static List<HistoryEntry> ReadHistory()
    {
        try
        {
            var path = Path.Combine(AppDataDir, "history.jsonl");
            if (!File.Exists(path))
            {
                return [];
            }
            var entries = new List<HistoryEntry>();
            foreach (var line in File.ReadLines(path).TakeLast(200))
            {
                try
                {
                    using var doc = JsonDocument.Parse(line);
                    var root = doc.RootElement;
                    var text = root.TryGetProperty("text", out var t) ? t.GetString() ?? "" : "";
                    if (string.IsNullOrWhiteSpace(text))
                    {
                        continue;
                    }
                    var created = root.TryGetProperty("created_at", out var c)
                        && long.TryParse(c.GetString(), out var seconds)
                        ? DateTimeOffset.FromUnixTimeSeconds(seconds).LocalDateTime
                        : DateTime.MinValue;
                    entries.Add(new HistoryEntry(
                        text,
                        root.TryGetProperty("translation", out var tr) ? tr.GetString() : null,
                        root.TryGetProperty("source", out var s) ? s.GetString() ?? "mic" : "mic",
                        created));
                }
                catch
                {
                    // Skip a malformed line, keep the rest.
                }
            }
            return entries;
        }
        catch
        {
            return [];
        }
    }

    private sealed record Status(bool Running, bool Recording, string ModelName, string Language, string Policy);

    private sealed record Settings(string ActiveModel, string Language, List<string> CustomWords);

    private sealed record HistoryEntry(string Text, string? Translation, string Source, DateTime CreatedAt);
}
