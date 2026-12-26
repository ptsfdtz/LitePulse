// ESIF and ACPI thermal zones can be present on laptops from any vendor.
using System;
using System.Diagnostics;
using System.Globalization;
using System.Management;
using System.Text;
using Microsoft.Win32;

internal static class IntelZones
{
    const string Wmi = @"root\wmi";
    const string VerifiedDevice = @"PCI\VEN_8086&DEV_461D&SUBSYS_381317AA&";
    static readonly string[] Participants = { "CPU Near", "DGPU Near", "Thermistor Environment", "CPU DTS", "GPU DTS" };
    static readonly Lazy<bool> KnownOrder = new Lazy<bool>(HasNearZones);
    static readonly NearCheck Check = new NearCheck();
    static long retryAcpi, retryEsif;

    internal static double? Celsius(uint raw, bool esif)
    {
        // ACPI _TMP and the ESIF WMI schema specify tenths of Kelvin.
        // Some ESIF drivers (including the 82TF) already report whole Celsius.
        if (esif && raw >= 1 && raw <= 125) return raw;
        // 2731/2732 are common placeholder values for a disconnected zone.
        if (raw <= 2732 || raw > 3981) return null;
        return (raw - 2731.5) / 10.0;
    }

    internal static string ZoneId(bool esif, string instance)
    {
        // WMI's instance key is independent of enumeration order. Preserve it
        // for manual mappings, even if a firmware label is missing or repeated.
        return (esif ? "/intel-esif/" : "/acpi/") + instance.Replace('\\', '/').ToLowerInvariant();
    }

    static string Label(ManagementObject row)
    {
        foreach (string key in new[] { "Name", "Description", "Caption" })
        {
            try
            {
                string label = row[key] as string;
                if (!String.IsNullOrWhiteSpace(label)) return label.Trim();
            }
            catch (ManagementException) { /* Optional field on this provider. */ }
        }
        return null;
    }

    internal static string ZoneName(bool esif, string instance, string label)
    {
        if (!String.IsNullOrWhiteSpace(label)) return label;
        int split = instance.LastIndexOf('_'), n;
        if (split > 0 && Int32.TryParse(instance.Substring(split + 1), out n) && n >= 0)
        {
            if (esif) return "ESIF Zone #" + n.ToString(CultureInfo.InvariantCulture);
            instance = instance.Substring(0, split);
        }
        return instance.Substring(instance.LastIndexOf('\\') + 1);
    }

    static void Read(bool esif, Action<string, string, string, string, double> emit)
    {
        string queryText = esif ? "SELECT * FROM EsifDeviceInformation" :
            "SELECT Active, InstanceName, CurrentTemperature FROM MSAcpi_ThermalZoneTemperature";
        var verified = new double?[Participants.Length];
        string device = null;
        bool unambiguous = esif && KnownOrder.Value;
        using (var query = new ManagementObjectSearcher(Wmi, queryText)
            { Options = { Timeout = TimeSpan.FromSeconds(2) } })
        using (var rows = query.Get())
            foreach (ManagementObject row in rows)
            using (row)
            try
            {
                if (!Object.Equals(row["Active"], true)) continue;
                string name = row["InstanceName"] as string;
                object raw = row[esif ? "Temperature" : "CurrentTemperature"];
                if (String.IsNullOrWhiteSpace(name) || !(raw is uint)) continue;
                double? value = Celsius((uint)raw, esif);
                if (!value.HasValue) continue;
                string label = esif ? Label(row) : null;
                emit(esif ? "Intel ESIF" : "ACPI", ZoneId(esif, name), "Temperature",
                     ZoneName(esif, name, label), value.Value);

                // Only this confirmed, anonymous device has a positional mapping.
                if (!unambiguous || !name.StartsWith(VerifiedDevice, StringComparison.OrdinalIgnoreCase)) continue;
                int split = name.LastIndexOf('_'), index;
                if (split <= 0 || !Int32.TryParse(name.Substring(split + 1), out index) ||
                    index < 0 || index >= verified.Length) continue;
                string prefix = name.Substring(0, split);
                if (device == null) device = prefix;
                if (device != prefix || verified[index].HasValue ||
                    (label != null && !label.Equals(Participants[index], StringComparison.OrdinalIgnoreCase)))
                    unambiguous = false;
                verified[index] = value;
            }
            catch (ManagementException) { unambiguous = false; }

        if (!esif) return;
        if (!unambiguous || device == null) { Check.Reset(); return; }
        if (!Check.Accept(Legion.Current(), verified[3], verified[4])) return;
        if (verified[0].HasValue)
            emit("Lenovo Legion", "/legion/near/0", "Temperature", "CPU Near", verified[0].Value);
        if (verified[1].HasValue)
            emit("Lenovo Legion", "/legion/near/1", "Temperature", "DGPU Near", verified[1].Value);
    }

