// Compiled with Windows' .NET Framework compiler. All non-framework assemblies
// are resources of this executable. No external monitor, plugins or commands.
using System;
using System.Globalization;
using System.IO;
using System.IO.Pipes;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Principal;
using System.Text;
using System.Threading;
using LibreHardwareMonitor.Hardware;
using LibreHardwareMonitor.KernelDriver;

[assembly: AssemblyTitle("LitePulse Sensors")]
[assembly: AssemblyProduct("LitePulse")]

internal static class Probe
{
    static Assembly Dependency(object sender, ResolveEventArgs args)
    {
        string resource = new AssemblyName(args.Name).Name + ".dll";
        using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream(resource))
        {
            if (stream == null) return null;
            using (var reader = new BinaryReader(stream))
                return Assembly.Load(reader.ReadBytes(checked((int)stream.Length)));
        }
    }

    static int Main(string[] args)
    {
        AppDomain.CurrentDomain.AssemblyResolve += Dependency;
        try
        {
            Guid id;
            if (args.Length != 2 || !Guid.TryParseExact(args[1], "N", out id)) return 2;
            if (args[0] != "pawnio" && args[0] != "hawk" && args[0] != "check") return 2;
            // This channel can only send sensor values. Never give a pipe
            // server the ability to impersonate the elevated worker.
            using (var pipe = new NamedPipeClientStream(".", "LitePulse-" + id.ToString("N"),
                PipeDirection.Out, PipeOptions.None, TokenImpersonationLevel.Anonymous))
            {
                pipe.Connect(5000);
                return Monitor(args[0], pipe);
            }
        }
        catch (Exception e) { Console.Error.WriteLine(e); return 1; }
    }

    // Resolve the packed assemblies before the JIT touches any library types.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static int Monitor(string mode, Stream output)
    {
        HardwareDriver.Kind = mode == "hawk" ? HardwareDriverKind.Hawk : HardwareDriverKind.PawnIo;
        var pc = new Computer { IsCpuEnabled = true, IsMotherboardEnabled = true };
        if (mode == "check")
        {
            // Exercise dependency loading and transport without opening a driver.
            foreach (string name in Assembly.GetExecutingAssembly().GetManifestResourceNames())
                if (name.EndsWith(".dll")) Assembly.Load(Path.GetFileNameWithoutExtension(name));
            return Send(output, "READY") ? 0 : 1;
        }
        try
        {
            pc.Open();
            for (int empty = 0; empty < 5; )
            {
                var frame = new StringBuilder();
                foreach (IHardware device in pc.Hardware)
                    Read(device, device.HardwareType == HardwareType.Cpu ? "CPU" : "Board", frame);
                if (frame.Length == 0) empty++;
                else empty = 0;
                if (!Send(output, frame.ToString())) return 0;
                Thread.Sleep(1000);
            }
            return 3;
        }
        finally { pc.Close(); }
    }

    static bool Send(Stream output, string frame)
    {
        byte[] data = Encoding.UTF8.GetBytes(frame + "\r\n");
        try { output.Write(data, 0, data.Length); return true; }
        catch (IOException) { return false; } // the widget closed the pipe
    }

    static string Field(string value)
    {
        return value.Replace('\t', ' ').Replace('\r', ' ').Replace('\n', ' ').Replace('|', ' ');
    }

    static void Read(IHardware device, string source, StringBuilder frame)
    {
        device.Update();
        foreach (ISensor sensor in device.Sensors)
        {
            // Keep per-core power channels and PPT limits out of the bounded pipe.
            if (sensor.SensorType == SensorType.Power)
            {
                if (source != "CPU" || (sensor.Name != "CPU Package" &&
                    sensor.Name != "Package" && sensor.Name != "CPU PPT"))
                    continue;
            }
            else if (sensor.SensorType != SensorType.Temperature && sensor.SensorType != SensorType.Fan)
                continue;
            float? value = sensor.Value;
            if (!value.HasValue || float.IsNaN(value.Value) || float.IsInfinity(value.Value))
                continue;
            if (sensor.SensorType == SensorType.Temperature && (value <= 0 || value > 150))
                continue;
            if (sensor.SensorType == SensorType.Fan && (value < 0 || value >= 65535))
                continue;
            if (sensor.SensorType == SensorType.Power && (value <= 0 || value > 5000))
                continue;
            if (frame.Length > 48000) break;
            if (frame.Length > 0) frame.Append('|');
            frame.Append(source).Append('\t').Append(Field(device.Name)).Append('\t')
                 .Append(Field(sensor.Identifier.ToString())).Append('\t')
                 .Append(sensor.SensorType).Append('\t').Append(Field(sensor.Name)).Append('\t')
                 .Append(value.Value.ToString("R", CultureInfo.InvariantCulture));
        }
        foreach (IHardware child in device.SubHardware) Read(child, source, frame);
    }
}
