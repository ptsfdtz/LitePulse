// Optional firmware telemetry. The single OEM worker owns the discovery cache.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Management;
using Microsoft.Win32;
using Emit = System.Action<string, string, string, string, double>;

internal static class Oem
{
    static readonly string vendor = Detect();
    internal static bool Supported { get { return vendor != null; } }

    internal static string Manufacturer(string name)
    {
        string first = name.Trim().ToUpperInvariant().Split(' ', ',')[0];
        if (first == "ASUS" || first == "ASUSTEK") return "asus";
        if (first == "HP" || first == "HEWLETT-PACKARD" || first == "COMPAQ" ||
            name.StartsWith("Hewlett Packard", StringComparison.OrdinalIgnoreCase)) return "hp";
        if (first == "DELL" || first == "ALIENWARE") return "dell";
        return null;
    }

    static string Detect()
    {
        const string bios = @"HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\BIOS";
        try
        {
            foreach (string key in new[] { "SystemManufacturer", "BaseBoardManufacturer" })
            {
                string id = Manufacturer(Registry.GetValue(bios, key, "") as string ?? "");
                if (id != null) return id;
            }
        }
        catch (Exception) { }
        return null;
    }

    // Only query the classes for this manufacturer. Back off separately so a
    // working ASUS notebook interface won't cause repeated ASUSHW lookups.
    static long atkRetry, hwRetry, numericRetry;
    internal static void Collect(Emit emit)
    {
        if (!Supported) return;
        if (vendor == "asus")
        {
            Query(@"root\wmi", "AsusAtkWmi_WMNB", ref atkRetry, row =>
                Atk((string)row["InstanceName"], Reader(row), emit));
            Query(@"root\wmi", "ASUSHW", ref hwRetry, row =>
                Hardware((string)row["InstanceName"], Reader(row), emit));
        }
        else if (vendor == "hp")
        {
            // The HP_BIOSSensor hierarchy includes non-numeric events. Its
            // numeric subclass includes HPBIOS_BIOSNumericSensor instances.
            Query(@"root\HP\InstrumentedBIOS", "HP_BIOSNumericSensor", ref numericRetry,
                row => Numeric("hp", Fields(row), emit));
        }
        else if (vendor == "dell")
            Query(@"root\dcim\sysman", "DCIM_NumericSensor", ref numericRetry,
                row => Numeric("dell", Fields(row), emit));
    }

    static void Query(string scope, string type, ref long retry, Func<ManagementObject, bool> sample)
    {
        if (Stopwatch.GetTimestamp() < retry) return;
        bool available = false;
        try
        {
            using (var search = new ManagementObjectSearcher(scope, "SELECT * FROM " + type))
            {
                search.Options.Timeout = TimeSpan.FromSeconds(2);
                using (var rows = search.Get())
                foreach (ManagementObject row in rows)
                using (row)
                {
                    try
                    {
                        if (scope == @"root\wmi" && Object.Equals(Fields(row).Field("Active"), false))
                            continue;
                        available |= sample(row);
                    }
                    catch (Exception) { /* Skip only this instance. */ }
                }
            }
        }
        catch (Exception) { /* Namespace absent, inaccessible or suspended. */ }
        if (!available) retry = Stopwatch.GetTimestamp() + 60 * Stopwatch.Frequency;
    }

    // Named properties vary across firmware revisions. Never let a missing
    // property, a boolean or an out-of-range uint become a 0 RPM reading.
    internal sealed class Data : Dictionary<string, object>
    {
        internal Data() : base(StringComparer.OrdinalIgnoreCase) { }
        internal object Field(string name)
        {
            object value;
            return TryGetValue(name, out value) ? value : null;
        }
        internal int? Number(string name)
        {
            object value = Field(name);
            if (value is uint && (uint)value > Int32.MaxValue) return null;
            if (value is uint || value is int || value is ushort || value is short || value is byte)
                return Convert.ToInt32(value, CultureInfo.InvariantCulture);
            return null;
        }
    }

    static Data Fields(ManagementBaseObject row)
    {
        var data = new Data();
        foreach (PropertyData p in row.Properties) data[p.Name] = p.Value;
        return data;
    }

    // HP CMI numeric sensor MOF (Linux hp-wmi-sensors.c), Dell Command |
    // Monitor Reference Guide, DCIM_NumericSensor. BaseUnits 19 means RPM
    // even on HP systems reporting SensorType 12 (Air Flow).
    internal static bool Numeric(string manufacturer, Data row, Emit emit)
    {
        bool hp = manufacturer == "hp";
        if (Object.Equals(row.Field("Active"), false)) return false;
        string current = row.Field("CurrentState") as string;
        if (String.Equals(current, "Not Present", StringComparison.OrdinalIgnoreCase) ||
            String.Equals(current, "Not Available", StringComparison.OrdinalIgnoreCase)) return false;
        object status = row.Field("OperationalStatus");
        var states = status as Array;
        if (states != null) status = states.Length == 0 ? null : states.GetValue(0);
        if (status != null)
        {
            int state = Convert.ToInt32(status, CultureInfo.InvariantCulture);
            if (state < 2 || state > 5) return false;
        }
        if (row.ContainsKey("RateUnits") && row.Number("RateUnits") != 0) return false;
        int? unit = row.Number("BaseUnits"), scale = row.Number("UnitModifier");
        int? raw = row.Number("CurrentReading");
        if (!scale.HasValue || scale < -9 || scale > 9 || !raw.HasValue ||
            raw < 0 || raw == 65535 || raw == Int32.MaxValue) return false;
        double value = raw.Value * Math.Pow(10, scale.Value);
        bool fan = unit == 19;
        if (unit == 3) value = (value - 32) / 1.8;
        else if (unit == 4) value -= 273.15;
        else if (unit != 2 && !fan) return false;
        if (!Valid(fan, value)) return false;
        string name = row.Field("ElementName") as string;
        if (String.IsNullOrWhiteSpace(name)) name = row.Field("Name") as string;
        string key = row.Field(hp ? "InstanceName" : "DeviceID") as string;
        if (String.IsNullOrWhiteSpace(name) || String.IsNullOrWhiteSpace(key)) return false;
        emit(hp ? "HP BIOS" : "Dell Command Monitor",
             "/oem/" + manufacturer + "/" + (hp ? Uri.EscapeDataString(key) : key),
             fan ? "Fan" : "Temperature", name.Trim(), value);
        return true;
    }

