// Hardware helper for Task Manager: reads sensors and drives fan controls
// through LibreHardwareMonitorLib. Talks line-based over stdin/stdout:
//   poll                   -> one JSON line with every sensor and control
//   set <controlId> <pct>  -> set a control to a fixed software value
//   default <controlId>    -> hand a control back to the BIOS/driver
//   quit (or stdin closes) -> restore every control, close, exit
// Written for the C# 5 compiler that ships with .NET Framework 4.x.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using LibreHardwareMonitor.Hardware;

static class HwHelper
{
    static readonly Dictionary<string, IControl> Touched = new Dictionary<string, IControl>();

    static int Main()
    {
        // Built as a windowless program: there is no console, so setting
        // Console.OutputEncoding would throw. Write UTF-8 to the stdout pipe directly.
        Console.SetOut(new System.IO.StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)));
        Console.SetIn(new System.IO.StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false)));
        var computer = new Computer
        {
            IsCpuEnabled = true,
            IsGpuEnabled = true,
            IsMotherboardEnabled = true,
            IsControllerEnabled = true,
            IsStorageEnabled = true,
            IsMemoryEnabled = true
        };
        try
        {
            computer.Open();
        }
        catch (Exception e)
        {
            Emit("{\"error\":" + Str("Could not open hardware: " + e.Message) + "}");
            return 1;
        }
        Emit("{\"ready\":true}");
        try
        {
            string line;
            while ((line = Console.ReadLine()) != null)
            {
                var parts = line.Trim().Split(' ');
                try
                {
                    switch (parts[0])
                    {
                        case "poll": Emit(Poll(computer)); break;
                        case "set": Set(computer, parts[1], float.Parse(parts[2], CultureInfo.InvariantCulture)); Emit("{\"ok\":true}"); break;
                        case "default": Default(computer, parts[1]); Emit("{\"ok\":true}"); break;
                        case "quit": return 0;
                        default: Emit("{\"error\":" + Str("unknown command") + "}"); break;
                    }
                }
                catch (Exception e)
                {
                    Emit("{\"error\":" + Str(e.Message) + "}");
                }
            }
        }
        finally
        {
            // Never leave a fan stuck at a manual speed.
            foreach (var c in Touched.Values)
            {
                try { c.SetDefault(); } catch { }
            }
            computer.Close();
        }
        return 0;
    }

    static void Emit(string json)
    {
        Console.Out.Write(json);
        Console.Out.Write('\n');
        Console.Out.Flush();
    }

    static IEnumerable<IHardware> All(IComputer computer)
    {
        foreach (var hw in computer.Hardware)
        {
            yield return hw;
            foreach (var sub in hw.SubHardware) yield return sub;
        }
    }

    static IControl FindControl(IComputer computer, string id)
    {
        foreach (var hw in All(computer))
            foreach (var s in hw.Sensors)
                if (s.Control != null && s.Identifier.ToString() == id) return s.Control;
        throw new ArgumentException("No such control: " + id);
    }

    static void Set(IComputer computer, string id, float value)
    {
        var c = FindControl(computer, id);
        value = Math.Max(c.MinSoftwareValue, Math.Min(c.MaxSoftwareValue, value));
        c.SetSoftware(value);
        Touched[id] = c;
    }

    static void Default(IComputer computer, string id)
    {
        var c = FindControl(computer, id);
        c.SetDefault();
        Touched.Remove(id);
    }

    static string Poll(IComputer computer)
    {
        var sb = new StringBuilder("{\"hardware\":[");
        bool firstHw = true;
        foreach (var hw in All(computer))
        {
            try { hw.Update(); } catch { }
            if (!firstHw) sb.Append(',');
            firstHw = false;
            sb.Append("{\"id\":").Append(Str(hw.Identifier.ToString()))
              .Append(",\"name\":").Append(Str(hw.Name))
              .Append(",\"type\":").Append(Str(hw.HardwareType.ToString()))
              .Append(",\"sensors\":[");
            bool first = true;
            foreach (var s in hw.Sensors)
            {
                if (!first) sb.Append(',');
                first = false;
                sb.Append("{\"id\":").Append(Str(s.Identifier.ToString()))
                  .Append(",\"name\":").Append(Str(s.Name))
                  .Append(",\"type\":").Append(Str(s.SensorType.ToString()))
                  .Append(",\"value\":").Append(Num(s.Value))
                  .Append(",\"min\":").Append(Num(s.Min))
                  .Append(",\"max\":").Append(Num(s.Max));
                if (s.Control != null)
                {
                    var c = s.Control;
                    sb.Append(",\"control\":{\"mode\":").Append(Str(c.ControlMode.ToString()))
                      .Append(",\"software\":").Append(Num(c.SoftwareValue))
                      .Append(",\"minValue\":").Append(Num(c.MinSoftwareValue))
                      .Append(",\"maxValue\":").Append(Num(c.MaxSoftwareValue))
                      .Append('}');
                }
                sb.Append('}');
            }
            sb.Append("]}");
        }
        return sb.Append("]}").ToString();
    }

    static string Num(float? v)
    {
        if (!v.HasValue || float.IsNaN(v.Value) || float.IsInfinity(v.Value)) return "null";
        return v.Value.ToString("R", CultureInfo.InvariantCulture);
    }

    static string Num(float v)
    {
        return Num((float?)v);
    }

    static string Str(string s)
    {
        if (s == null) return "null";
        var sb = new StringBuilder("\"");
        foreach (var ch in s)
        {
            switch (ch)
            {
                case '"': sb.Append("\\\""); break;
                case '\\': sb.Append("\\\\"); break;
                case '\n': sb.Append("\\n"); break;
                case '\r': sb.Append("\\r"); break;
                case '\t': sb.Append("\\t"); break;
                default:
                    if (ch < 0x20) sb.Append("\\u").Append(((int)ch).ToString("x4"));
                    else sb.Append(ch);
                    break;
            }
        }
        return sb.Append('"').ToString();
    }
}
