using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Microsoft.UI.Xaml.Shapes;

namespace Iasis;

internal static class Make
{
    public static TextBlock Text(string text = "", string? style = null, bool wrap = false) => new()
    {
        Text = text,
        Style = style is null ? null : Theme.Style(style),
        TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap,
        TextTrimming = wrap ? TextTrimming.None : TextTrimming.CharacterEllipsis,
    };

    public static FontIcon Icon(string glyph, double size = 16, string? style = "IconSecondary") => new()
    {
        Glyph = glyph,
        FontSize = size,
        Style = style is null ? null : Theme.Style(style),
    };

    public static void Collapse(UIElement element, bool collapsed) =>
        element.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;

    /// The light pulses as the hub's does, unless the user has turned off animations.
    public static Storyboard Pulse(UIElement target, double low, TimeSpan half)
    {
        var fade = new DoubleAnimation
        {
            From = 1,
            To = low,
            Duration = half,
            AutoReverse = true,
            RepeatBehavior = RepeatBehavior.Forever,
            EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut },
        };
        Storyboard.SetTarget(fade, target);
        Storyboard.SetTargetProperty(fade, "Opacity");
        var board = new Storyboard();
        board.Children.Add(fade);
        return board;
    }

    public static bool Animates => new Windows.UI.ViewManagement.UISettings().AnimationsEnabled;
}

/// The port number in a circle tinted by the port light's hue, outlined when the light is off.
public sealed partial class PortBadge : UserControl
{
    public static readonly DependencyProperty NumberProperty =
        DependencyProperty.Register(nameof(Number), typeof(int), typeof(PortBadge), new PropertyMetadata(0, Changed));

    public static readonly DependencyProperty HueProperty =
        DependencyProperty.Register(nameof(Hue), typeof(Hue), typeof(PortBadge), new PropertyMetadata(Hue.Off, Changed));

    public static readonly DependencyProperty PulseProperty =
        DependencyProperty.Register(nameof(Pulse), typeof(bool), typeof(PortBadge), new PropertyMetadata(false, Changed));

    private readonly Ellipse circle = new();
    private readonly TextBlock number = new()
    {
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
        FontSize = 11,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
    };
    private readonly Storyboard pulse;

    public PortBadge()
    {
        Width = 20;
        Height = 20;
        pulse = Make.Pulse(circle, 0.35, TimeSpan.FromSeconds(0.9));
        Content = new Grid { Children = { circle, number } };
        Apply();
        Unloaded += (_, _) => pulse.Stop();
        Loaded += (_, _) => Apply();
    }

    public int Number
    {
        get => (int)GetValue(NumberProperty);
        set => SetValue(NumberProperty, value);
    }

    public Hue Hue
    {
        get => (Hue)GetValue(HueProperty);
        set => SetValue(HueProperty, value);
    }

    public bool Pulse
    {
        get => (bool)GetValue(PulseProperty);
        set => SetValue(PulseProperty, value);
    }

    private static void Changed(DependencyObject owner, DependencyPropertyChangedEventArgs args) => ((PortBadge)owner).Apply();

    private void Apply()
    {
        number.Text = Number.ToString(System.Globalization.CultureInfo.CurrentCulture);
        if (Hue == Hue.Off)
        {
            circle.Fill = null;
            circle.Style = Theme.Style("BadgeOff");
            number.Style = Theme.Style("BadgeOffNumber");
        }
        else
        {
            circle.Style = null;
            circle.Stroke = null;
            circle.Fill = Theme.Hue(Hue);
            number.Style = null;
            number.Foreground = new SolidColorBrush(Microsoft.UI.Colors.White);
        }
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, $"Port {Number}");
        if (Pulse && Hue != Hue.Off && Make.Animates)
        {
            if (pulse.GetCurrentState() != ClockState.Active)
            {
                pulse.Begin();
            }
        }
        else
        {
            pulse.Stop();
        }
    }
}

/// A device kind's icon: a Segoe Fluent glyph, or the app's own mark for another hub.
public sealed partial class KindIcon : UserControl
{
    public static readonly DependencyProperty GlyphProperty =
        DependencyProperty.Register(nameof(Glyph), typeof(string), typeof(KindIcon), new PropertyMetadata("", Changed));

    private readonly FontIcon glyph = Make.Icon("");
    private readonly Viewbox mark = new();

