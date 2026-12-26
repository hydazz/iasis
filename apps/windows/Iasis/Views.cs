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
        FontFamily = Glyphs.Family(glyph),
        FontSize = size,
        Style = style is null ? null : Theme.Style(style),
    };

    /// Refuses an edit the hub couldn't store, which holds up to 16 printable ASCII characters.
    public static void LimitToHubText(TextBox field)
    {
        field.MaxLength = 16;
        field.BeforeTextChanging += (_, args) => args.Cancel = args.NewText.Any(c => c is < ' ' or > '~');
    }

    public static void Collapse(UIElement element, bool collapsed) =>
        element.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;

    public static void BindDetails(SplitView split, AppBarToggleButton toggle, ListViewBase list)
    {
        toggle.SetBinding(AppBarToggleButton.IsCheckedProperty, new Microsoft.UI.Xaml.Data.Binding
        {
            Source = split,
            Path = new PropertyPath(nameof(SplitView.IsPaneOpen)),
            Mode = Microsoft.UI.Xaml.Data.BindingMode.TwoWay,
        });
        list.IsItemClickEnabled = true;
        list.ItemClick += (_, _) => split.IsPaneOpen = true;
    }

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

/// A device kind's icon: a glyph, or the app's own mark for another hub.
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
        Glyphs.Set(glyph, iasis ? "" : Glyph);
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
    private readonly Ellipse track = new() { Width = 15, Height = 15, Style = Theme.Style("BadgeOff"), Opacity = 0.5 };
    private readonly FontIcon complete = Make.Icon(Glyphs.Complete, 16, "IconSuccess");
    private readonly FontIcon intervention = Make.Icon(Glyphs.Exclamation, 16, "IconCaution");
    private readonly FontIcon failed = Make.Icon(Glyphs.Failed, 16, "IconCritical");
    private readonly FontIcon unconfirmed = Make.Icon(Glyphs.Unknown, 16, "IconCaution");

    public MarkView()
    {
        Width = 18;
        Height = 18;
        Content = new Grid { Children = { track, ring, complete, intervention, failed, unconfirmed } };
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

    private static void Changed(DependencyObject owner, DependencyPropertyChangedEventArgs args) => ((MarkView)owner).Apply();

    private void Apply()
    {
        var mark = Mark as Mark ?? Devices.Mark.None;
        var progress = mark.Kind == MarkKind.Progress;
        Make.Collapse(track, !progress || mark.Fraction is null);
        Make.Collapse(ring, !progress);
        ring.IsActive = progress;
        ring.IsIndeterminate = mark.Fraction is null;
        ring.Value = (mark.Fraction ?? 0) * 100;
        Make.Collapse(complete, mark.Kind != MarkKind.Complete);
        Make.Collapse(intervention, mark.Kind != MarkKind.Intervention);
        Make.Collapse(failed, mark.Kind != MarkKind.Failed);
        Make.Collapse(unconfirmed, mark.Kind != MarkKind.Unconfirmed);
        ToolTipService.SetToolTip(this, string.IsNullOrEmpty(Activity) ? null : Activity);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, Activity ?? "");
    }
}

/// A fact and its value, as a form row.
public partial class FactRow : Grid
{
    private readonly TextBlock value = new()
    {
        IsTextSelectionEnabled = true,
        TextWrapping = TextWrapping.Wrap,
        HorizontalAlignment = HorizontalAlignment.Right,
        TextAlignment = TextAlignment.Right,
    };

