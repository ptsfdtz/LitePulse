// Read only Lenovo WMI telemetry. No EC access or changes to thermal policy.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Management;
using Microsoft.Win32;

internal static class Legion
{
    const string Wmi = @"root\wmi";
    const string Bios = @"HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\BIOS";

    // Fan endpoint pairs and capability IDs follow LenovoLegionToolkit
    // (LenovoLegionToolkit-Team, ab16eb1, SensorsController.cs and Enums.cs).
    const uint CpuRpm = 0x04030001, GpuRpm = 0x04030002;
    const uint SystemRpm = 0x04030004, ExtraSystemRpm = 0x04030005;
    const uint BoardTemp = 0x05010000, CpuTemp = 0x05040000, GpuTemp = 0x05050000;

    [Flags]
    internal enum Profile
    {
        None = 0, CpuFan = 1, GpuFan = 2, BothFans = 3,
        Dts = 4, Board = 8, FanMethod = 16, SystemFan = 32, ExtraSystemFan = 64
    }

    internal sealed class Sample
    {
        internal int? CpuFan, GpuFan, SystemFan, ExtraSystemFan, Cpu, Gpu, Board;
    }

    internal static Profile Match(HashSet<Tuple<int, int>> table)
    {
        // Multiple curves can describe the same (fan, sensor) endpoint.
        Func<int, int, bool> has = (fan, sensor) => table.Contains(Tuple.Create(fan, sensor));
        if (has(2, 5))
        {
            // Each system fan requires its own endpoint in the selected profile.
            const Profile board = Profile.BothFans | Profile.Dts | Profile.Board;
            if (has(1, 4) && (has(4, 1) || has(5, 5)))
            {
                Profile result = board;
                if (has(4, 1)) result |= Profile.SystemFan;
                if (has(5, 5)) result |= Profile.ExtraSystemFan;
                return result;
            }
            if (has(1, 1) && has(4, 4)) return board | Profile.SystemFan;
            if (has(1, 1) && has(1, 4)) return board;
            if (has(1, 4)) return Profile.BothFans | Profile.Dts;
        }
        if ((has(0, 3) && has(1, 4)) || (has(0, 0) && has(1, 0)))
            return Profile.BothFans | Profile.Dts | Profile.FanMethod;
        return Profile.None;
    }

    internal static Profile TestChannels(uint[] ids)
    {
        Profile fans = Profile.None;
        if (ids == null) return fans;
        if (Array.IndexOf(ids, 1u) >= 0) fans |= Profile.CpuFan;
        if (Array.IndexOf(ids, 2u) >= 0) fans |= Profile.GpuFan;
        return fans;
    }

    static ManagementObjectSearcher Query(string text)
    {
        return new ManagementObjectSearcher(Wmi, text) { Options = { Timeout = TimeSpan.FromSeconds(2) } };
    }

    static Profile Detect()
    {
        if (!String.Equals(Registry.GetValue(Bios, "SystemManufacturer", "") as string,
                           "LENOVO", StringComparison.OrdinalIgnoreCase)) return Profile.None;
        try
        {
            var table = new HashSet<Tuple<int, int>>();
            using (var query = Query("SELECT Active, Fan_Id, Sensor_ID FROM LENOVO_FAN_TABLE_DATA"))
            using (var rows = query.Get())
                foreach (ManagementObject row in rows)
                using (row)
                {
                    if (!Object.Equals(row["Active"], true) || row["Fan_Id"] == null ||
                        row["Sensor_ID"] == null) continue;
                    table.Add(Tuple.Create(Convert.ToInt32(row["Fan_Id"]), Convert.ToInt32(row["Sensor_ID"])));
                }
            Profile found = Match(table);
            if (found != Profile.None) return found;
        }
        catch (Exception) { /* Some models only expose the test data table. */ }

        // This is a read-only descriptor table. Never initiate a fan test.
        Profile fans = Profile.None;
        using (var query = Query("SELECT * FROM LENOVO_FAN_TEST_DATA"))
        using (var rows = query.Get())
            foreach (ManagementObject row in rows)
            using (row)
            {
                if (Object.Equals(row["Active"], true)) fans |= TestChannels(row["FanId"] as uint[]);
            }
        return fans;
    }

    internal static int? Valid(object raw, bool fan)
    {
        if (!(raw is byte || raw is ushort || raw is uint || raw is short || raw is int)) return null;
        long n = Convert.ToInt64(raw);
        if (fan ? n < 0 || n > 20000 : n < 1 || n > 125) return null;
        return (int)n;
    }