    public KindIcon()
    {
        var path = new Microsoft.UI.Xaml.Shapes.Path
        {
            Data = (Geometry)Microsoft.UI.Xaml.Markup.XamlBindingHelper.ConvertValue(typeof(Geometry), Glyphs.Mark),
        };
        // The glyph's style follows the theme, and the mark takes its colour.
        path.SetBinding(Shape.FillProperty, new Microsoft.UI.Xaml.Data.Binding
        {
            Source = glyph,
            Path = new PropertyPath(nameof(FontIcon.Foreground)),
        });
        mark.Child = new Canvas { Width = 19, Height = 18, Children = { path } };
        Content = new Grid { Children = { glyph, mark } };
        Apply();
    }

    public string Glyph
    {
        get => (string)GetValue(GlyphProperty);
        set => SetValue(GlyphProperty, value);
    }

    /// The glyph's font size, and the box the mark fills.
    public double Size
    {
        get => glyph.FontSize;
        set
        {
            glyph.FontSize = value;
            mark.Width = value;
            mark.Height = value;
        }
    }

    private static void Changed(DependencyObject owner, DependencyPropertyChangedEventArgs args) => ((KindIcon)owner).Apply();

    private void Apply()
    {
        var iasis = Glyph == Glyphs.Iasis;
        glyph.Glyph = iasis ? "" : Glyph;
        Make.Collapse(glyph, iasis);
        Make.Collapse(mark, !iasis);
    }
}

/// The one mark at the end of a row: progress, failure or an unconfirmed outcome.
public sealed partial class MarkView : UserControl
{
    public static readonly DependencyProperty MarkProperty =
        DependencyProperty.Register(nameof(Mark), typeof(object), typeof(MarkView), new PropertyMetadata(null, Changed));

    public static readonly DependencyProperty ActivityProperty =
        DependencyProperty.Register(nameof(Activity), typeof(string), typeof(MarkView), new PropertyMetadata("", Changed));

    private readonly ProgressRing ring = new() { Width = 16, Height = 16, MinWidth = 16, MinHeight = 16, Maximum = 100 };
    private readonly FontIcon failed = Make.Icon(Glyphs.Failed, 16, "IconCritical");
    private readonly Grid unconfirmed = Unconfirmed(16);

    public MarkView()
    {
        Width = 18;
        Height = 18;
        Content = new Grid { Children = { ring, failed, unconfirmed } };
        Apply();
    }

    public object? Mark
    {
        get => GetValue(MarkProperty);
        set => SetValue(MarkProperty, value);
    }

    public string Activity
    {
        get => (string)GetValue(ActivityProperty);
        set => SetValue(ActivityProperty, value);
    }

    /// A purple circle holding a question mark.
    public static Grid Unconfirmed(double size) => new()
    {
        Children =
        {
            new FontIcon { Glyph = Glyphs.CircleFill, FontSize = size, Foreground = Theme.Hue(Hue.Purple) },
            new FontIcon { Glyph = Glyphs.Question, FontSize = size, Foreground = new SolidColorBrush(Microsoft.UI.Colors.White) },
        },
    };

    private static void Changed(DependencyObject owner, DependencyPropertyChangedEventArgs args) => ((MarkView)owner).Apply();

    private void Apply()
    {
        var mark = Mark as Mark ?? Devices.Mark.None;
        var progress = mark.Kind == MarkKind.Progress;
        Make.Collapse(ring, !progress);
        ring.IsActive = progress;
        ring.IsIndeterminate = mark.Fraction is null;
        ring.Value = (mark.Fraction ?? 0) * 100;
        Make.Collapse(failed, mark.Kind != MarkKind.Failed);
        Make.Collapse(unconfirmed, mark.Kind != MarkKind.Unconfirmed);
        ToolTipService.SetToolTip(this, string.IsNullOrEmpty(Activity) ? null : Activity);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, Activity ?? "");
    }
}

/// A fact and its value, as a form row.
public sealed partial class FactRow : Grid
{
    private readonly TextBlock value = new()
    {
        IsTextSelectionEnabled = true,
        TextWrapping = TextWrapping.Wrap,
        HorizontalAlignment = HorizontalAlignment.Right,
        TextAlignment = TextAlignment.Right,
    };

