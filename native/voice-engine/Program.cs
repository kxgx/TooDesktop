using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading.Channels;
using SherpaOnnx;
using TooVoice;

// too-voice: 图零零's local voice engine. One JSON object per line on stdin / stdout (same shape as the
// earlier Python worker: {"id","op",...} -> {"id","ok",...}); listening events are {"event",...} lines.
//   --root <dir>    data folder: recordings/<id>.wav in, speech/<id>.wav out
//   --models <dir>  model folder (default <root>/models), see Models.cs
string root = Arg("--root") ?? throw new ArgumentException("--root is required");
string modelsDir = Arg("--models") ?? Path.Combine(root, "models");
Directory.CreateDirectory(Path.Combine(root, "speech"));
Directory.CreateDirectory(Path.Combine(root, "recordings"));
Console.InputEncoding = System.Text.Encoding.UTF8;
var stdout = new StreamWriter(Console.OpenStandardOutput(), new System.Text.UTF8Encoding(false)) { AutoFlush = true };
var writeGate = new object();
void Send(object value) { var line = JsonSerializer.Serialize(value, Json.Options); lock (writeGate) stdout.WriteLine(line); }
void Log(string text) => Console.Error.WriteLine($"{DateTime.Now:HH:mm:ss} {text}");

//   --bundled <dir> the small models shipped with the app (vad, wake), used when the user has none of their own
var models = new Models(modelsDir, Arg("--bundled"));
var engine = new Engine(models, root, Send, Log);
Send(new { ready = true, version = "0.1.0", arch = System.Runtime.InteropServices.RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant(), models = models.Status() });

var running = new List<Task>();
while (Console.In.ReadLine() is { } line)
{
    if (string.IsNullOrWhiteSpace(line)) continue;
    JsonObject request;
    try { request = JsonNode.Parse(line)!.AsObject(); }
    catch (JsonException) { Send(new { ok = false, error = "请求格式不对" }); continue; }
    string id = request["id"]?.GetValue<string>() ?? "";
    running.RemoveAll(t => t.IsCompleted);
    running.Add(Task.Run(async () =>
    {
        try { Send(Json.Merge(new { id, ok = true }, await engine.HandleAsync(request))); }
        catch (Exception ex) { Log(ex.ToString()); Send(new { id, ok = false, error = ex.Message }); }
    }));
}
// stdin closed (the app quit or a test finished): let started requests finish, then stop.
await Task.WhenAll(running);
engine.Dispose();
return 0;

string? Arg(string name) { int i = Array.IndexOf(args, name); return i >= 0 && i + 1 < args.Length ? args[i + 1] : null; }

internal static class Json
{
    public static readonly JsonSerializerOptions Options = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    public static JsonObject Merge(object a, object? b)
    {
        var result = JsonSerializer.SerializeToNode(a, Options)!.AsObject();
        if (b is not null) foreach (var (k, v) in JsonSerializer.SerializeToNode(b, Options)!.AsObject()) result[k] = v?.DeepClone();
        return result;
    }
}

internal sealed class Engine(Models models, string root, Action<object> send, Action<string> log) : IDisposable
{
    private readonly SemaphoreSlim _asrLock = new(1, 1), _ttsLock = new(1, 1);
    private OfflineRecognizer? _recognizer;
    private OfflineTts? _tts;
    private readonly Microphone _microphone = new();
    private readonly object _listenGate = new();
    private Listener? _listener;
    // Online recognition: each finished sentence is saved as a WAV and handed to the app ({"event":"transcribe"}),
    // which sends it to the user's speech-recognition service and answers with {"op":"transcribed"}.
    private readonly System.Collections.Concurrent.ConcurrentDictionary<string, TaskCompletionSource<string>> _remote = new();