    static bool Valid(bool fan, double value)
    {
        return fan ? value >= 0 && value <= 20000 : value > 0 && value <= 125;
    }

    internal delegate Data Read(string method, string parameter, uint argument);

    static Read Reader(ManagementObject row)
    {
        return (method, parameter, argument) =>
        {
            try
            {
                using (var input = row.GetMethodParameters(method))
                {
                    if (parameter != null) input[parameter] = argument;
                    using (var output = row.InvokeMethod(method, input, null))
                    {
                        var result = Fields(output);
                        if (!Object.Equals(result.Field("ReturnValue"), false)) return result;
                    }
                }
            }
            catch (Exception) { /* Missing or temporarily unavailable channel. */ }
            return new Data();
        };
    }

    // ASUS notebook DSTS (device status), asus-wmi.h and G-Helper AsusACPI.
    // Presence bit 16 distinguishes a stopped fan from an absent device.
    static readonly uint[] devices = { 0x110013, 0x110014, 0x110031, 0x120094, 0x120097 };
    static readonly string[] labels = { "CPU Fan", "GPU Fan", "Mid Fan", "CPU Temperature", "GPU Temperature" };
    internal static bool Atk(string instance, Read read, Emit emit)
    {
        if (String.IsNullOrWhiteSpace(instance)) return false;
        string prefix = "/oem/asus/atk/" + Uri.EscapeDataString(instance) + "/";
        bool found = false;
        for (int i = 0; i < devices.Length; i++)
        {
            int status = read("DSTS", "Device_ID", devices[i]).Number("device_status") ?? 0;
            if ((status & 0x10000) == 0 || status < 0) continue;
            bool fan = i < 3;
            int raw = status & 0xffff;
            if (fan ? raw > 120 : !Valid(false, raw)) continue;
            emit("ASUS ATK", prefix + devices[i].ToString("x", CultureInfo.InvariantCulture),
                 fan ? "Fan" : "Temperature", labels[i], fan ? raw * 100 : raw);
            found = true;
        }
        return found;
    }

    // ASUSHW v2+ is a separate interface found on some ASUS motherboards.
    // Query metadata once. sensor_update_buffer refreshes a source's sensor
    // snapshot before the reads, as documented by the asus_wmi_sensors driver.
    sealed class Channel
    {
        internal uint Index, Source;
        internal bool Fan;
        internal string Label;
    }
    static readonly Dictionary<string, List<Channel>> inventory = new Dictionary<string, List<Channel>>();

    internal static bool Hardware(string instance, Read read, Emit emit)
    {
        if (String.IsNullOrWhiteSpace(instance)) return false;
        List<Channel> channels;
        if (!inventory.TryGetValue(instance, out channels))
        {
            if ((read("sensor_get_version", null, 0).Number("Data") ?? 0) < 2) return false;
            int count = read("sensor_get_number", null, 0).Number("Data") ?? 0;
            if (count < 1 || count > 256) return false;
            channels = new List<Channel>();
            for (uint index = 0; index < count; index++)
            {
                var info = read("sensor_get_info", "Index", index);
                int? source = info.Number("Source"), type = info.Number("Type"), format = info.Number("Data_Type");
                string label = info.Field("Name") as string;
                if ((source != 1 && source != 2) || (type != 1 && type != 2) ||
                    (format != 0 && format != 1) || String.IsNullOrWhiteSpace(label)) continue;
                if (type == 2 && label.IndexOf("pump", StringComparison.OrdinalIgnoreCase) >= 0) continue;
                channels.Add(new Channel { Index = index, Source = (uint)source.Value,
                    Fan = type == 2, Label = label.Trim() });
            }
            if (channels.Count == 0) return false;
            inventory[instance] = channels;
        }
        bool found = false;
        string prefix = "/oem/asus/hw/" + Uri.EscapeDataString(instance) + "/";
        foreach (var group in channels.GroupBy(c => c.Source))
        {
            if (read("sensor_update_buffer", "Source", group.Key).Number("Data") != 0) continue;
            foreach (var channel in group)
            {
                int? raw = read("sensor_get_value", "Index", channel.Index).Number("Data");
                if (!raw.HasValue || !Valid(channel.Fan, raw.Value)) continue;
                emit("ASUS ASUSHW", prefix + channel.Index.ToString(CultureInfo.InvariantCulture),
                     channel.Fan ? "Fan" : "Temperature", channel.Label, raw.Value);
                found = true;
            }
        }
        if (!found) inventory.Remove(instance);
        return found;
    }
}
