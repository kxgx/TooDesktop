using System.Globalization;
using System.Reflection;

namespace TooVoice;

/// <summary>
/// User wake words: Chinese text -> the keyword spotter's tokens (initial + toned final per character,
/// e.g. 图零零 -> "t ú l íng l íng"). Readings come from pinyin-data kMandarin.txt (MIT, embedded),
/// which gives each character its most common Mandarin reading.
/// </summary>
internal static class Pinyin
{
    private static readonly Lazy<Dictionary<int, string>> Table = new(Load);
    private static readonly string[] Initials = ["zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x", "r", "z", "c", "s", "y", "w"];

    private static Dictionary<int, string> Load()
    {
        var table = new Dictionary<int, string>();
        using var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("TooVoice.kMandarin.txt")
            ?? throw new InvalidOperationException("缺少拼音表");
        using var reader = new StreamReader(stream);
        while (reader.ReadLine() is { } line)
        {
            // U+56FE: tú  # 图
            if (!line.StartsWith("U+", StringComparison.Ordinal)) continue;
            int colon = line.IndexOf(':');
            if (colon < 0 || !int.TryParse(line.AsSpan(2, colon - 2), NumberStyles.HexNumber, null, out int code)) continue;
            int hash = line.IndexOf('#');
            string reading = (hash > colon ? line[(colon + 1)..hash] : line[(colon + 1)..]).Trim().Split(',')[0].Trim();
            if (reading.Length > 0) table[code] = reading;
        }
        return table;
    }

    /// <summary>One keyword line for the spotter, or an error message naming the character that has no reading.</summary>
    public static string ToKeywordLine(string word)
    {
        word = word.Trim();
        if (word.Length is < 2 or > 8) throw new InvalidDataException("唤醒词要 2 到 8 个汉字");
        var tokens = new List<string>();
        foreach (var rune in word.EnumerateRunes())
        {
            if (!Table.Value.TryGetValue(rune.Value, out var reading)) throw new InvalidDataException($"唤醒词只能用汉字（“{rune}”不行）");
            string initial = Initials.FirstOrDefault(i => reading.StartsWith(i, StringComparison.Ordinal)) ?? "";
            if (initial.Length > 0) tokens.Add(initial);
            tokens.Add(reading[initial.Length..]);
        }
        return string.Join(' ', tokens) + " @" + word;
    }
}
