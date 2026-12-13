using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace Iasis;

/// Segoe Fluent Icons code points.
internal static class Glyphs
{
    public const string Restore = "\uE777";
    public const string Revive = "\uE95E";
    public const string Dfu = "\uE950";
    public const string Restart = "\uE72C";
    public const string AdvanceSetup = "\uE774";
    public const string More = "\uE712";
    public const string Activity = "\uE81C";
    public const string Add = "\uE710";
    public const string Settings = "\uE713";
    public const string Lights = "\uEA80";
    public const string Report = "\uE9F9";
    public const string About = "\uE946";
    public const string Download = "\uE896";
    /// A cable end, for a USB connection.
    public const string Usb = "\uECF0";
    public const string Hubs = "\uE950";
    public const string Bolt = "\uE945";
    public const string Warning = "\uE7BA";
    public const string Info = "\uE946";
    public const string Cancel = "\uE711";
    public const string Agent = "\uE7E8";
    public const string Failed = "\uEB90";
    public const string Complete = "\uEC61";
    public const string Error = "\uE783";
    public const string Pending = "\uEA3A";
    public const string Skipped = "\uE738";
    public const string OnDevice = "\uE7C9";
    public const string CircleFill = "\uF137";
    public const string Question = "\uF142";
    public const string Unknown = "\uE9CE";
    public const string Archive = "\uF012";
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
        DeviceKind.IPad => "\uE70A",
        DeviceKind.MacBook => "\uE7F8",
        DeviceKind.MacMini or DeviceKind.MacStudio or DeviceKind.MacPro => "\uE977",
        DeviceKind.IMac or DeviceKind.Mac => "\uE7FB",
        DeviceKind.HomePod or DeviceKind.HomePodMini => "\uE7F5",
        DeviceKind.AppleTv => "\uE7F4",
        DeviceKind.AppleWatch => "\uE916",
        DeviceKind.AppleVision => "\uE890",
        DeviceKind.Iasis => Iasis,
        _ => Unknown,
    };

    public static string System(string os) => DeviceKinds.OfSystem(os) is { } kind ? Kind(kind) : Archive;

    public static string Step(StepKind kind) => kind == StepKind.Revive ? Revive : Restore;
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
        Agent.Hue.Amber => "HueAmber",
        Agent.Hue.Purple => "HuePurple",
        _ => "HueWhite",
    }];
}
