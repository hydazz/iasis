using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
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
        var page = new StackPanel { Padding = new Thickness(16, 0, 16, 16), MaxWidth = 560 };
        page.Children.Add(Section("Port Lights",
            Light("HueWhite", "White", "Connected"),
            Light("HueGreen", "Green", "Job complete"),
            Light("HueAmber", "Amber", "Waiting for power"),
            Light("HueCyan", "Cyan", "Supplying power"),
            Light("HuePurple", "Purple", "Awaiting host report"),
            Light("HueWhite", "Pulsing White", "DFU or restart requested", Pattern.Pulse),
            Light("HueAmber", "Pulsing Amber", "Job needs attention", Pattern.Pulse),
            Light("HuePurple", "Pulsing Purple", "Operation in progress", Pattern.Pulse),
            Light("HueRed", "Red", "Port fault")));
        page.Children.Add(new TextBlock
        {
            Text = "Action targets light up white. Faults stay red.",
            Style = Theme.Style("CaptionSecondary"),
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(1, 6, 0, 0),
        });
        page.Children.Add(Section("Hub Status",
            Light("HueWhite", "White", "Host agent disconnected"),
            Light("HueGreen", "Green", "Host agent connected"),
            Light("HueRed", "Red", "Power or I²C fault")));
        page.Children.Add(Section("Action Selection",
            Light("HueBlue", "Blue", "DFU"),
            Light("HueAmber", "Amber", "Restart"),
            Light("HuePurple", "Purple", "Restore"),
            Light("HuePurple", "Blinking Purple", "Erase confirmation", Pattern.Blink)));
        Chrome.Frame(this, "Indicator Lights", new ScrollViewer { Content = page });
        WindowLayout.Place(this, 460, 640, 360, 320);
        Closed += (_, _) => animations.ForEach(animation => animation.Stop());
    }

    private static StackPanel Section(string title, params UIElement[] rows)
    {
        var header = Make.Text(title, "SectionHeader", wrap: true);
        header.Margin = new Thickness(1, 16, 0, 6);
        AutomationProperties.SetHeadingLevel(header, AutomationHeadingLevel.Level1);
        var list = new StackPanel { Spacing = 8 };
        foreach (var row in rows)
        {
            list.Children.Add(row);
        }
        return new StackPanel { Children = { header, new Border { Style = Theme.Style("Card"), Child = list } } };
    }

    private Grid Light(string color, string label, string meaning, Pattern pattern = Pattern.Steady)
    {
        var sample = new Ellipse { Width = 16, Height = 16, Fill = Theme.Brush(color), VerticalAlignment = VerticalAlignment.Center };
        if (pattern != Pattern.Steady && Make.Animates)
        {
            var animation = pattern == Pattern.Pulse ? Make.Pulse(sample, 0.35, TimeSpan.FromSeconds(0.9)) : Blink(sample);
            animations.Add(animation);
            animation.Begin();
        }
        var row = new Grid { ColumnSpacing = 8 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { MinWidth = 96 });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(2, GridUnitType.Star) });
        var name = Make.Text(label, wrap: true);
        var description = Make.Text(meaning, "Secondary", wrap: true);
        name.VerticalAlignment = description.VerticalAlignment = VerticalAlignment.Center;
        Grid.SetColumn(name, 1);
        Grid.SetColumn(description, 2);
        row.Children.Add(sample);
        row.Children.Add(name);
        row.Children.Add(description);
        AutomationProperties.SetName(row, $"{label}, {meaning}");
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
