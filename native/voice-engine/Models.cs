using SherpaOnnx;

namespace TooVoice;

/// <summary>
/// Where the user puts the speech models (nothing is downloaded by the app). Every folder is matched by
/// file pattern, so the folders from the official releases can be dropped in as they are.
///   models/asr    Fun-ASR-Nano (sherpa-onnx fp32 export)      speech recognition
///   models/vad    silero_vad.onnx                              speech detection
///   models/wake   zipformer wenetspeech keyword spotter         wake word
///   models/voice  VITS Chinese voice (MeloTTS export)           speech synthesis
/// </summary>
internal sealed class Models(string root, string? bundled = null)
{
    public string Root { get; } = root;
    /// <summary>The model folder, or the one folder inside it when the archive was extracted with its own top folder.</summary>
    private static string Resolve(string dir)
    {
        if (!Directory.Exists(dir) || Directory.EnumerateFiles(dir, "*.onnx").Any()) return dir;
        return Directory.GetDirectories(dir).FirstOrDefault(d => Directory.EnumerateFiles(d, "*.onnx").Any()) ?? dir;
    }
    /// <summary>
    /// The user's folder; for the two tiny models the app ships (speech detection and the wake word, about 6 MB),
    /// the bundled copy when the user has not put their own there.
    /// </summary>
    private string Dir(string name)
    {
        string user = Resolve(Path.Combine(Root, name));
        if (bundled is null || name is not ("vad" or "wake") || MissingIn(name, user) is null) return user;
        string own = Resolve(Path.Combine(bundled, name));
        return MissingIn(name, own) is null ? own : user;
    }
    private static string? Find(string dir, string pattern, bool preferInt8 = true)
    {
        if (!Directory.Exists(dir)) return null;
        var files = Directory.GetFiles(dir, pattern, SearchOption.TopDirectoryOnly);
        return files.OrderBy(f => preferInt8 == f.Contains(".int8.") ? 0 : 1).ThenBy(f => f, StringComparer.Ordinal).FirstOrDefault();
    }
    private static string? FindDir(string dir, string pattern)
        => Directory.Exists(dir) ? Directory.GetDirectories(dir, pattern).FirstOrDefault() : null;

    public string? Missing(string part) => MissingIn(part, Dir(part));
    private static string? MissingIn(string part, string dir) => part switch
    {
        "asr" => Find(dir, "encoder_adaptor*.onnx") is null || Find(dir, "llm*.onnx") is null || Find(dir, "embedding*.onnx") is null || FindDir(dir, "Qwen3*") is null
            ? "models/asr：需要 Fun-ASR-Nano（encoder_adaptor / llm / embedding 三个 onnx 和 Qwen3-0.6B 分词器文件夹）" : null,
        "vad" => File.Exists(Path.Combine(dir, "silero_vad.onnx")) ? null : "models/vad：需要 silero_vad.onnx",
        "wake" => Find(dir, "encoder-*.onnx") is null || Find(dir, "decoder-*.onnx") is null || Find(dir, "joiner-*.onnx") is null || !File.Exists(Path.Combine(dir, "tokens.txt"))
            ? "models/wake：需要唤醒词模型（encoder / decoder / joiner 和 tokens.txt）" : null,
        "voice" => Find(dir, "*.onnx", preferInt8: false) is null || !File.Exists(Path.Combine(dir, "tokens.txt"))
            ? "models/voice：需要中文语音合成模型（.onnx 和 tokens.txt）" : null,
        _ => "未知模型",
    };

    public object Status() => new Dictionary<string, object?>
    {
        ["root"] = Root,
        ["asr"] = Missing("asr"), ["vad"] = Missing("vad"), ["wake"] = Missing("wake"), ["voice"] = Missing("voice"),
    };

    private void Require(string part) { if (Missing(part) is { } m) throw new FileNotFoundException("模型没有放好：" + m); }

    public OfflineRecognizer CreateRecognizer(string hotwords)
    {
        Require("asr");
        string dir = Dir("asr");
        var config = new OfflineRecognizerConfig();
        config.FeatConfig.SampleRate = 16000; config.FeatConfig.FeatureDim = 80;
        var m = config.ModelConfig;
        m.NumThreads = Math.Clamp(Environment.ProcessorCount / 2, 2, 8); m.Provider = "cpu"; m.Debug = Environment.GetEnvironmentVariable("TOO_VOICE_DEBUG") == "1" ? 1 : 0;
        // Full-precision files first: the int8 export decodes nothing on x86 CPUs without VNNI (verified on a
        // Threadripper 3990X with the official sherpa-onnx 2.0.1 / 1.13.8 binaries; the fp32 export works).
        m.FunAsrNano.EncoderAdaptor = Find(dir, "encoder_adaptor*.onnx", preferInt8: false)!;
        m.FunAsrNano.LLM = Find(dir, "llm*.onnx", preferInt8: false)!;
        m.FunAsrNano.Embedding = Find(dir, "embedding*.onnx", preferInt8: false)!;
        m.FunAsrNano.Tokenizer = FindDir(dir, "Qwen3*")!;
        m.FunAsrNano.Itn = 1; m.FunAsrNano.Hotwords = hotwords;
        // The package's built-in Chinese prompt is mis-encoded; set it explicitly. Strings reach the native
        // library in the process code page, which app.manifest makes UTF-8.
        m.FunAsrNano.SystemPrompt = "You are a helpful assistant.";
        m.FunAsrNano.UserPrompt = "语音转写：";
        config.ModelConfig = m;   // struct: write the edited copy back
        config.DecodingMethod = "greedy_search";
        return new OfflineRecognizer(config);
    }

