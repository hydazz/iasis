using System.Net.Sockets;
using System.Text.Json;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;

namespace Iasis;

/// A port's sampled voltage, its current where the hub measures it, and observed changes.
public sealed partial class PowerTimeline : Window
{
    private const double Left = 44;
    private const double Top = 84;
    private Recording recording = new();
    private IReadOnlyList<TimelineSample> samples = [];
    private CancellationTokenSource? reader;
    private double? x;
    private readonly string name;
    private readonly Button export = new() { Content = "Export CSV…", IsEnabled = false };
    private readonly ComboBox range = new() { ItemsSource = Recording.Ranges.Select(s => $"{s} s").ToList(), SelectedIndex = 2 };
    private readonly Canvas chart = new() { Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent) };
    private readonly TextBlock voltageTitle = Make.Text("Voltage");
    private readonly TextBlock reading = new() { Foreground = Theme.Hue(Hue.Blue), Margin = new Thickness(8, 0, 20, 0) };
    private readonly TextBlock currentTitle = Make.Text("Current");
    private readonly TextBlock current = new() { Foreground = Theme.Hue(Hue.Amber), Margin = new Thickness(8, 0, 0, 0) };
    private readonly StackPanel legend = new() { Orientation = Orientation.Horizontal };
    private readonly TextBlock offset = Make.Text(style: "Secondary");
    private readonly Ellipse hover = new() { Width = 7, Height = 7, Fill = Theme.Hue(Hue.Blue) };
    private readonly Ellipse scanHover = new() { Width = 7, Height = 7, Fill = Theme.Hue(Hue.Amber) };
    private readonly Canvas strip = new() { Height = 36, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 32, 0, 0) };
    private readonly ToggleButton toggle = new() { Content = "Events" };
    private readonly ListView list = new() { Width = 224, SelectionMode = ListViewSelectionMode.Single, Visibility = Visibility.Collapsed };
    private readonly TextBlock measure = Make.Text();
    private List<TimedEvent> events = [];
    private (long Ms, int Index)? selected;
    private double voltStep;
    private double ampStep;
    private bool updating;

    private int Seconds => Recording.Ranges[range.SelectedIndex];
    private double Right => chart.ActualWidth - (recording.Scan is null ? 24 : 56);
    private double Bottom => chart.ActualHeight - 32;
    private double Scale => (Right - Left) / (Seconds * 1000);

    public PowerTimeline(AgentModel model, Device device)
    {
        name = $"{device.HubTitle} Port {device.Port.Number}";
        foreach (var item in new[] { voltageTitle, reading, currentTitle, current })
        {
            legend.Children.Add(item);
        }
        range.SelectionChanged += (_, _) => Draw();
        ToolTipService.SetToolTip(range, "Time Range");
        var error = Make.Text(style: "Critical", wrap: true);
        var run = new Button();
        run.Click += (_, _) =>
        {
            if (reader is null)
            {
                Start();
            }
            else
            {
                Stop();
            }
        };
        export.Click += Export;
        ToolTipService.SetToolTip(export, "Export the whole recording");
        var actions = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Right,
            Spacing = 8,
            Children = { toggle, export, run },
        };
        var header = new Grid { Margin = new Thickness(16, 0, 16, 0), Children = { range, actions } };
        AutomationProperties.SetName(list, "Events");
        toggle.Click += (_, _) =>
        {
            Make.Collapse(list, toggle.IsChecked != true);
            if (toggle.IsChecked != true)
            {
                list.SelectedIndex = -1;
            }
        };
        list.SelectionChanged += (_, _) =>
        {
            if (!updating)
            {
                selected = list.SelectedItem is ListViewItem { Tag: TimedEvent item } ? (item.Ms, item.Index) : null;
                Draw();
            }
        };
        var plot = new Grid { Children = { chart, strip, list } };
        plot.ColumnDefinitions.Add(new ColumnDefinition());
        plot.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(list, 1);
        var root = new Grid { Children = { header, error, plot } };
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(error, 1);
        Grid.SetRow(plot, 2);
        Chrome.Frame(this, $"{device.HubTitle} · Port {device.Port.Number}", root);
        WindowLayout.Place(this, 840, 470, 680, 355);
        chart.SizeChanged += (_, _) => Draw();
        chart.PointerMoved += (_, e) =>
        {
            var point = e.GetCurrentPoint(chart).Position;
            Inspect(point.Y >= Top && point.Y <= Bottom ? point.X : null);
        };
        chart.PointerExited += (_, _) => Inspect(null);

        Closed += (_, _) => Stop();
        Start();

        void Stop()
        {
            var active = reader;
            reader = null;
            active?.Cancel();
            run.Content = new SymbolIcon(Symbol.Play);
            ToolTipService.SetToolTip(run, "Start a new recording");
        }

        void Start()
        {
            recording = new Recording();
            selected = null;
            error.Text = "";
            x = null;
            Draw();
            run.Content = new SymbolIcon(Symbol.Stop);
            ToolTipService.SetToolTip(run, "Stop");
            reader = new CancellationTokenSource();
            _ = Follow(reader);
        }

        async Task Follow(CancellationTokenSource active)
        {
            var token = active.Token;
            var drawQueued = false;
            try
            {
                await foreach (var batch in model.Timeline(device.Serial, device.Port.Number, token))
                {
                    token.ThrowIfCancellationRequested();
                    recording.Append(batch);
                    if (!drawQueued)
                    {
                        drawQueued = DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () =>
                        {
                            drawQueued = false;
                            if (!token.IsCancellationRequested)
                            {
                                Draw();
                            }
                        });
                    }
                }
            }
            catch (Exception e)
            {
                if (!token.IsCancellationRequested)
                {
                    error.Text = e.Message;
                    Draw();
                }
            }
            finally
            {
                if (active == reader)
                {
                    Stop();
                }
                active.Dispose();
            }
        }
    }

    private async void Export(object sender, RoutedEventArgs args)
    {
        try
        {
            var csv = recording.Csv();
            if (await Pickers.Save(this, name, "CSV", ".csv") is { } file)
            {
                await File.WriteAllTextAsync(file, csv);
            }
        }
        catch (Exception error)
        {
            await Dialogs.Alert(this, "Export Failed", error.Message);
        }
    }

    private void Inspect(double? position)
    {
        if (samples.Count == 0 || Scale <= 0)
        {
            return;
        }
        x = position is >= Left && position <= Right ? position : null;
        var now = samples[^1].Ms;
        var time = now - (Right - (x ?? Right)) / Scale;
        var sample = x is null ? null : samples.LastOrDefault(s => s.Ms <= time);
        var scan = x is null ? null : samples.LastOrDefault(s => s.Current?.Ms <= time)?.Current;
        reading.Text = PowerReadings.Volts(x is null ? recording.AverageMv : sample?.Mv);
        current.Text = PowerReadings.Amps(x is null ? recording.Scan?.Ua : scan?.Ua);
        offset.Text = x is null ? "" : $"{((sample?.Ms ?? time) - now) / 1000:0.000} s";
        offset.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        Canvas.SetLeft(offset, Right - offset.DesiredSize.Width);
        Mark(hover, sample?.Ms, VoltHeight(sample?.Mv));
        Mark(scanHover, scan?.Ms, AmpHeight(scan?.Ua));

        void Mark(Ellipse dot, long? ms, double? height)
        {
            Make.Collapse(dot, height is null);
            if (ms is long at && height is double y)
            {
                Canvas.SetLeft(dot, Position(at) - dot.Width / 2);
                Canvas.SetTop(dot, y - dot.Height / 2);
            }
        }
    }

    private double Position(long ms) => Right - (samples[^1].Ms - ms) * Scale;

    private double? VoltHeight(int? mv) => mv is int value ? HeightAt(value / 1000d, voltStep) : null;

    private double? AmpHeight(int? ua) => ua is int value ? HeightAt(Math.Max(value, 0) / 1e6, ampStep) : null;

    private double HeightAt(double value, double step) => Bottom - (Bottom - Top) * value / (step * 4);

    /// One of 4 round steps from zero, so one grid serves both axes.
    private static double Step(double peak, double least)
    {
        var target = Math.Max(peak, least) / 4;
        var magnitude = Math.Pow(10, Math.Floor(Math.Log10(target)));
        double[] round = [1, 1.5, 2, 2.5, 3, 4, 5, 6, 7.5, 10];
        return round.First(step => step * magnitude >= target * 0.999_999) * magnitude;
    }

    private void Draw()
    {
        samples = recording.Latest(Seconds);
        export.IsEnabled = samples.Count > 0;
        chart.Children.Clear();
        var changes = TimedEvent.In(samples);
        toggle.IsEnabled = changes.Count > 0 || toggle.IsChecked == true;
        if (!events.SequenceEqual(changes))
        {
            events = changes;
            UpdateEvents();
        }
        if (samples.Count == 0 || Scale <= 0)
        {
            strip.Children.Clear();
            return;
        }
        var measures = recording.Scan is not null;
        voltStep = Step((samples.Max(s => s.Mv) ?? 0) / 1000d, 5);
        ampStep = Step((samples.Max(s => s.Current?.Ua) ?? 0) / 1e6, 0.1);
        Make.Collapse(currentTitle, !measures);
        Make.Collapse(current, !measures);
        Add(legend, 16, 7);
        Add(offset, 0, 7);
        Annotate(voltageTitle.Foreground);
        for (var step = 0; step <= 4; step++)
        {
            var y = Bottom - step * (Bottom - Top) / 4;
            var label = Make.Text($"{voltStep * step:0.###}", "CaptionSecondary");
            if (measures)
            {
                label.Foreground = reading.Foreground;
                var amps = Make.Text($"{ampStep * step:0.###}", "CaptionSecondary");
                amps.Foreground = current.Foreground;
                Add(amps, Right + 8, y - 9);
            }
            Add(label, 12, y - 9);
            chart.Children.Add(new Line { X1 = Left, X2 = Right, Y1 = y, Y2 = y, Stroke = voltageTitle.Foreground, StrokeThickness = 1, Opacity = 0.16 });
        }
        for (var step = 0; step <= 5; step++)
        {
            var seconds = -step * Seconds / 5.0;
            Add(Make.Text($"{seconds:0.#} s", "CaptionSecondary"), Right + seconds * 1000 * Scale - 12, Bottom + 3);
        }
        if (measures)
        {
            Trace(samples.Where(s => s.Current is not null).Select(s => (s.Current!.Ms, AmpHeight(s.Current.Ua))), current.Foreground);
        }
        Trace(samples.Select(s => (s.Ms, VoltHeight(s.Mv))), reading.Foreground);
        chart.Children.Add(scanHover);
        chart.Children.Add(hover);
        Inspect(x);

        void Trace(IEnumerable<(long Ms, double? Height)> points, Brush stroke)
        {
            Polyline? line = null;
            foreach (var (ms, height) in points)
            {
                // A missing reading breaks the line.
                if (height is not double y)
                {
                    line = null;
                    continue;
                }
                if (line is null)
                {
                    line = new Polyline { Stroke = stroke, StrokeThickness = 1.6 };
                    chart.Children.Add(line);
                }
                line.Points.Add(new Point(Position(ms), y));
            }
        }

        void Add(UIElement item, double left, double top)
        {
            Canvas.SetLeft(item, left);
            Canvas.SetTop(item, top);
            chart.Children.Add(item);
        }
    }

    private void UpdateEvents()
    {
        updating = true;
        list.Items.Clear();
        foreach (var item in events)
        {
            var time = DateTimeOffset.FromUnixTimeMilliseconds(item.Ms).ToLocalTime().ToString("HH:mm:ss.fff", System.Globalization.CultureInfo.CurrentCulture);
            var row = new ListViewItem
            {
                Tag = item,
                Content = new StackPanel
                {
                    Margin = new Thickness(0, 4, 0, 4),
                    Children =
                    {
                        Make.Text(time, "CaptionSecondary"),
                        Make.Text(item.Event.Label, item.Event.Fault ? "Critical" : null, wrap: true),
                    },
                },
            };
            AutomationProperties.SetName(row, $"{time}, {item.Event.Label}");
            list.Items.Add(row);
            if (selected == (item.Ms, item.Index))
            {
                list.SelectedItem = row;
            }
        }
        updating = false;
    }

    private void Annotate(Brush ink)
    {
        var labels = Annotation.Layout(events, ms => Position(ms) - Left, Right - Left, Measure);
        // Keep buttons alive across samples so a redraw cannot interrupt a click.
        while (strip.Children.Count > labels.Count)
        {
            strip.Children.RemoveAt(strip.Children.Count - 1);
        }
        for (var i = 0; i < labels.Count; i++)
        {
            var label = labels[i];
            if (strip.Children.Count == i)
            {
                var button = new Button { Padding = new Thickness(7, 3, 7, 3), Content = Make.Text() };
                button.Click += SelectEvent;
                strip.Children.Add(button);
            }
            var buttonView = (Button)strip.Children[i];
            var text = (TextBlock)buttonView.Content;
            var item = events[label.Representative];
            buttonView.Tag = label.Representative;
            buttonView.Width = label.Width;
            Canvas.SetLeft(buttonView, Left + label.Left);
            text.Text = label.Title;
            AutomationProperties.SetName(buttonView, label.Title);
            var highlighted = false;
            for (var j = label.First; j <= label.Last; j++)
            {
                var entry = events[j];
                var at = Position(entry.Ms);
                var active = selected == (entry.Ms, entry.Index);
                highlighted |= active;
                chart.Children.Add(new Line
                {
                    X1 = at,
                    X2 = at,
                    Y1 = Top - 16,
                    Y2 = active ? Bottom : Top,
                    Stroke = ink,
                    StrokeThickness = active ? 1.5 : 1,
                    Opacity = active ? 0.75 : 0.45,
                });
            }
            text.Style = item.Event.Fault && !highlighted ? Theme.Style("Critical") : null;
            buttonView.Style = Theme.Style(highlighted ? "AccentButtonStyle" : "DefaultButtonStyle");
        }

        double Measure(string title)
        {
            measure.Text = title;
            measure.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            return Math.Ceiling(measure.DesiredSize.Width) + 20;
        }
    }

    private void SelectEvent(object sender, RoutedEventArgs args)
    {
        toggle.IsChecked = true;
        Make.Collapse(list, false);
        var index = (int)((Button)sender).Tag;
        list.SelectedIndex = index;
        list.ScrollIntoView(list.Items[index]);
    }
}

