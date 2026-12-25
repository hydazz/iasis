using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Iasis;

/// Segoe Fluent Icons code points. Where Segoe has no likeness of the macOS symbol, the code
/// point is Lucide's, and Assets/Lucide.ttf holds only those.
internal static class Glyphs
{
    public const string Restore = "\uE777";
    public const string Revive = "\uE5D6";
    public const string Dfu = "\uE950";
    public const string Restart = "\uE72C";
    public const string AdvanceSetup = "\uE774";
    public const string More = "\uE712";
    public const string Activity = "\uE81C";
    public const string Add = "\uE710";
    public const string Remove = "\uE738";
    public const string Check = "\uE73E";
    public const string Settings = "\uE713";
    public const string Lights = "\uEA80";
    public const string Report = "\uE9F9";
    public const string About = "\uE946";
    public const string Download = "\uE896";
    /// A cable end, for a USB connection.
    public const string Usb = "\uECF0";
    public const string Unplugged = "\uE45D";
    public const string Plug = "\uE37F";
    public const string Bolt = "\uE945";
    public const string PowerOff = "\uE1B5";
    public const string Label = "\uE8EC";
    public const string Warning = "\uE7BA";
    public const string Info = "\uE946";
    public const string Cancel = "\uE084";
    public const string Failed = "\uEB90";
    public const string Complete = "\uEC61";
    public const string Exclamation = "\uE783";
    public const string Pending = "\uEA3A";
    public const string Skipped = "\uE07E";
    public const string Unknown = "\uE9CE";
    public const string Archive = "\uE30D";
    public const string Drive = "\uE0ED";
    /// Not a Segoe glyph: <see cref="KindIcon"/> draws the app's own mark for another hub.
    public const string Iasis = "iasis";

    /// The plug and cable from apps/macos/Iasis/Assets.xcassets/Iasis.imageset/iasis.svg, in a 19 by 18 box.
    public const string Mark =
        "M4.2 3V1.45Q4.2 1 4.65 1H6.75Q7.2 1 7.2 1.45V3ZM4.05 4H7.35Q8 4 8 4.65V10.25Q8 10.9 7.35 10.9H6.6V12.15" +
        "C6.6 14.2 7.6 15.3 9.35 15.3C11 15.3 12.2 13.95 13.28 11.9L14.55 9.48L16.15 10.32L14.88 12.74" +
        "C13.39 15.58 11.84 17.1 9.35 17.1C6.45 17.1 4.8 15.25 4.8 12.15V10.9H4.05Q3.4 10.9 3.4 10.25V4.65Q3.4 4 4.05 4Z";

    public static string Kind(DeviceKind? kind) => kind switch
    {
        DeviceKind.IPhone or DeviceKind.IPod => "\uE8EA",
        DeviceKind.IPad => "\uE17E",
        DeviceKind.MacBook => "\uE7F8",
        DeviceKind.MacMini or DeviceKind.MacStudio => "\uE977",
        DeviceKind.MacPro => "\uE446",
        DeviceKind.IMac or DeviceKind.Mac => "\uE11D",
        DeviceKind.HomePod or DeviceKind.HomePodMini => "\uE7F5",
        DeviceKind.AppleTv => "\uE7F4",
        DeviceKind.AppleWatch => "\uE1AD",
        DeviceKind.AppleVision => "\uE656",
        DeviceKind.UsbHub => "\uECF0",
        DeviceKind.Iasis => Iasis,
        DeviceKind.PowerSupply => Plug,
        _ => Unknown,
    };

    public static string System(string os) => DeviceKinds.OfSystem(os) is { } kind ? Kind(kind) : Archive;

    public static string Step(StepKind kind) => kind == StepKind.Revive ? Revive : Restore;

    /// Lucide's code points sit below Segoe's.
    public static FontFamily Family(string glyph) => glyph is [>= '\uE000' and < '\uE700', ..]
        ? new("ms-appx:///Assets/Lucide.ttf#lucide")
        : new("Segoe Fluent Icons,Segoe MDL2 Assets");

    public static void Set(FontIcon icon, string glyph)
    {
        icon.Glyph = glyph;
        icon.FontFamily = Family(glyph);
    }
}

internal static class Theme
{
    /// A style from App.xaml. Its theme resources follow light and dark theme changes.
    public static Style Style(string key) => (Style)Application.Current.Resources[key];

    public static Brush Hue(Hue hue) => (Brush)Application.Current.Resources[hue switch
    {
        Agent.Hue.Red => "HueRed",
        Agent.Hue.Green => "HueGreen",
        Agent.Hue.Blue => "HueBlue",
        Agent.Hue.Cyan => "HueCyan",
        Agent.Hue.Amber => "HueAmber",
        Agent.Hue.Purple => "HuePurple",
        _ => "HueWhite",
    }];
}