    public async Task<object?> HandleAsync(JsonObject r)
    {
        string op = r["op"]?.GetValue<string>() ?? "";
        string id = r["id"]?.GetValue<string>() ?? "";
        switch (op)
        {
            case "status":
                return new { models = models.Status(), listening = _listener is not null, device = _microphone.DeviceName };
            case "extract":   // model archives the user downloaded (.tar.bz2 / .tar.gz / .zip); Windows' own tar has no bzip2
            {
                string archive = r["archive"]?.GetValue<string>() ?? "", into = r["into"]?.GetValue<string>() ?? "";
                if (!File.Exists(archive) || into.Length == 0) throw new InvalidDataException("压缩包不存在");
                await Task.Run(() => Archive.Extract(archive, into));
                return new { };
            }
            case "transcribe":
            {
                var path = Path.Combine(root, "recordings", Guid.Parse(id) + ".wav");
                var (samples, rate) = Pcm.ReadWav(path);
                if (samples.Length < rate / 4) return new { text = "" };
                return new { text = await RecognizeAsync(Pcm.Resample(samples, rate)) };
            }
            case "synthesize":
            {
                string text = (r["text"]?.GetValue<string>() ?? "").Trim();
                if (text.Length == 0 || text.Length > 1200) throw new InvalidDataException("朗读文本为空或过长");
                var speechId = Guid.NewGuid();
                await SynthesizeAsync(text, Path.Combine(root, "speech", speechId + ".wav"));
                return new { speechId };
            }
            case "selftest":   // synthesize a sentence, then run wake word + recognition on it (no microphone needed)
            {
                const string sentence = "你好图零零，今天天气怎么样？";
                var timer = System.Diagnostics.Stopwatch.StartNew();
                string wav = Path.Combine(root, "speech", "selftest.wav");
                await SynthesizeAsync(sentence, wav);
                long ttsMs = timer.ElapsedMilliseconds;
                var (samples, rate) = Pcm.ReadWav(wav);
                var pcm16 = Pcm.Resample(samples, rate);
                timer.Restart();
                string heard = await RecognizeAsync(pcm16);
                long asrMs = timer.ElapsedMilliseconds;
                string keyword = "";
                using (var spotter = models.CreateSpotter(Models.DefaultKeywords))
                {
                    var stream = spotter.CreateStream();
                    var conditioner = new WakeAudioConditioner();
                    var padded = new float[pcm16.Length + 16000];
                    pcm16.CopyTo(padded, 8000);
                    foreach (var chunk in padded.Chunk(1600))
                    {
                        stream.AcceptWaveform(16000, conditioner.Process(chunk));
                        while (spotter.IsReady(stream)) { spotter.Decode(stream); var k = spotter.GetResult(stream).Keyword; if (k.Length > 0 && keyword.Length == 0) keyword = k; }
                    }
                    stream.Dispose();
                }
                File.Delete(wav);
                return new { said = sentence, heard, keyword, ttsMs, asrMs, audioSeconds = Math.Round(samples.Length / (double)rate, 2) };
            }
            case "debug-asr-config":
            {
                var c = new OfflineRecognizerConfig();
                var nano = c.ModelConfig.FunAsrNano;
                return new { fields = nano.GetType().GetFields().Select(f => f.FieldType.Name + " " + f.Name + " = " + f.GetValue(nano) + " [" + string.Join(",", f.GetCustomAttributesData().Select(a => a.ToString())) + "]").ToArray() };
            }
            case "enroll":
                throw new NotSupportedException("当前音色不支持自定义参考声音");
            case "listen":
            {
                bool wake = r["wake"]?.GetValue<bool>() ?? true;
                // The user's wake words (Chinese, 2-8 characters each); checked before the microphone opens.
                var words = r["wakeWords"] is JsonArray array ? array.Select(x => x?.GetValue<string>() ?? "").ToList() : null;
                string keywords = Models.KeywordsFor(words);
                lock (_listenGate)
                {
                    _listener?.Dispose();
                    bool remote = r["remote"]?.GetValue<bool>() ?? false;
                    _listener = new Listener(models, wake, keywords, remote ? RemoteRecognizeAsync : RecognizeAsync, send, log);
                    if (r["noMicrophone"]?.GetValue<bool>() != true)   // tests feed audio with listen-file instead
                    try { _microphone.Start(_listener.Push, ex => { log("microphone: " + ex); send(new { @event = "error", message = "麦克风出错：" + ex.Message }); }, r["microphone"]?.GetValue<string>()); }
                    catch { _listener.Dispose(); _listener = null; throw; }
                }
                return new { device = _microphone.DeviceName, wake };
            }
            case "listen-file":   // development check without a microphone: feed a WAV through the same listener
            {
                if (_listener is null) throw new InvalidOperationException("请先开始监听");
                var (samples, rate) = Pcm.ReadWav(r["file"]?.GetValue<string>() ?? throw new InvalidDataException("缺少文件"));
                var pcm = Pcm.Resample(samples, rate);
                var padded = new float[pcm.Length + 16000 * 2]; pcm.CopyTo(padded, 8000);
                foreach (var chunk in padded.Chunk(1600)) { _listener.Push(chunk); await Task.Delay(20); }
                return new { seconds = Math.Round(pcm.Length / 16000.0, 2) };
            }
            case "devices":   // microphones for 设置 → 图零零
                return new { microphones = Microphone.List() };
            case "transcribed":   // the app's answer to a {"event":"transcribe"} (online recognition)
            {
                string rid = r["rid"]?.GetValue<string>() ?? "";
                if (_remote.TryRemove(rid, out var waiting))
                {
                    string? error = r["error"]?.GetValue<string>();
                    if (error is not null) waiting.TrySetException(new InvalidOperationException(error));
                    else waiting.TrySetResult(FixName((r["text"]?.GetValue<string>() ?? "").Trim()));
                }
                return null;
            }
            case "stop-listening":
                lock (_listenGate) { _microphone.Stop(); _listener?.Dispose(); _listener = null; }
                send(new { @event = "state", state = "off" });
                return null;
            case "pause":   // the app is speaking: ignore the microphone except for the wake word (no echo canceller yet)
                _listener?.SetPaused(r["on"]?.GetValue<bool>() ?? true);
                return null;
            case "awake":   // keep / start a conversation without the wake word (e.g. the user clicked)
                _listener?.Wake("");
                return null;
            default:
                throw new InvalidDataException("未知操作：" + op);
        }
    }

