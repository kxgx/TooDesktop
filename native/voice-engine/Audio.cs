using System.Buffers.Binary;

namespace TooVoice;

// Taken from G1Studio.Core (PcmAudio, WakeAudioConditioner, SpeechPreRollBuffer).
internal static class Pcm
{
    public static float[] PrepareRecognition(ReadOnlySpan<float> samples)
    {
        var output = samples.ToArray();
        for (int i = 0; i < output.Length; i++) if (!float.IsFinite(output[i])) output[i] = 0;
        float rms = Rms(output), peak = output.Length == 0 ? 0 : output.Max(x => Math.Abs(x));
        if (rms < .00001f || peak == 0) return output;
        float gain = Math.Min(Math.Clamp(.05f / rms, 1, 16), .9f / peak);
        for (int i = 0; i < output.Length; i++) output[i] *= gain;
        return output;
    }

    public static float[] Decode16(ReadOnlySpan<byte> pcm)
    {
        var samples = new float[pcm.Length / 2];
        for (int i = 0; i < samples.Length; i++) samples[i] = BinaryPrimitives.ReadInt16LittleEndian(pcm.Slice(i * 2, 2)) / 32768f;
        return samples;
    }

    public static float Rms(ReadOnlySpan<float> samples)
    {
        if (samples.IsEmpty) return 0;
        double sum = 0;
        foreach (var s in samples) sum += s * s;
        return (float)Math.Sqrt(sum / samples.Length);
    }

    /// <summary>Windowed-sinc resampling (keeps consonants clean when changing rate).</summary>
    public static float[] Resample(ReadOnlySpan<float> input, int inputRate, int outputRate = 16000)
    {
        if (inputRate <= 0 || outputRate <= 0) throw new ArgumentOutOfRangeException(nameof(inputRate));
        if (input.IsEmpty) return [];
        if (inputRate == outputRate) return input.ToArray();
        var count = checked((int)Math.Ceiling(input.Length * (double)outputRate / inputRate));
        var result = new float[count];
        double cutoff = .94 * Math.Min(1, (double)outputRate / inputRate);
        int radius = (int)Math.Ceiling(24 / cutoff);
        var kernels = new Dictionary<int, double[]>();
        int divisor = Gcd(inputRate, outputRate);
        int phases = Math.Min(outputRate / divisor, 1024);
        for (int i = 0; i < count; i++)
        {
            long position = (long)i * inputRate;
            int center = (int)(position / outputRate);
            int phase = (int)Math.Round((position % outputRate) * (double)phases / outputRate);
            if (phase == phases) { center++; phase = 0; }
            if (!kernels.TryGetValue(phase, out var weights))
            {
                weights = new double[radius * 2 + 1];
                double fraction = (double)phase / phases, total = 0;
                for (int tap = -radius; tap <= radius; tap++)
                {
                    double distance = tap - fraction;
                    double window = Math.Abs(distance) >= radius ? 0 : .42 + .5 * Math.Cos(Math.PI * distance / radius) + .08 * Math.Cos(2 * Math.PI * distance / radius);
                    double x = Math.PI * distance * cutoff;
                    double weight = (Math.Abs(x) < 1e-12 ? cutoff : Math.Sin(x) / (Math.PI * distance)) * window;
                    weights[tap + radius] = weight; total += weight;
                }
                for (int tap = 0; tap < weights.Length; tap++) weights[tap] /= total;
                kernels.Add(phase, weights);
            }
            double value = 0;
            for (int tap = -radius; tap <= radius; tap++)
                value += input[Math.Clamp(center + tap, 0, input.Length - 1)] * weights[tap + radius];
            result[i] = (float)value;
        }
        return result;
    }

    private static int Gcd(int a, int b) { while (b != 0) (a, b) = (b, a % b); return a; }

