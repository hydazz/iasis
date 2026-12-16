using System.Collections.ObjectModel;
using CommunityToolkit.WinUI;
using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Windows.ApplicationModel.DataTransfer;

namespace Iasis;

/// Active and recent operations, newest first.
public sealed partial class ActivityWindow : Window
{
    private static readonly GridLength[] Columns =
    [
        new(2, GridUnitType.Star),
        new(120),
        new(44),
        new(2.2, GridUnitType.Star),
    ];

    private readonly AgentModel model;
    private readonly Segmented filter = new() { Margin = new Thickness(16, 4, 16, 8), HorizontalAlignment = HorizontalAlignment.Left };
    private readonly ObservableCollection<JobRow> rows = [];
    private readonly ListView list = new() { SelectionMode = ListViewSelectionMode.Single };
    private readonly Grid table = new();
    private readonly StackPanel empty = new() { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Spacing = 8 };
    private readonly TextBlock emptyTitle = new() { Style = Theme.Style("SubtitleTextBlockStyle"), HorizontalAlignment = HorizontalAlignment.Center };
    private readonly TextBlock emptyMessage = new() { Style = Theme.Style("Secondary"), TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center };
    private readonly TextBlock listEmpty = new()
    {
        Text = "No Recent Restores",
        Style = Theme.Style("Secondary"),
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
    };
    private readonly Border details = new() { Style = Theme.Style("DividerAbove"), MaxHeight = 220 };
    private readonly TextBlock detailsTitle = Make.Text("", "BodyStrongTextBlockStyle");
    private readonly StepList steps = new();
    private ulong? shownDetails;

    public ActivityWindow(AgentModel model)
    {
        this.model = model;
        filter.Items.Add(new SegmentedItem { Content = "Restores" });
        filter.Items.Add(new SegmentedItem { Content = "All Jobs" });
        filter.SelectedIndex = 1;
        filter.SelectionChanged += (_, _) => Render();

        var header = Row(Make.Text("Device", "CaptionSecondary"), Make.Text("Serial Number", "CaptionSecondary"),
            Make.Text("Port", "CaptionSecondary"), Make.Text("Operations", "CaptionSecondary"));
        // Lines up with the list items' margin and padding.
        header.Padding = new Thickness(20, 4, 16, 4);
        list.ItemsSource = rows;
        list.ItemContainerStyle = ItemStyle();
        list.SelectionChanged += (_, _) => RenderDetails();
        list.ContextRequested += CopySerial;
        var listArea = new Grid { Children = { list, listEmpty } };
        details.Child = new ScrollViewer
        {
            Content = new StackPanel { Spacing = 10, Padding = new Thickness(16, 12, 16, 16), Children = { detailsTitle, steps } },
        };
        table.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        table.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        table.RowDefinitions.Add(new RowDefinition());
        table.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetRow(header, 1);
        Grid.SetRow(listArea, 2);
        Grid.SetRow(details, 3);
        table.Children.Add(filter);
        table.Children.Add(header);
        table.Children.Add(listArea);
        table.Children.Add(details);
        empty.Children.Add(emptyTitle);
        empty.Children.Add(emptyMessage);
        Chrome.Frame(this, "Activity", new Grid { Children = { table, empty } });
        WindowLayout.Place(this, 720, 520, 480, 300);

        var dispatcher = DispatcherQueue;
        var clock = dispatcher.CreateTimer();
        clock.Interval = TimeSpan.FromSeconds(1);
        clock.Tick += (_, _) => steps.Tick(DateTimeOffset.Now);
        clock.Start();
        model.Changed += Render;
        Closed += (_, _) =>
        {
            model.Changed -= Render;
            clock.Stop();
        };
        Render();
    }

    public void Reveal(JobRecord job)
    {
        if (job.Kind != JobKind.Restore)
        {
            filter.SelectedIndex = 1;
        }
        if (rows.FirstOrDefault(row => row.Id == job.Id) is { } match)
        {
            list.SelectedItem = match;
            DispatcherQueue.TryEnqueue(() =>
            {
                if (ReferenceEquals(list.SelectedItem, match))
                {
                    list.ScrollIntoView(match);
                }
            });
        }
    }