    public VoiceActivityDetector CreateVad()
    {
        Require("vad");
        var config = new VadModelConfig();
        config.SileroVad.Model = Path.Combine(Dir("vad"), "silero_vad.onnx");
        // Full sentences: sensitive to soft speech, 0.6 s pause ends the sentence (G1 tuning).
        config.SileroVad.Threshold = .35f;
        config.SileroVad.MinSilenceDuration = .6f;
        config.SileroVad.MinSpeechDuration = .2f;
        config.SileroVad.MaxSpeechDuration = 15;
        config.NumThreads = 1;
        return new VoiceActivityDetector(config, 30);
    }

    public static readonly string[] DefaultWakeWords = ["图零零", "你好图零零"];
    /// <summary>Wake words as model tokens. 图零零 = t ú l íng l íng (pinyin initials + toned finals).</summary>
    public static string KeywordsFor(IEnumerable<string>? words)
    {
        var list = (words ?? DefaultWakeWords).Select(w => w.Trim()).Where(w => w.Length > 0).Distinct().Take(8).ToList();
        if (list.Count == 0) list = [.. DefaultWakeWords];
        return string.Join('\n', list.Select(Pinyin.ToKeywordLine));
    }
    public static string DefaultKeywords => KeywordsFor(null);

    public KeywordSpotter CreateSpotter(string keywords)
    {
        Require("wake");
        string dir = Dir("wake");
        var config = new KeywordSpotterConfig();
        config.FeatConfig.SampleRate = 16000; config.FeatConfig.FeatureDim = 80;
        config.ModelConfig.Transducer.Encoder = Find(dir, "encoder-*.onnx")!;
        config.ModelConfig.Transducer.Decoder = Find(dir, "decoder-*.onnx", preferInt8: false)!;
        config.ModelConfig.Transducer.Joiner = Find(dir, "joiner-*.onnx")!;
        config.ModelConfig.Tokens = Path.Combine(dir, "tokens.txt");
        config.ModelConfig.NumThreads = 1; config.ModelConfig.Provider = "cpu";
        var vocabulary = File.ReadLines(config.ModelConfig.Tokens).Select(x => x.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).FirstOrDefault()).Where(x => x is not null).ToHashSet(StringComparer.Ordinal);
        foreach (var line in keywords.Split('\n', StringSplitOptions.RemoveEmptyEntries))
            foreach (var token in line.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).TakeWhile(x => !x.StartsWith(':') && !x.StartsWith('#') && !x.StartsWith('@')))
                if (!vocabulary.Contains(token)) throw new InvalidDataException("唤醒词的音节不在模型词表中：" + token);
        // Passed as a UTF-8 file: a string buffer is marshalled in the ANSI code page and loses the tone marks.
        string file = Path.Combine(Path.GetTempPath(), "too-voice-keywords-" + Environment.ProcessId + ".txt");
        File.WriteAllText(file, keywords + "\n", new System.Text.UTF8Encoding(false));
        config.KeywordsFile = file;
        config.KeywordsScore = 2.0f; config.KeywordsThreshold = .20f; config.MaxActivePaths = 16; config.NumTrailingBlanks = 1;
        return new KeywordSpotter(config);
    }

    public OfflineTts CreateTts()
    {
        Require("voice");
        string dir = Dir("voice");
        var config = new OfflineTtsConfig();
        config.Model.Vits.Model = Find(dir, "*.onnx", preferInt8: false)!;
        config.Model.Vits.Tokens = Path.Combine(dir, "tokens.txt");
        if (File.Exists(Path.Combine(dir, "lexicon.txt"))) config.Model.Vits.Lexicon = Path.Combine(dir, "lexicon.txt");
        if (Directory.Exists(Path.Combine(dir, "dict"))) config.Model.Vits.DictDir = Path.Combine(dir, "dict");
        var fsts = Directory.GetFiles(dir, "*.fst");
        if (fsts.Length > 0) config.RuleFsts = string.Join(",", fsts);
        config.Model.NumThreads = Math.Clamp(Environment.ProcessorCount / 2, 2, 8);
        config.Model.Provider = "cpu";
        config.MaxNumSentences = 1;
        return new OfflineTts(config);
    }
}