    /// <summary>Reads a PCM16 / float32 WAV as mono samples.</summary>
    public static (float[] Samples, int Rate) ReadWav(string path)
    {
        var bytes = File.ReadAllBytes(path);
        if (bytes.Length < 44 || BinaryPrimitives.ReadUInt32BigEndian(bytes) != 0x52494646 || BinaryPrimitives.ReadUInt32BigEndian(bytes.AsSpan(8)) != 0x57415645)
            throw new InvalidDataException("不是有效的 WAV 文件");
        int pos = 12, channels = 1, rate = 16000, bits = 16, format = 1;
        while (pos + 8 <= bytes.Length)
        {
            uint id = BinaryPrimitives.ReadUInt32BigEndian(bytes.AsSpan(pos));
            int size = (int)Math.Min(BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(pos + 4)), (uint)(bytes.Length - pos - 8));
            if (id == 0x666d7420)
            {
                format = BinaryPrimitives.ReadUInt16LittleEndian(bytes.AsSpan(pos + 8));
                channels = BinaryPrimitives.ReadUInt16LittleEndian(bytes.AsSpan(pos + 10));
                rate = BinaryPrimitives.ReadInt32LittleEndian(bytes.AsSpan(pos + 12));
                bits = BinaryPrimitives.ReadUInt16LittleEndian(bytes.AsSpan(pos + 22));
            }
            else if (id == 0x64617461)
            {
                var data = bytes.AsSpan(pos + 8, size);
                int width = bits / 8, frames = data.Length / (width * channels);
                var mono = new float[frames];
                for (int f = 0; f < frames; f++)
                {
                    float v = 0;
                    for (int c = 0; c < channels; c++)
                    {
                        var s = data.Slice((f * channels + c) * width, width);
                        v += format == 3 && width == 4 ? BinaryPrimitives.ReadSingleLittleEndian(s)
                           : width == 2 ? BinaryPrimitives.ReadInt16LittleEndian(s) / 32768f
                           : width == 4 ? BinaryPrimitives.ReadInt32LittleEndian(s) / 2147483648f : 0;
                    }
                    mono[f] = v / channels;
                }
                return (mono, rate);
            }
            pos += 8 + size + (size & 1);
        }
        throw new InvalidDataException("WAV 文件没有音频数据");
    }

    public static void WriteWav(string path, ReadOnlySpan<float> samples, int rate)
    {
        var bytes = new byte[44 + samples.Length * 2];
        void Tag(int at, string s) { for (int i = 0; i < 4; i++) bytes[at + i] = (byte)s[i]; }
        Tag(0, "RIFF"); BinaryPrimitives.WriteInt32LittleEndian(bytes.AsSpan(4), bytes.Length - 8); Tag(8, "WAVE");
        Tag(12, "fmt "); BinaryPrimitives.WriteInt32LittleEndian(bytes.AsSpan(16), 16); BinaryPrimitives.WriteInt16LittleEndian(bytes.AsSpan(20), 1);
        BinaryPrimitives.WriteInt16LittleEndian(bytes.AsSpan(22), 1); BinaryPrimitives.WriteInt32LittleEndian(bytes.AsSpan(24), rate);
        BinaryPrimitives.WriteInt32LittleEndian(bytes.AsSpan(28), rate * 2); BinaryPrimitives.WriteInt16LittleEndian(bytes.AsSpan(32), 2);
        BinaryPrimitives.WriteInt16LittleEndian(bytes.AsSpan(34), 16); Tag(36, "data"); BinaryPrimitives.WriteInt32LittleEndian(bytes.AsSpan(40), samples.Length * 2);
        for (int i = 0; i < samples.Length; i++)
        {
            float v = float.IsFinite(samples[i]) ? Math.Clamp(samples[i], -1f, 1f) : 0f;
            BinaryPrimitives.WriteInt16LittleEndian(bytes.AsSpan(44 + i * 2), (short)(v * 32767f));
        }
        string partial = path + ".partial";
        File.WriteAllBytes(partial, bytes);
        File.Move(partial, path, true);
    }
}

/// <summary>Stateful 140 Hz high-pass for the wake detector's 16 kHz input.</summary>
internal sealed class WakeAudioConditioner
{
    private readonly double _b0, _b1, _b2, _a1, _a2;
    private double _x1, _x2, _y1, _y2;
    private readonly float _gain;
    public WakeAudioConditioner(float gain = 3)
    {
        _gain = gain;
        double w = 2 * Math.PI * 140 / 16000, c = Math.Cos(w), alpha = Math.Sin(w) / (2 / Math.Sqrt(2));
        double a0 = 1 + alpha;
        _b0 = (1 + c) / (2 * a0); _b1 = -(1 + c) / a0; _b2 = _b0; _a1 = -2 * c / a0; _a2 = (1 - alpha) / a0;
    }
    public float[] Process(ReadOnlySpan<float> input)
    {
        var output = new float[input.Length];
        for (int i = 0; i < input.Length; i++)
        {
            double x = float.IsFinite(input[i]) ? input[i] : 0;
            double y = _b0 * x + _b1 * _x1 + _b2 * _x2 - _a1 * _y1 - _a2 * _y2;
            _x2 = _x1; _x1 = x; _y2 = _y1; _y1 = y;
            output[i] = (float)Math.Clamp(y * _gain, -.95, .95);
        }
        return output;
    }
    public void Reset() { _x1 = _x2 = _y1 = _y2 = 0; }
}

/// <summary>Keeps the quiet start of an utterance from before the speech detector fired.</summary>
internal sealed class SpeechPreRollBuffer
{
    private const int Capacity = 1 << 18, PrefixSamples = 9600;
    private readonly float[] _samples = new float[Capacity];
    private long _total;
    public void Append(ReadOnlySpan<float> samples) { foreach (float value in samples) { _samples[(int)(_total & (Capacity - 1))] = value; _total++; } }
    public float[] Prepend(float[] region, long start)
    {
        if (start < 0 || start > _total) return region;
        long begin = Math.Max(Math.Max(0, _total - Capacity), start - PrefixSamples);
        int count = (int)Math.Max(0, start - begin); if (count == 0) return region;
        var result = new float[count + region.Length];
        for (int i = 0; i < count; i++) result[i] = _samples[(int)((begin + i) & (Capacity - 1))];
        region.CopyTo(result, count); return result;
    }
    public void Reset() => _total = 0;
}
