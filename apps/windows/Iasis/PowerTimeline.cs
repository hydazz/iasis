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

/// A port's sampled voltage and observed changes.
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
    private readonly TextBlock reading = new() { Foreground = Theme.Hue(Hue.Blue) };
    private readonly Ellipse hover = new() { Width = 7, Height = 7, Fill = Theme.Hue(Hue.Blue) };
    private readonly Canvas strip = new() { Height = 36, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 32, 0, 0) };
    private readonly ToggleButton toggle = new() { Content = "Events" };
    private readonly ListView list = new() { Width = 224, SelectionMode = ListViewSelectionMode.Single, Visibility = Visibility.Collapsed };
    private readonly TextBlock measure = Make.Text();
    private List<TimedEvent> events = [];
    private (long Ms, int Index)? selected;
    private double volts;
    private bool updating;

    private int Seconds => Recording.Ranges[range.SelectedIndex];
    private double Right => chart.ActualWidth - 24;
    private double Bottom => chart.ActualHeight - 32;
    private double Scale => (Right - Left) / (Seconds * 1000);

    public PowerTimeline(AgentModel model, Device device)
    {
        name = $"{device.HubTitle} Port {device.Port.Number}";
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
        var mv = x is null ? recording.AverageMv : sample?.Mv;
        reading.Text = x is null ? PowerReadings.Volts(mv) : $"{((sample?.Ms ?? time) - now) / 1000:0.000} s   {PowerReadings.Volts(mv)}";
        reading.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        Canvas.SetLeft(reading, Right - reading.DesiredSize.Width);
        Make.Collapse(hover, sample?.Mv is null);
        if (sample?.Mv is int voltage)
        {
            Canvas.SetLeft(hover, Position(sample.Ms) - hover.Width / 2);
            Canvas.SetTop(hover, HeightAt(voltage) - hover.Height / 2);
        }
    }

    private double Position(long ms) => Right - (samples[^1].Ms - ms) * Scale;

    private double HeightAt(int mv) => Bottom - (Bottom - Top) * mv / (1000 * volts);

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
        volts = Math.Max(1, Math.Ceiling((samples.Max(s => s.Mv) ?? 0) / 4000d)) * 4;
        var title = Make.Text("Voltage (V)");
        Add(title, 16, 7);
        Add(reading, 0, 7);
        Annotate(title.Foreground);
        for (var step = 0; step <= 4; step++)
        {
            var y = Bottom - step * (Bottom - Top) / 4;
            Add(Make.Text($"{volts * step / 4}", "CaptionSecondary"), 12, y - 9);
            chart.Children.Add(new Line { X1 = Left, X2 = Right, Y1 = y, Y2 = y, Stroke = title.Foreground, StrokeThickness = 1, Opacity = 0.16 });
        }
        for (var step = 0; step <= 5; step++)
        {
            var seconds = -step * Seconds / 5.0;
            Add(Make.Text($"{seconds:0.#} s", "CaptionSecondary"), Right + seconds * 1000 * Scale - 12, Bottom + 3);
        }
        var color = reading.Foreground;
        Polyline? line = null;
        foreach (var sample in samples)
        {
            // A missing reading breaks the line.
            if (sample.Mv is not int mv)
            {
                line = null;
                continue;
            }
            if (line is null)
            {
                line = new Polyline { Stroke = color, StrokeThickness = 1.6 };
                chart.Children.Add(line);
            }
            line.Points.Add(new Point(Position(sample.Ms), HeightAt(mv)));
        }
        chart.Children.Add(hover);
        Inspect(x);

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