    private void Render()
    {
        var state = model.State;
        var hasJobs = state is { Jobs.Count: > 0 };
        Make.Collapse(table, !hasJobs);
        Make.Collapse(empty, hasJobs);
        if (!hasJobs)
        {
            emptyTitle.Text = state is null ? "Agent Unavailable" : "No Recent Activity";
            emptyMessage.Text = state is null ? model.ConnectionProblem ?? "Connecting to the Iasis agent…" : "";
            Make.Collapse(emptyMessage, state is not null);
            rows.Clear();
            RenderDetails();
            return;
        }
        var all = filter.SelectedIndex == 1;
        var jobs = Enumerable.Reverse(state!.Jobs).Where(job => all || job.Kind == JobKind.Restore).ToList();
        for (var index = 0; index < jobs.Count; index++)
        {
            var job = jobs[index];
            var row = rows.Skip(index).FirstOrDefault(row => row.Id == job.Id);
            if (row is null)
            {
                row = new JobRow(job.Id);
                rows.Insert(index, row);
            }
            else if (rows.IndexOf(row) is var at && at != index)
            {
                rows.Move(at, index);
            }
            row.Show(job);
        }
        while (rows.Count > jobs.Count)
        {
            rows.RemoveAt(rows.Count - 1);
        }
        Make.Collapse(listEmpty, jobs.Count > 0);
        RenderDetails();
    }

    private void RenderDetails()
    {
        var state = model.State;
        var job = list.SelectedItem is JobRow row ? state?.Jobs.FirstOrDefault(job => job.Id == row.Id) : null;
        Make.Collapse(details, job is null);
        if (job is null || state is null)
        {
            shownDetails = null;
            return;
        }
        var hub = state.Hubs.FirstOrDefault(hub => hub.Serial == job.Hub);
        detailsTitle.Text = $"{hub?.Title ?? job.Hub} · Port {job.Port}";
        steps.Show(job.Run.Steps);
        if (shownDetails != job.Id && details.Child is ScrollViewer scroller)
        {
            scroller.ChangeView(null, 0, null, true);
        }
        shownDetails = job.Id;
    }

    private void CopySerial(UIElement sender, Microsoft.UI.Xaml.Input.ContextRequestedEventArgs args)
    {
        var row = args.OriginalSource as JobRow ?? (args.OriginalSource as FrameworkElement)?.FindAscendant<JobRow>();
        if (row?.Serial is not { } serial)
        {
            return;
        }
        args.Handled = true;
        list.SelectedItem = row;
        var copy = new MenuFlyoutItem { Text = "Copy Serial Number" };
        copy.Click += (_, _) =>
        {
            var package = new DataPackage();
            package.SetText(serial);
            Clipboard.SetContent(package);
        };
        var menu = new MenuFlyout { Items = { copy } };
        if (args.TryGetPosition(row, out var point))
        {
            menu.ShowAt(row, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(row);
        }
    }

    private static Style ItemStyle()
    {
        var style = new Style(typeof(ListViewItem)) { BasedOn = (Style)Application.Current.Resources["DefaultListViewItemStyle"] };
        style.Setters.Add(new Setter(Control.HorizontalContentAlignmentProperty, HorizontalAlignment.Stretch));
        return style;
    }

    internal static Grid Row(params FrameworkElement[] cells)
    {
        var row = new Grid { ColumnSpacing = 12 };
        for (var column = 0; column < cells.Length; column++)
        {
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = Columns[column] });
            Grid.SetColumn(cells[column], column);
            row.Children.Add(cells[column]);
        }
        return row;
    }
}

/// One job in the Activity table.
public sealed partial class JobRow : Grid
{
    private readonly FontIcon icon = Make.Icon(Glyphs.Unknown, 16);
    private readonly TextBlock device = Make.Text();
    private readonly TextBlock serial = Make.Text();
    private readonly TextBlock port = Make.Text();
    private readonly StackPanel result = new() { Spacing = 3 };

    public JobRow(ulong id)
    {
        Id = id;
        Padding = new Thickness(0, 6, 0, 6);
        icon.Margin = new Thickness(0, 0, 8, 0);
        var name = new KeepFirst { Children = { icon, device } };
        var row = ActivityWindow.Row(name, serial, port, result);
        Children.Add(row);
    }

    public ulong Id { get; }

    public string? Serial { get; private set; }

    public void Show(JobRecord job)
    {
        var name = job.Device ?? "Apple Device";
        icon.Glyph = Glyphs.Kind(job.DeviceKind);
        device.Text = name;
        ToolTipService.SetToolTip(device, name);
        Serial = job.Serial;
        serial.Text = job.Serial ?? "—";
        port.Text = job.Port.ToString(System.Globalization.CultureInfo.CurrentCulture);
        while (result.Children.Count > job.Operations.Count)
        {
            result.Children.RemoveAt(result.Children.Count - 1);
        }
        for (var i = 0; i < job.Operations.Count; i++)
        {
            if (i == result.Children.Count)
            {
                result.Children.Add(new OperationLine());
            }
            var op = job.Operations[i];
            ((OperationLine)result.Children[i]).Show(op, op.ActivityMark(job), op.Status);
        }
        var summary = string.Join(", ", job.Operations.Select(op => $"{op.Kind.Title()} {op.Status}"));
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, $"{name}, port {job.Port}, {summary}");
    }
}
