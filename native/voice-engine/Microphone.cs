using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace TooVoice;

/// <summary>A Windows microphone (the chosen one, else the default) through WASAPI, as 16 kHz mono blocks of about 100 ms.</summary>
internal sealed class Microphone : IDisposable
{
    private WasapiCapture? _capture;
    private readonly List<float> _pending = [];

    public string DeviceName { get; private set; } = "";

    /// <summary>The names of the microphones that are plugged in and enabled (what 设置 offers).</summary>
    public static string[] List()
    {
        using var enumerator = new MMDeviceEnumerator();
        return enumerator.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active).Select(d => d.FriendlyName).Distinct().ToArray();
    }

    /// <summary>name: a microphone from List(); empty or no longer there = the Windows default.</summary>
    public void Start(Action<float[]> onSamples, Action<Exception> onError, string? name = null)
    {
        Stop();
        using var enumerator = new MMDeviceEnumerator();
        var chosen = string.IsNullOrEmpty(name) ? null : enumerator.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active).FirstOrDefault(d => d.FriendlyName == name);
        if (chosen is null && !enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Communications) && !enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Console))
            throw new InvalidOperationException("没有找到麦克风，请连接麦克风后再试");
        var device = chosen ?? (enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Communications)
            ? enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Communications)
            : enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Console));
        DeviceName = device.FriendlyName;
        var capture = new WasapiCapture(device, true, 50);
        var format = capture.WaveFormat;
        bool floating = format.Encoding == WaveFormatEncoding.IeeeFloat || (format is WaveFormatExtensible x && x.SubFormat == new Guid("00000003-0000-0010-8000-00aa00389b71"));
        int width = format.BitsPerSample / 8, channels = format.Channels, rate = format.SampleRate;
        capture.DataAvailable += (_, e) =>
        {
            try
            {
                int frames = e.BytesRecorded / format.BlockAlign;
                for (int f = 0; f < frames; f++)
                {
                    float v = 0;
                    for (int c = 0; c < channels; c++)
                    {
                        int o = f * format.BlockAlign + c * width;
                        v += floating && width == 4 ? BitConverter.ToSingle(e.Buffer, o) : width == 2 ? BitConverter.ToInt16(e.Buffer, o) / 32768f : width == 4 ? BitConverter.ToInt32(e.Buffer, o) / 2147483648f : 0;
                    }
                    _pending.Add(v / channels);
                }
                if (_pending.Count >= rate / 10)
                {
                    var block = Pcm.Resample(System.Runtime.InteropServices.CollectionsMarshal.AsSpan(_pending), rate);
                    _pending.Clear();
                    onSamples(block);
                }
            }
            catch (Exception ex) { onError(ex); }
        };
        capture.RecordingStopped += (_, e) => { if (e.Exception is not null) onError(e.Exception); };
        capture.StartRecording();
        _capture = capture;
    }

    public void Stop()
    {
        var capture = _capture; _capture = null;
        if (capture is null) return;
        try { capture.StopRecording(); } catch (Exception) { }
        capture.Dispose();
        _pending.Clear();
    }

    public void Dispose() => Stop();
}