    public async Task<string> RemoteRecognizeAsync(float[] samples16k)
    {
        string rid = Guid.NewGuid().ToString(), path = Path.Combine(root, "recordings", rid + ".wav");
        var answer = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        _remote[rid] = answer;
        try
        {
            Pcm.WriteWav(path, samples16k, 16000);
            send(new { @event = "transcribe", rid, path });
            var finished = await Task.WhenAny(answer.Task, Task.Delay(60_000));
            if (finished != answer.Task) throw new TimeoutException("在线语音识别超过 60 秒没有回应");
            return await answer.Task;
        }
        finally { _remote.TryRemove(rid, out _); try { File.Delete(path); } catch { } }
    }

    public async Task<string> RecognizeAsync(float[] samples16k)
    {
        await _asrLock.WaitAsync();
        try
        {
            return await Task.Run(() =>
            {
                _recognizer ??= models.CreateRecognizer("图零零");
                using var stream = _recognizer.CreateStream();
                stream.AcceptWaveform(16000, Pcm.PrepareRecognition(samples16k));
                _recognizer.Decode(stream);
                return FixName(stream.Result.Text.Trim());
            });
        }
        finally { _asrLock.Release(); }
    }

    /// <summary>Homophones of her name (兔零零, 涂零零, 图灵灵…) are always 图零零.</summary>
    private static readonly System.Text.RegularExpressions.Regex NameSound = new("[兔涂突图秃徒][零灵玲铃龄伶][零灵玲铃龄伶]");
    internal static string FixName(string text) => NameSound.Replace(text, "图零零");

    private async Task SynthesizeAsync(string text, string path)
    {
        await _ttsLock.WaitAsync();
        try
        {
            await Task.Run(() =>
            {
                _tts ??= models.CreateTts();
                var audio = _tts.Generate(text, 1.0f, 0);
                try
                {
                    if (audio.SampleRate <= 0 || audio.NumSamples == 0) throw new InvalidOperationException("没有生成有效的声音");
                    Pcm.WriteWav(path, audio.Samples, audio.SampleRate);
                }
                finally { audio.Dispose(); }
            });
        }
        finally { _ttsLock.Release(); }
    }

    public void Dispose()
    {
        lock (_listenGate) { _microphone.Dispose(); _listener?.Dispose(); }
        _recognizer?.Dispose(); _tts?.Dispose();
    }
}

/// <summary>
/// Microphone loop (logic from G1Studio): asleep -> wake word -> awake; while awake every finished sentence
/// is recognized and sent as an "utterance". Without a wake word it is always awake.
/// Back to sleep after 20 s without speech.
/// </summary>
internal sealed class Listener : IDisposable
{
    private readonly bool _useWake;
    private readonly KeywordSpotter? _spotter;
    private OnlineStream? _kwsStream;
    private readonly WakeAudioConditioner _conditioner = new();
    private readonly VoiceActivityDetector _vad;
    private readonly SpeechPreRollBuffer _preRoll = new();
    private readonly Func<float[], Task<string>> _recognize;
    private readonly Action<object> _send;
    private readonly Action<string> _log;
    private readonly Channel<float[]> _sentences = Channel.CreateUnbounded<float[]>();
    private readonly CancellationTokenSource _stop = new();
    private const long AwakeMs = 20_000;
    private long _awakeUntil;
    private volatile bool _paused;
    private string _state = "";
    private long _kwsSamples;

    public Listener(Models models, bool useWake, string keywords, Func<float[], Task<string>> recognize, Action<object> send, Action<string> log)
    {
        _useWake = useWake; _recognize = recognize; _send = send; _log = log;
        _vad = models.CreateVad();
        if (useWake) { _spotter = models.CreateSpotter(keywords); _kwsStream = _spotter.CreateStream(); }
        _wakeWords = keywords.Split('\n', StringSplitOptions.RemoveEmptyEntries).Select(l => l[(l.IndexOf('@') + 1)..].Trim()).Where(w => w.Length > 0).ToArray();
        SetState(useWake ? "sleeping" : "awake");
        _ = Task.Run(RecognizeLoopAsync);
    }