/// A port's measured voltage, live while it's shown.
public sealed partial class VoltageRow() : FactRow("Voltage")
{
    private (DeviceId Port, uint? Session)? source;
    private CancellationTokenSource? reader;

    public async void Follow(AgentModel model, Device? device)
    {
        (DeviceId, uint?)? next = device is null ? null : (device.Id, device.Session);
        if (next == source)
        {
            return;
        }
        source = next;
        reader?.Cancel();
        reader = null;
        Value = PowerReadings.Volts(null);
        if (device is null)
        {
            return;
        }
        using var active = reader = new CancellationTokenSource();
        var token = active.Token;
        try
        {
            while (!token.IsCancellationRequested)
            {
                try
                {
                    long nextReading = 0;
                    await foreach (var batch in model.Timeline(device.Serial, device.Port.Number, token))
                    {
                        token.ThrowIfCancellationRequested();
                        var now = Environment.TickCount64;
                        if (batch.AverageMv is null || now >= nextReading ||
                            batch.Samples.Any(sample => sample.Events?.Any(e => !e.Observed || e.Fault) == true))
                        {
                            Value = PowerReadings.Volts(batch.AverageMv);
                            nextReading = batch.AverageMv is null ? 0 : now + 1000;
                        }
                    }
                }
                catch (Exception error) when (error is AgentUnavailableException or AgentRefusedException or IOException or SocketException)
                {
                    // Only the live reading reconnects. A recording ends at the failure.
                }
                token.ThrowIfCancellationRequested();
                Value = PowerReadings.Volts(null);
                await Task.Delay(TimeSpan.FromSeconds(1), token);
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        catch (JsonException)
        {
            if (!token.IsCancellationRequested)
            {
                Value = PowerReadings.Volts(null);
            }
        }
        finally
        {
            if (reader == active)
            {
                reader = null;
            }
        }
    }
}