    public FactRow(string label, string? info = null)
    {
        ColumnSpacing = 12;
        ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Label = Make.Text(label, "Secondary");
        if (info is null)
        {
            Children.Add(Label);
        }
        else
        {
            var text = Make.Text(info, wrap: true);
            text.MaxWidth = 260;
            var button = new Button
            {
                Style = Theme.Style("IconButton"),
                Padding = new Thickness(4),
                Content = Make.Icon(Glyphs.Info, 14),
                Flyout = new Flyout { Content = text },
            };
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(button, $"About {label}");
            Label.VerticalAlignment = value.VerticalAlignment = VerticalAlignment.Center;
            Children.Add(new StackPanel { Orientation = Orientation.Horizontal, Children = { Label, button } });
        }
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

/// Facts in the agent's order and words. Rows last until the labels change, so a changing
/// value keeps its selection.
public sealed partial class FactList : StackPanel
{
    private IReadOnlyList<Fact> shown = [];

    public FactList() => Spacing = 8;

    /// Only the live row gets its value from the timeline. Keep other text selectable
    /// through updates to neighbouring readings.
    public void Show(IReadOnlyList<Fact> facts, FactRow? live = null)
    {
        var sameRows = shown.Count == facts.Count && shown.Zip(facts).All(pair =>
            pair.First.Label == pair.Second.Label && pair.First.Live == pair.Second.Live && pair.First.Info == pair.Second.Info);
        if (!sameRows)
        {
            Children.Clear();
        }
        for (var i = 0; i < facts.Count; i++)
        {
            var fact = facts[i];
            if (!sameRows)
            {
                if (fact.Live is not null && live is not null)
                {
                    live.Label.Text = fact.Label;
                    Children.Add(live);
                }
                else
                {
                    Children.Add(new FactRow(fact.Label, fact.Info));
                }
            }
            else if (shown[i] == fact)
            {
                continue;
            }
            var row = (FactRow)Children[i];
            if (row != live)
            {
                row.Value = fact.Value;
            }
            row.Alert = fact.Alert;
            ToolTipService.SetToolTip(row, fact.Help);
        }
        shown = facts;
    }
}

/// A single operation in the device inspector.
public sealed partial class OperationLine : Grid
{
    private readonly MarkView mark = new() { Margin = new Thickness(0, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock title = Make.Text(wrap: true);
    private readonly TextBlock value = Make.Text("", "Secondary", wrap: true);

    public OperationLine()
    {
        ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        ColumnDefinitions.Add(new ColumnDefinition());
        SetColumn(title, 1);
        SetColumn(value, 2);
        value.TextAlignment = TextAlignment.Right;
        value.Margin = new Thickness(8, 0, 0, 0);
        Children.Add(mark);
        Children.Add(title);
        Children.Add(value);
    }

    public void Show(OperationSummary op, Mark symbol, string? text)
    {
        mark.Mark = symbol;
        mark.Activity = op.Status;
        Make.Collapse(mark, symbol.Kind == MarkKind.None);
        title.Text = op.Kind.Title();
        value.Text = text ?? "";
        Make.Collapse(value, text is null);
        ToolTipService.SetToolTip(this, op.Detail ?? op.Status);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, $"{title.Text}, {op.Status}");
    }
}

/// A restore or revive, with room for the estimate even when the phase name is long.
public sealed partial class InstallationProgress : StackPanel
{
    private readonly ProgressBar bar = new() { Maximum = 1, Margin = new Thickness(0, 4, 0, 2) };
    private readonly KeepLast progress = new();
    private readonly TextBlock caption = Make.Text("", "CaptionSecondary");
    private readonly TextBlock time = Make.Text("", "CaptionSecondary");
    private TimeEstimate? estimate;

    public InstallationProgress()
    {
        Spacing = 2;
        progress.Children.Add(caption);
        progress.Children.Add(time);
        Children.Add(bar);
        Children.Add(progress);
    }

    public void Show(double? fraction, string? phase, DateTimeOffset? finish)
    {
        bar.IsIndeterminate = fraction is null;
        bar.Value = fraction ?? 0;
        estimate = finish is { } end ? new TimeEstimate(end) : null;
        caption.Text = phase ?? "";
        ToolTipService.SetToolTip(caption, phase);
        Tick(DateTimeOffset.Now);
    }

    public void Tick(DateTimeOffset now)
    {
        var about = estimate?.About(now);
        time.Text = about is null ? "" : caption.Text.Length == 0 ? about : $" — {about}";
        Make.Collapse(progress, caption.Text.Length == 0 && about is null);
    }
}

/// One step of the selected job in Activity.
public sealed partial class StepRow : Grid
{
    private readonly Grid mark = new() { Width = 16, Margin = new Thickness(0, 2, 0, 0), VerticalAlignment = VerticalAlignment.Top };
    private readonly TextBlock title = Make.Text();
    private readonly TextBlock detail = Make.Text("", "CaptionSecondary");
    private readonly InstallationProgress progress = new();
    private readonly TextBlock erase = Make.Text("", "CaptionSecondary", wrap: true);
    private readonly TextBlock error = new() { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, Style = Theme.Style("CaptionTextBlockStyle") };
    private OperationStep step = new();
    private (StepState, bool, bool)? shownMark;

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
        var lines = new StackPanel { Spacing = 2, Children = { heading, progress, erase, error } };
        SetColumn(lines, 1);
        Children.Add(lines);
    }

    public StepKind Kind => step.Kind;

    public void Show(OperationStep step)
    {
        this.step = step;
        title.Text = step.State == StepState.NotStarted || step is { State: StepState.Active, InstalledAt: not null }
            ? step.StateTitle() : step.Kind.Title();
        title.Style = step.State is StepState.Pending or StepState.Skipped ? Theme.Style("Secondary") : null;
        var stepDetail = step.Detail();
        detail.Text = stepDetail ?? "";
        ToolTipService.SetToolTip(detail, stepDetail);
        var installing = step.IsActiveRestore() && step.Prompt is null;
        Make.Collapse(progress, !installing);
        if (installing)
        {
            var restore = step.Progress;
            progress.Show(restore is { Percent: > 0 } ? restore.Percent / 100.0 : null, restore?.Name, step.EstimatedCompletionAt);
        }
        var showErase = step.Erase is { } verdict && (verdict.Status == EraseStatus.Failed || step.State != StepState.Active);
        Make.Collapse(erase, !showErase);
        erase.Text = step.Erase?.Title() ?? "";
        erase.Style = Theme.Style(step.Erase?.Status == EraseStatus.Failed ? "CaptionCritical" : "CaptionSecondary");
        ToolTipService.SetToolTip(erase, step.Erase?.Evidence);
        var message = step.Prompt?.Instruction(step.Kind) ?? step.Error;
        Make.Collapse(error, message is null);
        error.Text = message ?? "";
        ShowMark();
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, $"{title.Text}, {step.State.Title()}");
    }

    public void Tick(DateTimeOffset now) => progress.Tick(now);

    private void ShowMark()
    {
        var key = (step.State, step.Prompt is not null, step.IsActiveRestore());
        if (shownMark == key)
        {
            return;
        }
        shownMark = key;
        mark.Children.Clear();
        mark.Children.Add(step.State switch
        {
            StepState.Pending or StepState.Active when step.Prompt is not null => Make.Icon(Glyphs.Exclamation, 14, "IconCaution"),
            StepState.Pending => Make.Icon(Glyphs.Pending, 14, "IconTertiary"),
            StepState.Active when step.IsActiveRestore() => Make.Icon(Glyphs.Step(step.Kind), 14, null),
            StepState.Active => new ProgressRing { IsActive = true, Width = 14, Height = 14, MinWidth = 14, MinHeight = 14 },
            StepState.Complete => Make.Icon(Glyphs.Complete, 14, "IconSuccess"),
            StepState.NotStarted => Make.Icon(Glyphs.Exclamation, 14, "IconCritical"),
            StepState.Failed => Make.Icon(Glyphs.Failed, 14, "IconCritical"),
            StepState.Unconfirmed => Make.Icon(Glyphs.Unknown, 14, "IconCaution"),
            StepState.OnDevice => Make.Icon(Glyphs.Exclamation, 14, "IconCaution"),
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

    public void Show(IReadOnlyList<OperationStep> steps)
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
            rows[index].Show(steps[index]);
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
