using System.Net.Sockets;
using System.Text.Json;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;

namespace Iasis;

/// A port's sampled voltage and observed changes.
public sealed partial class PowerTimeline : Window
{
    private const double Left = 44;
    private const double Top = 40;
    private Recording recording = new();
    private IReadOnlyList<TimelineSample> samples = [];
    private CancellationTokenSource? reader;
    private double? x;
    private readonly string name;
    private readonly Button export = new() { Content = "Export CSV…", IsEnabled = false };
    private readonly ComboBox range = new() { ItemsSource = Recording.Ranges.Select(s => $"{s} s").ToList(), SelectedIndex = 2 };
    private readonly Canvas chart = new() { Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent) };
    private readonly TextBlock reading = new() { Foreground = Theme.Hue(Hue.Blue), TextAlignment = TextAlignment.Right, Width = 68 };
    private readonly TextBlock marker = Make.Text(style: "CaptionSecondary");
    private readonly Line cursor = new() { StrokeThickness = 1, Opacity = 0.65, Y1 = Top };

    private int Seconds => Recording.Ranges[range.SelectedIndex];
    private double Right => chart.ActualWidth - 24;
    private double Bottom => chart.ActualHeight - 53;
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
            Children = { export, run },
        };
        var header = new Grid { Margin = new Thickness(16, 0, 16, 0), Children = { range, actions } };
        var root = new Grid { Children = { header, error, chart } };
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(error, 1);
        Grid.SetRow(chart, 2);
        Chrome.Frame(this, $"{device.HubTitle} · Port {device.Port.Number}", root);
        WindowLayout.Place(this, 680, 460, 460, 355);
        chart.SizeChanged += (_, _) => Draw();
        chart.PointerMoved += (_, e) => Inspect(e.GetCurrentPoint(chart).Position.X);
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
        cursor.X1 = cursor.X2 = x ?? 0;
        Make.Collapse(cursor, x is null);
        var now = samples[^1].Ms;
        var time = now - (Right - (x ?? Right)) / Scale;
        reading.Text = PowerReadings.Volts(x is null ? recording.AverageMv : samples.LastOrDefault(s => s.Ms <= time)?.Mv);
        var nearest = samples.Where(s => s.Event is not null).MinBy(s => Math.Abs(time - s.Ms));
        marker.Text = nearest is null ? "" : $"Observed at {(nearest.Ms - now) / 1000.0:0.00} s · {nearest.Event}";
    }

    private void Draw()
    {
        samples = recording.Latest(Seconds);
        export.IsEnabled = samples.Count > 0;
        chart.Children.Clear();
        if (samples.Count == 0 || Scale <= 0)
        {
            return;
        }
        var now = samples[^1].Ms;
        var volts = Math.Max(1, Math.Ceiling((samples.Max(s => s.Mv) ?? 0) / 4000d)) * 4;
        var title = Make.Text("Voltage");
        cursor.Stroke = title.Foreground;
        Add(title, 16, 9);
        Add(reading, Right - reading.Width, 9);
        for (var step = 0; step <= 4; step++)
        {
            var y = Bottom - step * (Bottom - Top) / 4;
            Add(Make.Text($"{volts * step / 4}", "CaptionSecondary"), 12, y - 9);
            chart.Children.Add(new Line { X1 = Left, X2 = Right, Y1 = y, Y2 = y, Stroke = title.Foreground, StrokeThickness = 1, Opacity = 0.16 });
        }
        for (var step = 0; step <= 5; step++)
        {
            var seconds = step * Seconds / 5.0;
            Add(Make.Text($"{-seconds:0.#} s", "CaptionSecondary"), Right - seconds * 1000 * Scale - 12, Bottom + 3);
        }
        var color = reading.Foreground;
        Polyline? line = null;
        foreach (var sample in samples)
        {
            var at = Right - (now - sample.Ms) * Scale;
            if (sample.Event is not null)
            {
                chart.Children.Add(new Line { X1 = at, X2 = at, Y1 = Top, Y2 = Bottom, Stroke = title.Foreground, StrokeThickness = 1, StrokeDashArray = new DoubleCollection { 3, 3 }, Opacity = 0.6 });
            }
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
            line.Points.Add(new Point(at, Bottom - (Bottom - Top) * mv / (1000 * volts)));
        }
        Add(marker, 16, chart.ActualHeight - 22);
        cursor.Y2 = Bottom;
        chart.Children.Add(cursor);
        Inspect(x);

        void Add(UIElement item, double left, double top)
        {
            Canvas.SetLeft(item, left);
            Canvas.SetTop(item, top);
            chart.Children.Add(item);
        }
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
                    await foreach (var batch in model.Timeline(device.Serial, device.Port.Number, token))
                    {
                        token.ThrowIfCancellationRequested();
                        Value = PowerReadings.Volts(batch.AverageMv);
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