    internal static void Collect(Action<string, string, string, string, double> emit)
    {
        // Avoid polling an absent class each second when the other one works.
        if (Stopwatch.GetTimestamp() >= retryEsif)
        {
            try { Read(true, emit); }
            catch (Exception) { Check.Reset(); retryEsif = Stopwatch.GetTimestamp() + 30 * Stopwatch.Frequency; }
        }
        if (Stopwatch.GetTimestamp() >= retryAcpi)
        {
            try { Read(false, emit); }
            catch (Exception) { retryAcpi = Stopwatch.GetTimestamp() + 30 * Stopwatch.Frequency; }
        }
    }

    internal sealed class NearCheck
    {
        Legion.Sample last;
        internal void Reset() { last = null; }
        internal bool Accept(Legion.Sample sample, double? cpu, double? gpu)
        {
            // Require two distinct readings with both reference channels.
            if (!cpu.HasValue || !gpu.HasValue || !sample.Cpu.HasValue || !sample.Gpu.HasValue ||
                Math.Abs(cpu.Value - sample.Cpu.Value) > 3 || Math.Abs(gpu.Value - sample.Gpu.Value) > 2)
            {
                Reset();
                return false;
            }
            bool ok = last != null && last != sample;
            last = sample;
            return ok;
        }
    }

    // Confirm the actual SEN1..5 _UID and UTF-16 _STR buffers in this
    // platform's DPTF table. This is a signature check, never executing AML.
    internal static bool HasLabels(byte[] table)
    {
        if (table == null) return false;
        Encoding bytes = Encoding.GetEncoding(28591);
        string aml = bytes.GetString(table);
        int offset = 0;
        for (int i = 0; i < Participants.Length; i++)
        {
            string sen = "SEN" + (i + 1).ToString(CultureInfo.InvariantCulture);
            string uid = sen + "\b_UID\r" + sen + "\0";
            int pos = aml.IndexOf(uid, offset, StringComparison.Ordinal);
            if (pos < 0 || aml.IndexOf(uid, pos + uid.Length, StringComparison.Ordinal) >= 0) return false;
            byte[] text = Encoding.Unicode.GetBytes(Participants[i] + "\0");
            string label = "\b_STR\x11" + (char)(text.Length + 3) + "\x0a" + (char)text.Length + bytes.GetString(text);
            int start = aml.IndexOf(label, pos, StringComparison.Ordinal);
            if (start < 0 || start - pos > 96) return false;
            offset = start + label.Length;
        }
        return true;
    }

    internal static bool HasNearZones()
    {
        try
        {
            const string bios = @"HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\BIOS";
            if (Registry.GetValue(bios, "SystemProductName", "") as string != "82TF") return false;
            const string devices = @"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\ipf_acpi\Enum";
            for (int i = 1; i <= 5; i++)
            {
                string index = i.ToString(CultureInfo.InvariantCulture);
                if (Registry.GetValue(devices, index, "") as string != @"ACPI\INTC1046\SEN" + index) return false;
            }
            using (var acpi = Registry.LocalMachine.OpenSubKey(@"HARDWARE\ACPI"))
            {
                foreach (string table in acpi.GetSubKeyNames())
                {
                    if (!table.StartsWith("SSD", StringComparison.OrdinalIgnoreCase)) continue;
                    using (var dptf = acpi.OpenSubKey(table + @"\LENOVO\DptfTabl"))
                    {
                        if (dptf == null) continue;
                        foreach (string rev in dptf.GetSubKeyNames())
                            using (var key = dptf.OpenSubKey(rev))
                                if (HasLabels(key.GetValue("00000000") as byte[])) return true;
                    }
                }
            }
        }
        catch (Exception) { /* An unknown layout remains available as generic zones. */ }
        return false;
    }
}