    static int? Read(ManagementObject provider, bool fan, byte id, uint capability)
    {
        try
        {
            bool legacy = capability == 0;
            string method = legacy ? (fan ? "Fan_GetCurrentFanSpeed" : "Fan_GetCurrentSensorTemperature")
                                   : "GetFeatureValue";
            using (var input = provider.GetMethodParameters(method))
            {
                if (legacy) input[fan ? "FanID" : "SensorID"] = id;
                else input["IDs"] = capability;
                using (var result = provider.InvokeMethod(method, input, null))
                {
                    // The 82TF provider returns just the named OUT parameter.
                    // Looking up ReturnValue directly throws when absent.
                    foreach (PropertyData field in result.Properties)
                        if (field.Name == "ReturnValue" && Object.Equals(field.Value, false)) return null;
                    return Valid(result[legacy ? (fan ? "CurrentFanSpeed" : "CurrentSensorTemperature")
                                               : "Value"], fan);
                }
            }
        }
        catch (Exception) { return null; }
    }

    internal static void ReadSystemFans(Profile profile, Sample sample, Func<uint, int?> read)
    {
        if ((profile & Profile.SystemFan) != 0) sample.SystemFan = read(SystemRpm);
        if ((profile & Profile.ExtraSystemFan) != 0) sample.ExtraSystemFan = read(ExtraSystemRpm);
    }

    static Sample ReadSample(Profile profile)
    {
        var sample = new Sample();
        if (profile == Profile.None) return sample;
        bool legacy = (profile & Profile.FanMethod) != 0;
        string providerClass = legacy ? "LENOVO_FAN_METHOD" : "LENOVO_OTHER_METHOD";
        using (var query = Query("SELECT * FROM " + providerClass))
        using (var rows = query.Get())
            foreach (ManagementObject provider in rows)
            using (provider)
            {
                if (!Object.Equals(provider["Active"], true)) continue;
                if ((profile & Profile.CpuFan) != 0)
                    sample.CpuFan = Read(provider, true, 0, legacy ? 0 : CpuRpm);
                if ((profile & Profile.GpuFan) != 0)
                    sample.GpuFan = Read(provider, true, 1, legacy ? 0 : GpuRpm);
                if (!legacy) ReadSystemFans(profile, sample, capability => Read(provider, true, 0, capability));
                if ((profile & Profile.Dts) != 0)
                {
                    sample.Cpu = Read(provider, false, 3, legacy ? 0 : CpuTemp);
                    sample.Gpu = Read(provider, false, 4, legacy ? 0 : GpuTemp);
                }
                if ((profile & Profile.Board) != 0) sample.Board = Read(provider, false, 0, BoardTemp);
                break;
            }
        return sample;
    }

    static readonly object Gate = new object();
    static Profile detected;
    static Sample latest;
    static long timestamp;

    // The switchable ESIF provider may request reference temperatures first.
    // Keep a sample briefly so parallel collectors do not query the EC twice.
    internal static Sample Current()
    {
        lock (Gate)
        {
            if (latest != null && Stopwatch.GetTimestamp() - timestamp < Stopwatch.Frequency / 2)
                return latest;
            try
            {
                if (detected == Profile.None) detected = Detect();
                latest = ReadSample(detected);
            }
            catch (Exception)
            {
                detected = Profile.None;
                latest = new Sample();
            }
            timestamp = Stopwatch.GetTimestamp();
            return latest;
        }
    }

    internal static void Collect(Action<string, string, string, string, double> emit)
    {
        Emit(Current(), emit);
    }

    internal static void Emit(Sample s, Action<string, string, string, string, double> emit)
    {
        const string source = "Lenovo Legion";
        if (s.CpuFan.HasValue) emit(source, "/legion/fan/0", "Fan", "CPU Fan", s.CpuFan.Value);
        if (s.GpuFan.HasValue) emit(source, "/legion/fan/1", "Fan", "GPU Fan", s.GpuFan.Value);
        if (s.SystemFan.HasValue) emit(source, "/legion/fan/4", "Fan", "System Fan #1", s.SystemFan.Value);
        if (s.ExtraSystemFan.HasValue) emit(source, "/legion/fan/5", "Fan", "System Fan #2", s.ExtraSystemFan.Value);
        if (s.Cpu.HasValue) emit(source, "/legion/dts/0", "Temperature", "CPU DTS", s.Cpu.Value);
        if (s.Gpu.HasValue) emit(source, "/legion/dts/1", "Temperature", "GPU DTS", s.Gpu.Value);
        if (s.Board.HasValue)
            emit(source, "/legion/temperature/board", "Temperature", "Motherboard", s.Board.Value);
    }
}
