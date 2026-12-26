using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Threading;

// Each provider publishes complete snapshots. A slow or unavailable WMI
// namespace must never block sampling of a different controller.
internal sealed class Provider
{
    internal delegate void Collect(Action<string, string, string, string, double> emit);
    readonly object gate = new object();
    string latest;
    long timestamp;

    internal Provider(string name, Collect collect)
    {
        new Thread(() => Run(collect)) { Name = name, IsBackground = true }.Start();
    }

    internal static bool ValidField(string text)
    {
        if (String.IsNullOrWhiteSpace(text) || Encoding.UTF8.GetByteCount(text) > 512) return false;
        foreach (char c in text)
            if (Char.IsControl(c) || c == '|') return false;
        return true;
    }

    internal static string Snapshot(Collect collect)
    {
        var frame = new StringBuilder();
        var ids = new HashSet<string>(StringComparer.Ordinal);
        collect((device, id, kind, label, value) => {
            if (ids.Count >= 64 || frame.Length >= 12000 ||
                !ValidField(device) || !ValidField(id) || !ValidField(label) ||
                !id.StartsWith("/", StringComparison.Ordinal)) return;
            bool fan = kind == "Fan";
            if (!(fan && value >= 0 && value < 65535) &&
                !(kind == "Temperature" && value > 0 && value <= 150)) return;
            if (!ids.Add(id)) return;
            if (frame.Length > 0) frame.Append('|');
            string source = fan && label == "CPU Fan" ? "CPU" :
                            fan && label == "GPU Fan" ? "GPU" : "Board";
            frame.Append(source).Append('\t').Append(device).Append('\t').Append(id)
                .Append('\t').Append(kind).Append('\t').Append(label).Append('\t')
                .Append(value.ToString("R", CultureInfo.InvariantCulture));
        });
        return frame.ToString();
    }

    void Run(Collect collect)
    {
        int misses = 0;
        while (true)
        {
            string frame;
            try { frame = Snapshot(collect); }
            catch (Exception) { frame = ""; }
            lock (gate)
            {
                latest = frame;
                timestamp = Stopwatch.GetTimestamp();
            }
            // Re-check absent providers occasionally (e.g. after resume).
            misses = frame.Length > 0 ? 0 : Math.Min(3, misses + 1);
            Thread.Sleep(misses < 3 ? 1000 : 30000);
        }
    }

    internal void AppendTo(StringBuilder frame)
    {
        lock (gate)
        {
            if (String.IsNullOrEmpty(latest) ||
                Stopwatch.GetTimestamp() - timestamp > 2 * Stopwatch.Frequency ||
                frame.Length + latest.Length > 60000) return;
            if (frame.Length > 0) frame.Append('|');
            frame.Append(latest);
        }
    }
}
