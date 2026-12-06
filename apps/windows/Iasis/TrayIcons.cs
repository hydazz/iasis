using System.Drawing;
using System.Drawing.Drawing2D;
using System.Globalization;
using Iasis.Devices;
using Microsoft.Win32;

namespace Iasis;

/// Notification-area icons drawn from the macOS menu bar glyph, in the taskbar's text colour.
internal static class TrayIcons
{
    /// The plug and cable from apps/macos/Iasis/Assets.xcassets/MenuBar.imageset/iasis.svg, in a 19 by 18 box.
    private const string Glyph =
        "M4.2 3V1.45Q4.2 1 4.65 1H6.75Q7.2 1 7.2 1.45V3ZM4.05 4H7.35Q8 4 8 4.65V10.25Q8 10.9 7.35 10.9H6.6V12.15" +
        "C6.6 14.2 7.6 15.3 9.35 15.3C11 15.3 12.2 13.95 13.28 11.9L14.55 9.48L16.15 10.32L14.88 12.74" +
        "C13.39 15.58 11.84 17.1 9.35 17.1C6.45 17.1 4.8 15.25 4.8 12.15V10.9H4.05Q3.4 10.9 3.4 10.25V4.65Q3.4 4 4.05 4Z";

    private static readonly Dictionary<(TrayStatus, bool), Icon> Cache = [];

    public static bool LightTaskbar
    {
        get
        {
            using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            return key?.GetValue("SystemUsesLightTheme") is int light && light != 0;
        }
    }

    public static Icon For(TrayStatus status, bool lightTaskbar)
    {
        if (Cache.TryGetValue((status, lightTaskbar), out var cached))
        {
            return cached;
        }
        var size = (int)Math.Round(16 * Native.GetDpiForSystem() / 96.0);
        using var bitmap = new Bitmap(size, size, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
        using (var graphics = Graphics.FromImage(bitmap))
        {
            graphics.SmoothingMode = SmoothingMode.AntiAlias;
            graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
            var scale = size / 19f;
            graphics.TranslateTransform(0, (size - 18 * scale) / 2);
            graphics.ScaleTransform(scale, scale);
            var ink = lightTaskbar ? Color.Black : Color.White;
            using (var glyph = Path(Glyph))
            using (var brush = new SolidBrush(status == TrayStatus.Offline ? Color.FromArgb(107, ink) : ink))
            {
                graphics.FillPath(brush, glyph);
            }
            var corner = new RectangleF(10.5f, 6.5f, 8.5f, 8.5f);
            if (status is TrayStatus.Busy or TrayStatus.Fault)
            {
                graphics.CompositingMode = CompositingMode.SourceCopy;
                using (var clear = new SolidBrush(Color.Transparent))
                {
                    graphics.FillEllipse(clear, RectangleF.Inflate(corner, 1, 1));
                }
                graphics.CompositingMode = CompositingMode.SourceOver;
            }
            if (status == TrayStatus.Busy)
            {
                using var pen = new Pen(ink, 1.5f) { StartCap = LineCap.Round };
                var ring = RectangleF.Inflate(corner, -1, -1);
                graphics.DrawArc(pen, ring, -60, 280);
                var end = new PointF(ring.X + ring.Width / 2 + ring.Width / 2 * MathF.Cos(-60 * MathF.PI / 180),
                    ring.Y + ring.Height / 2 + ring.Height / 2 * MathF.Sin(-60 * MathF.PI / 180));
                using var head = new SolidBrush(ink);
                graphics.FillPolygon(head, [new PointF(end.X - 2.4f, end.Y - 1.6f), new PointF(end.X + 1.6f, end.Y - 2.2f), new PointF(end.X + 0.6f, end.Y + 1.8f)]);
            }
            else if (status == TrayStatus.Fault)
            {
                using (var red = new SolidBrush(Color.FromArgb(0xE8, 0x11, 0x23)))
                {
                    graphics.FillEllipse(red, corner);
                }
                using var white = new Pen(Color.White, 1.4f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
                var middle = corner.X + corner.Width / 2;
                graphics.DrawLine(white, middle, corner.Y + 2f, middle, corner.Y + 4.9f);
                graphics.DrawLine(white, middle, corner.Y + 6.6f, middle, corner.Y + 6.7f);
            }
        }
        var icon = Icon.FromHandle(bitmap.GetHicon());
        Cache[(status, lightTaskbar)] = icon;
        return icon;
    }

    /// Reads the absolute M, L, H, V, C, Q and Z commands the glyph uses.
    private static GraphicsPath Path(string data)
    {
        var path = new GraphicsPath(FillMode.Winding);
        var tokens = Tokens(data).ToList();
        var index = 0;
        var command = 'M';
        PointF current = default, start = default;
        float Number() => float.Parse(tokens[index++], CultureInfo.InvariantCulture);
        PointF Point() => new(Number(), Number());
        while (index < tokens.Count)
        {
            if (char.IsLetter(tokens[index][0]))
            {
                command = tokens[index++][0];
            }
            switch (command)
            {
                case 'M':
                    path.StartFigure();
                    current = start = Point();
                    command = 'L';
                    break;
                case 'L':
                    var line = Point();
                    path.AddLine(current, line);
                    current = line;
                    break;
                case 'H':
                    var across = new PointF(Number(), current.Y);
                    path.AddLine(current, across);
                    current = across;
                    break;
                case 'V':
                    var down = new PointF(current.X, Number());
                    path.AddLine(current, down);
                    current = down;
                    break;
                case 'C':
                    var (first, second, end) = (Point(), Point(), Point());
                    path.AddBezier(current, first, second, end);
                    current = end;
                    break;
                case 'Q':
                    var (control, to) = (Point(), Point());
                    path.AddBezier(
                        current,
                        new PointF(current.X + 2f / 3 * (control.X - current.X), current.Y + 2f / 3 * (control.Y - current.Y)),
                        new PointF(to.X + 2f / 3 * (control.X - to.X), to.Y + 2f / 3 * (control.Y - to.Y)),
                        to);
                    current = to;
                    break;
                case 'Z':
                    path.CloseFigure();
                    current = start;
                    break;
                default:
                    throw new FormatException($"Unsupported path command {command}.");
            }
        }
        return path;
    }

    private static IEnumerable<string> Tokens(string data)
    {
        var token = new System.Text.StringBuilder();
        foreach (var character in data)
        {
            if (char.IsLetter(character) || character is ' ' or ',' || (character == '-' && token.Length > 0))
            {
                if (token.Length > 0)
                {
                    yield return token.ToString();
                    token.Clear();
                }
                if (char.IsLetter(character))
                {
                    yield return character.ToString();
                }
                else if (character == '-')
                {
                    token.Append(character);
                }
            }
            else
            {
                token.Append(character);
            }
        }
        if (token.Length > 0)
        {
            yield return token.ToString();
        }
    }
}
