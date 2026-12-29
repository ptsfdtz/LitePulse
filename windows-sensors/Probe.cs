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
            if (args[0] != "pawnio" && args[0] != "hawk" && args[0] != "check" && args[0] != "pawnio-test") return 2;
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
        var providers = mode == "pawnio-test" ? new Provider[0] : new[] {
            new Provider("Lenovo sensors", Legion.Collect),
            new Provider("OEM sensors", Oem.Collect),
            new Provider("Thermal zones", IntelZones.Collect)
        };
        bool opened = false;
        try
        {
            // Firmware sources can still work if the hardware driver is unavailable.
            try { pc.Open(); opened = true; }
            catch (Exception e) { Console.Error.WriteLine(e.Message); }
            for (int empty = 0; empty < 10; )
            {
                var frame = new StringBuilder();
                var details = mode == "pawnio-test" ? null : new StringBuilder();
                if (opened)
                {
                    foreach (IHardware device in pc.Hardware)
                    {
                        try { Read(device, device.HardwareType == HardwareType.Cpu ? "CPU" : "Board", frame, details); }
                        catch (Exception e) { Console.Error.WriteLine(e.Message); }
                    }
                }
                foreach (var provider in providers) provider.AppendTo(frame);
                // Supplemental channels must never crowd temperatures, RPM
                // or a late OEM provider out of the bounded pipe.
                if (details != null && details.Length > 0 && frame.Length + details.Length < 60000)
                {
                    if (frame.Length > 0) frame.Append('|');
                    frame.Append(details);
                }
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

    static void Read(IHardware device, string source, StringBuilder frame, StringBuilder details)
    {
        device.Update();
        foreach (ISensor sensor in device.Sensors)
        {
            var type = sensor.SensorType;
            bool package = type == SensorType.Power && source == "CPU" &&
                (sensor.Name == "CPU Package" || sensor.Name == "Package" || sensor.Name == "CPU PPT");
            bool primary = package || type == SensorType.Temperature || type == SensorType.Fan;
            if (!primary && type != SensorType.Power && type != SensorType.Voltage &&
                type != SensorType.Current && type != SensorType.Clock && type != SensorType.Control)
                continue;
            var target = primary ? frame : details;
            if (target == null || target.Length > (primary ? 32000 : 16000)) continue;
            float? value = sensor.Value;
            if (!value.HasValue || float.IsNaN(value.Value) || float.IsInfinity(value.Value))
                continue;
            if (type == SensorType.Temperature && (value <= 0 || value > 150))
                continue;
            if (type == SensorType.Fan && (value < 0 || value >= 65535))
                continue;
            if (type == SensorType.Power && (value < 0 || value > 5000 || (package && value == 0)))
                continue;
            string id = sensor.Identifier.ToString();
            if (!Provider.ValidField(device.Name) || !Provider.ValidField(id) ||
                !Provider.ValidField(sensor.Name)) continue;
            if (target.Length > 0) target.Append('|');
            target.Append(source).Append('\t').Append(device.Name).Append('\t')
                 .Append(id).Append('\t')
                 .Append(type).Append('\t').Append(sensor.Name).Append('\t')
                 .Append(value.Value.ToString("R", CultureInfo.InvariantCulture));
        }
        foreach (IHardware child in device.SubHardware) Read(child, source, frame, details);
    }
}