    public FactRow(string label)
    {
        ColumnSpacing = 12;
        ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Label = Make.Text(label, "Secondary");
        Children.Add(Label);
        SetColumn(value, 1);
        Children.Add(value);
    }

    public TextBlock Label { get; }

    public string Value
    {
        get => value.Text;
        set => this.value.Text = value;
    }

    public bool Alert
    {
        set => this.value.Style = value ? Theme.Style("Critical") : null;
    }
}

/// One step of an operation, as the inspector and the Activity window show it.
public sealed partial class StepRow : Grid
{
    private readonly Grid mark = new() { Width = 16, Margin = new Thickness(0, 2, 0, 0), VerticalAlignment = VerticalAlignment.Top };
    private readonly TextBlock title = Make.Text();
    private readonly TextBlock detail = Make.Text("", "CaptionSecondary");
    private readonly ProgressBar bar = new() { Maximum = 100, Margin = new Thickness(0, 4, 0, 2) };
    private readonly TextBlock erase = Make.Text("", "CaptionSecondary", wrap: true);
    private readonly TextBlock error = new() { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, Style = Theme.Style("CaptionTextBlockStyle") };
    private readonly KeepLast progress = new();
    private readonly TextBlock caption = Make.Text("", "CaptionSecondary");
    private readonly TextBlock time = Make.Text("", "CaptionSecondary");
    private OperationStep step = new();
    private bool waitingForImage;
    private (StepState, bool)? shownMark;

    public StepRow()
    {
        ColumnSpacing = 8;
        ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Children.Add(mark);
        var heading = new Grid { ColumnSpacing = 6 };
        heading.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        heading.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        detail.VerticalAlignment = VerticalAlignment.Center;
        SetColumn(detail, 1);
        heading.Children.Add(title);
        heading.Children.Add(detail);
        progress.Children.Add(caption);
        progress.Children.Add(time);
        var lines = new StackPanel { Spacing = 2, Children = { heading, bar, erase, error, progress } };
        SetColumn(lines, 1);
        Children.Add(lines);
    }

    public StepKind Kind => step.Kind;

    public void Show(OperationStep step, bool waitingForImage, bool showEraseResult)
    {
        this.step = step;
        this.waitingForImage = waitingForImage;
        title.Text = step.State == StepState.NotStarted ? step.StateTitle() : step.Kind.Title();
        title.Style = step.State is StepState.Pending or StepState.Skipped ? Theme.Style("Secondary") : null;
        var stepDetail = step.Detail();
        detail.Text = stepDetail ?? "";
        ToolTipService.SetToolTip(detail, stepDetail);
        var restoring = step.ActiveRestoreProgress();
        Make.Collapse(bar, restoring is null);
        bar.Value = restoring?.Percent ?? 0;
        var showErase = step.Erase is { } verdict && (verdict.Status == EraseStatus.Failed || (showEraseResult && step.State != StepState.Active));
        Make.Collapse(erase, !showErase);
        erase.Text = step.Erase?.Title() ?? "";
        erase.Style = Theme.Style(step.Erase?.Status == EraseStatus.Failed ? "CaptionCritical" : "CaptionSecondary");
        ToolTipService.SetToolTip(erase, step.Erase?.Evidence);
        var message = step.Prompt?.Instruction() ?? step.Error;
        Make.Collapse(error, message is null);
        error.Text = message ?? "";
        ShowMark();
        Tick(DateTimeOffset.Now);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, $"{title.Text}, {step.State.Title()}");
    }

    /// Refreshes the time left.
    public void Tick(DateTimeOffset now)
    {
        var restoring = step.ActiveRestoreProgress();
        var text = restoring is { Name.Length: > 0 } ? restoring.Name : null;
        var finish = step.IsActiveRestore() ? step.EstimatedCompletionAt : null;
        var minutes = finish is { } end ? new TimeEstimate(end).MinutesRemaining(now) : null;
        var shown = step.Error is null && !waitingForImage && (text is not null || minutes is not null);
        Make.Collapse(progress, !shown);
        caption.Text = text ?? "";
        time.Text = minutes switch
        {
            null => "",
            0 => (text is null ? "" : " — ") + "Less than a minute",
            _ => (text is null ? "" : " — ") + $"About {minutes} min",
        };
    }

    private void ShowMark()
    {
        var key = (step.State, step.IsActiveRestore());
        if (shownMark == key)
        {
            return;
        }
        shownMark = key;
        mark.Children.Clear();
        mark.Children.Add(step.State switch
        {
            StepState.Pending => Make.Icon(Glyphs.Pending, 14, "IconTertiary"),
            StepState.Active when step.IsActiveRestore() => Make.Icon(Glyphs.Step(step.Kind), 14, null),
            StepState.Active => new ProgressRing { IsActive = true, Width = 14, Height = 14, MinWidth = 14, MinHeight = 14 },
            StepState.Complete => Make.Icon(Glyphs.Complete, 14, "IconSuccess"),
            StepState.NotStarted => Make.Icon(Glyphs.Error, 14, "IconCritical"),
            StepState.Failed => Make.Icon(Glyphs.Failed, 14, "IconCritical"),
            StepState.Unconfirmed => MarkView.Unconfirmed(14),
            StepState.OnDevice => Make.Icon(Glyphs.OnDevice, 14),
            _ => Make.Icon(Glyphs.Skipped, 14),
        });
    }
}