    private static long Now => Environment.TickCount64;
    private bool Awake => !_useWake || Now < _awakeUntil;

    private void SetState(string state) { if (_state == state) return; _state = state; _send(new { @event = "state", state }); }

    public void SetPaused(bool paused)
    {
        _paused = paused;
        lock (_vad) { _vad.Reset(); _preRoll.Reset(); }
        if (!paused && _useWake && Now < _awakeUntil) _awakeUntil = Now + AwakeMs;   // reply finished: listen again
    }

    public void Wake(string keyword)
    {
        _awakeUntil = Now + AwakeMs;
        // A spoken wake word keeps the speech detector running: people say "图零零，今天天气怎么样" in one breath,
        // and resetting here cut off the start of the question. The wake word is removed from the text instead.
        if (keyword.Length == 0) lock (_vad) { _vad.Reset(); _preRoll.Reset(); }
        if (keyword.Length > 0) _send(new { @event = "wake", keyword });
        SetState("awake");
    }

    public void Push(float[] samples)
    {
        if (_stop.IsCancellationRequested) return;
        // The wake word is always checked, also while the app is speaking (it interrupts the reply).
        if (_spotter is not null && _kwsStream is not null && (!Awake || _paused))
        {
            _kwsStream.AcceptWaveform(16000, _conditioner.Process(samples));
            _kwsSamples += samples.Length;
            while (_spotter.IsReady(_kwsStream))
            {
                _spotter.Decode(_kwsStream);
                string keyword = _spotter.GetResult(_kwsStream).Keyword;
                if (!string.IsNullOrEmpty(keyword)) { _spotter.Reset(_kwsStream); Wake(keyword); return; }
            }
            if (_kwsSamples > 16000 * 120) { _kwsStream.Dispose(); _kwsStream = _spotter.CreateStream(); _kwsSamples = 0; _conditioner.Reset(); }
        }
        if (_paused) return;
        // The speech detector also runs while asleep, so the sentence that contains the wake word ("图零零，
        // 今天天气怎么样") is still complete when the wake word is confirmed a moment later. Sentences that end
        // while she is asleep are dropped.
        bool awake = Awake;
        if (!awake) SetState("sleeping");
        lock (_vad)
        {
            _preRoll.Append(samples);
            _vad.AcceptWaveform(samples);
            if (awake && _vad.IsSpeechDetected()) { _awakeUntil = Math.Max(_awakeUntil, Now + 3000); SetState("hearing"); }
            while (!_vad.IsEmpty())
            {
                var region = _vad.Front(); _vad.Pop();
                if (Awake && region.Samples.Length >= 3200 && Pcm.Rms(region.Samples) >= .002f)
                    _sentences.Writer.TryWrite(_preRoll.Prepend(region.Samples, region.Start));
            }
        }
    }

    private readonly string[] _wakeWords = [];
    /// <summary>"你好图零零，今天天气怎么样" -> "今天天气怎么样" (a wake word said at the start is not part of the question).</summary>
    private string StripWakeWord(string text)
    {
        static bool Mark(char c) => char.IsPunctuation(c) || char.IsWhiteSpace(c);
        foreach (var word in _wakeWords.OrderByDescending(w => w.Length))
        {
            // Match the wake word at the start while skipping punctuation the recognizer added ("你好，图零零，…").
            int i = 0, j = 0;
            while (i < text.Length && j < word.Length) { if (Mark(text[i])) { i++; continue; } if (text[i] != word[j]) break; i++; j++; }
            if (j == word.Length) { while (i < text.Length && Mark(text[i])) i++; return text[i..].Trim(); }
        }
        return text;
    }

    private async Task RecognizeLoopAsync()
    {
        try
        {
            await foreach (var sentence in _sentences.Reader.ReadAllAsync(_stop.Token))
            {
                SetState("thinking");
                string text;
                try { text = await _recognize(sentence); }
                catch (Exception ex) { _log("asr: " + ex); _send(new { @event = "error", message = "语音识别出错：" + ex.Message }); continue; }
                text = StripWakeWord(text);
                if (text.Length > 0) { _awakeUntil = Now + AwakeMs; _send(new { @event = "utterance", text }); }
                SetState(Awake ? "awake" : "sleeping");
            }
        }
        catch (OperationCanceledException) { }
    }

    public void Dispose()
    {
        _stop.Cancel(); _sentences.Writer.TryComplete();
        lock (_vad) _vad.Dispose();
        _kwsStream?.Dispose(); _spotter?.Dispose();
    }
}
