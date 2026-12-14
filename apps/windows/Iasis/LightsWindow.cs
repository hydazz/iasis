using Iasis.Agent;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Animation;
using Microsoft.UI.Xaml.Shapes;

namespace Iasis;

/// What the hub's port and status lights mean.
public sealed partial class LightsWindow : Window
{
    private enum Pattern { Steady, Pulse, Blink }

    private readonly List<Storyboard> animations = [];

    public LightsWindow()
    {
        var page = new StackPanel { Padding = new Thickness(16, 0, 16, 20), MaxWidth = 560 };
        page.Children.Add(new TextBlock { Text = "Port Lights", Style = Theme.Style("SectionHeader") });
        page.Children.Add(Card(
            Light(Hue.White, "White", "Device connected"),
            Light(Hue.Green, "Green", "Device ready for hub actions"),
            Light(Hue.White, "Pulsing White", "DFU or reboot requested", Pattern.Pulse),
            Light(Hue.Amber, "Amber", "Waiting for power"),
            Light(Hue.Purple, "Purple", "Waiting for the host to report"),
            Light(Hue.Purple, "Pulsing Purple", "Restore, revive or setup in progress", Pattern.Pulse),
            Light(Hue.Red, "Red", "Port fault")));
        page.Children.Add(new TextBlock
        {
            Text = "Unselected ports dim. Faults stay bright.",
            Style = Theme.Style("CaptionSecondary"),
            Margin = new Thickness(1, 6, 0, 0),
        });
        page.Children.Add(new TextBlock { Text = "Status Light", Style = Theme.Style("SectionHeader") });
        page.Children.Add(Card(
            Light(Hue.White, "White", "Hub running without the host agent"),
            Light(Hue.Green, "Green", "Host agent connected"),
            Light(Hue.Blue, "Blue", "DFU selected"),
            Light(Hue.Amber, "Amber", "Reboot selected"),
            Light(Hue.Purple, "Purple", "Restore selected"),
            Light(Hue.Purple, "Blinking Purple", "Waiting for erase confirmation", Pattern.Blink),
            Light(Hue.Red, "Red", "Port power off after an input or I²C fault")));
        Chrome.Frame(this, "Indicator Lights", new ScrollViewer { Content = page });
        WindowLayout.Place(this, 460, 640, 360, 320);
        Closed += (_, _) => animations.ForEach(animation => animation.Stop());
    }

    private static Border Card(params UIElement[] rows)
    {
        var list = new StackPanel { Spacing = 12 };
        foreach (var row in rows)
        {
            list.Children.Add(row);
        }
        return new Border { Style = Theme.Style("Card"), Child = list };
    }

    private Grid Light(Hue hue, string label, string meaning, Pattern pattern = Pattern.Steady)
    {
        var sample = new Ellipse { Width = 16, Height = 16, Fill = Theme.Hue(hue), VerticalAlignment = VerticalAlignment.Center };
        if (pattern != Pattern.Steady && Make.Animates)
        {
            var animation = pattern == Pattern.Pulse ? Make.Pulse(sample, 0.35, TimeSpan.FromSeconds(0.9)) : Blink(sample);
            animations.Add(animation);
            animation.Begin();
        }
        var row = new Grid { ColumnSpacing = 12 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        var text = new StackPanel { Spacing = 2, Children = { Make.Text(label), Make.Text(meaning, "CaptionSecondary", wrap: true) } };
        Grid.SetColumn(text, 1);
        row.Children.Add(sample);
        row.Children.Add(text);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(row, $"{label}, {meaning}");
        return row;
    }

    /// Matches the hub's blink timing and low brightness level.
    private static Storyboard Blink(UIElement target)
    {
        var blink = new DoubleAnimationUsingKeyFrames { RepeatBehavior = RepeatBehavior.Forever, Duration = TimeSpan.FromSeconds(0.8) };
        blink.KeyFrames.Add(new DiscreteDoubleKeyFrame { KeyTime = TimeSpan.Zero, Value = 1 });
        blink.KeyFrames.Add(new DiscreteDoubleKeyFrame { KeyTime = TimeSpan.FromSeconds(0.4), Value = 0.25 });
        Storyboard.SetTarget(blink, target);
        Storyboard.SetTargetProperty(blink, "Opacity");
        var board = new Storyboard();
        board.Children.Add(blink);
        return board;
    }
}