/// Step rows that keep their places while a run advances.
public sealed partial class StepList : StackPanel
{
    public StepList()
    {
        Spacing = 12;
    }

    public void Show(IReadOnlyList<OperationStep> steps, bool waitingForImage, bool showEraseResult = false)
    {
        var rows = Children.OfType<StepRow>().ToList();
        if (rows.Count != steps.Count || rows.Where((row, index) => row.Kind != steps[index].Kind).Any())
        {
            Children.Clear();
            rows = steps.Select(_ => new StepRow()).ToList();
            foreach (var row in rows)
            {
                Children.Add(row);
            }
        }
        for (var index = 0; index < steps.Count; index++)
        {
            rows[index].Show(steps[index], waitingForImage, showEraseResult);
        }
    }

    public void Tick(DateTimeOffset now)
    {
        foreach (var row in Children.OfType<StepRow>())
        {
            row.Tick(now);
        }
    }
}

/// Lays out two children in a line, truncating the first so the second stays whole.
public sealed partial class KeepLast : Panel
{
    protected override Windows.Foundation.Size MeasureOverride(Windows.Foundation.Size available)
    {
        if (Children.Count < 2)
        {
            return default;
        }
        var last = Children[1];
        last.Measure(new Windows.Foundation.Size(double.PositiveInfinity, available.Height));
        var first = Children[0];
        first.Measure(new Windows.Foundation.Size(Math.Max(0, available.Width - last.DesiredSize.Width), available.Height));
        return new Windows.Foundation.Size(
            first.DesiredSize.Width + last.DesiredSize.Width,
            Math.Max(first.DesiredSize.Height, last.DesiredSize.Height));
    }

    protected override Windows.Foundation.Size ArrangeOverride(Windows.Foundation.Size final)
    {
        if (Children.Count < 2)
        {
            return final;
        }
        var first = Children[0];
        var last = Children[1];
        var width = Math.Min(first.DesiredSize.Width, Math.Max(0, final.Width - last.DesiredSize.Width));
        first.Arrange(new Windows.Foundation.Rect(0, 0, width, final.Height));
        last.Arrange(new Windows.Foundation.Rect(width, 0, last.DesiredSize.Width, final.Height));
        return final;
    }
}

/// Lays out two children in a line, giving the first the room it needs and the second what is left.
public sealed partial class KeepFirst : Panel
{
    protected override Windows.Foundation.Size MeasureOverride(Windows.Foundation.Size available)
    {
        var width = 0.0;
        var height = 0.0;
        foreach (var child in Children)
        {
            child.Measure(new Windows.Foundation.Size(Math.Max(0, available.Width - width), available.Height));
            width += child.DesiredSize.Width;
            height = Math.Max(height, child.DesiredSize.Height);
        }
        return new Windows.Foundation.Size(width, height);
    }

    protected override Windows.Foundation.Size ArrangeOverride(Windows.Foundation.Size final)
    {
        var x = 0.0;
        foreach (var child in Children)
        {
            var width = Math.Min(child.DesiredSize.Width, Math.Max(0, final.Width - x));
            child.Arrange(new Windows.Foundation.Rect(x, (final.Height - child.DesiredSize.Height) / 2, width, child.DesiredSize.Height));
            x += width;
        }
        return final;
    }
}
