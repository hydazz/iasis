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
