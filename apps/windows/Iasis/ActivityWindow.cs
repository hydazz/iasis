using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.WinUI;
using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;

namespace Iasis;

/// Active and recent jobs, newest first, with the selected job's timing and steps in the inspector.
public sealed partial class ActivityWindow : Window
{
    private static readonly GridLength[] Columns =
    [
        new(170),
        new(2, GridUnitType.Star),
        new(120),
        new(44),
        new(2.2, GridUnitType.Star),
    ];

    private readonly AgentModel model;
    private readonly Segmented filter = new() { Margin = new Thickness(16, 0, 16, 0), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center };
    private readonly ObservableCollection<JobRow> rows = [];
    private readonly ListView list = new() { SelectionMode = ListViewSelectionMode.Single };
    private readonly Grid table = new();
    private readonly StackPanel empty = new() { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Spacing = 8 };
    private readonly TextBlock emptyTitle = new() { Style = Theme.Style("SubtitleTextBlockStyle"), HorizontalAlignment = HorizontalAlignment.Center };
    private readonly TextBlock emptyMessage = new() { Style = Theme.Style("Secondary"), TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center };
    private readonly JobInspector inspector;
    private readonly DetailsPane details;

    public ActivityWindow(App app, AgentModel model)
    {
        this.model = model;
        inspector = new JobInspector(model);
        filter.Items.Add(new SegmentedItem { Content = "Restores" });
        filter.Items.Add(new SegmentedItem { Content = "All Jobs" });
        filter.SelectedIndex = 1;
        filter.SelectionChanged += (_, _) => Render();
        var toggle = new AppBarToggleButton { Label = "Details", Icon = new FontIcon { Glyph = "\uE90D" } };
        ToolTipService.SetToolTip(toggle, "Show or hide details");
        var commands = new CommandBar
        {
            DefaultLabelPosition = CommandBarDefaultLabelPosition.Right,
            Background = new SolidColorBrush(Colors.Transparent),
            IsDynamicOverflowEnabled = false,
            OverflowButtonVisibility = CommandBarOverflowButtonVisibility.Collapsed,
            HorizontalAlignment = HorizontalAlignment.Right,
            Margin = new Thickness(0, 0, 4, 0),
            PrimaryCommands = { toggle },
        };
        var toolbar = new Grid { Children = { filter, commands } };

        var header = Row(Make.Text("Started", "CaptionSecondary"), Make.Text("Device", "CaptionSecondary"),
            Make.Text("Serial Number", "CaptionSecondary"), Make.Text("Port", "CaptionSecondary"),
            Make.Text("Operations", "CaptionSecondary"));
        // Lines up with the list items' margin and padding.
        header.Padding = new Thickness(20, 4, 16, 4);
        list.ItemsSource = rows;
        list.ItemContainerStyle = ItemStyle();
        list.SelectionChanged += (_, _) => RenderDetails();
        list.ContextRequested += CopySerial;
        table.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        table.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(list, 1);
        table.Children.Add(header);
        table.Children.Add(list);
        empty.Children.Add(emptyTitle);
        empty.Children.Add(emptyMessage);

        var overlayBase = new Border { Style = Theme.Style("PaneBase"), Visibility = Visibility.Collapsed };
        var split = new SplitView
        {
            PanePlacement = SplitViewPanePlacement.Right,
            DisplayMode = SplitViewDisplayMode.Inline,
            OpenPaneLength = 320,
            PaneBackground = new SolidColorBrush(Colors.Transparent),
            Pane = new Grid { Children = { overlayBase, new Border { Style = Theme.Style("Pane"), Child = inspector } } },
            Content = new Grid { Children = { table, empty } },
        };
        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(split, 1);
        root.Children.Add(toolbar);
        root.Children.Add(split);
        Chrome.Frame(this, "Activity", root);
        WindowLayout.Place(this, 1180, 570, 480, 300);
        details = new DetailsPane(root, split, toggle, overlayBase, list, 960, app.ActivityDetails);

        var dispatcher = DispatcherQueue;
        var clock = dispatcher.CreateTimer();
        clock.Interval = TimeSpan.FromSeconds(1);
        clock.Tick += (_, _) => inspector.Tick(DateTimeOffset.Now);
        clock.Start();
        model.Changed += Render;
        Closed += (_, _) =>
        {
            app.ActivityDetails = details.Preferred;
            model.Changed -= Render;
            clock.Stop();
        };
        Render();
    }

    /// A date and time to the second, as the current culture writes them.
    internal static string LocalTime(DateTimeOffset at) => at.ToLocalTime().ToString("G", CultureInfo.CurrentCulture);

    public void Reveal(JobRecord job)
    {
        // A list that hasn't loaded yet drops the selection.
        if (!list.IsLoaded)
        {
            void Loaded(object sender, RoutedEventArgs args)
            {
                list.Loaded -= Loaded;
                Reveal(job);
            }
            list.Loaded += Loaded;
            return;
        }
        if (job.Kind != JobKind.Restore)
        {
            filter.SelectedIndex = 1;
        }
        if (rows.FirstOrDefault(row => row.Id == job.Id) is { } match)
        {
            list.SelectedItem = match;
            details.Open();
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
        if (state is null)
        {
            emptyTitle.Text = "Agent Unavailable";
            emptyMessage.Text = model.ConnectionProblem ?? "Connecting to the Iasis agent…";
            Make.Collapse(emptyMessage, false);
            Make.Collapse(table, true);
            Make.Collapse(empty, false);
            inspector.Show(null, null);
            return;
        }
        var all = filter.SelectedIndex == 1;
        var jobs = Enumerable.Reverse(state.Jobs).Where(job => all || job.Kind == JobKind.Restore).ToList();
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
        emptyTitle.Text = state.Jobs.Count == 0 ? "No Recent Activity" : "No Recent Restores";
        Make.Collapse(emptyMessage, true);
        Make.Collapse(table, jobs.Count == 0);
        Make.Collapse(empty, jobs.Count > 0);
        RenderDetails();
    }

    private void RenderDetails()
    {
        var state = model.State;
        var job = list.SelectedItem is JobRow row ? state?.Jobs.FirstOrDefault(job => job.Id == row.Id) : null;
        var hub = job is null ? null : state!.Hubs.FirstOrDefault(hub => hub.Serial == job.Hub);
        inspector.Show(job, hub?.Title ?? job?.Hub);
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
            cells[column].VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(cells[column], column);
            row.Children.Add(cells[column]);
        }
        return row;
    }
}

/// One job in the Activity table.
public sealed partial class JobRow : Grid
{
    private readonly TextBlock started = Make.Text();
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
        var row = ActivityWindow.Row(started, name, serial, port, result);
        Children.Add(row);
    }

    public ulong Id { get; }

    public string? Serial { get; private set; }

    public void Show(JobRecord job)
    {
        var name = job.Device ?? "Apple Device";
        started.Text = ActivityWindow.LocalTime(job.StartedAt);
        icon.Glyph = Glyphs.Kind(job.DeviceKind);
        device.Text = name;
        ToolTipService.SetToolTip(device, name);
        Serial = job.Serial;
        serial.Text = job.Serial ?? "—";
        port.Text = job.Port.ToString(CultureInfo.CurrentCulture);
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
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(this, $"{name}, port {job.Port}, started {started.Text}, {summary}");
    }
}

/// Where the selected job ran, when, and its steps.
public sealed partial class JobInspector : UserControl
{
    private readonly ScrollViewer scroller = new() { HorizontalScrollMode = ScrollMode.Disabled };
    private readonly TextBlock empty = new()
    {
        Text = "No Selection",
        Style = Theme.Style("Secondary"),
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
    };
    private readonly FactRow hub = new("Hub");
    private readonly FactRow port = new("Port");
    private readonly FactRow started = new("Started");
    private readonly FactRow finished = new("Finished");
    private readonly FactRow duration = new("Duration");
    private readonly Button cancel = new() { Content = "Cancel Job" };
    private readonly StepList steps = new();
    private JobRecord? shown;

    public JobInspector(AgentModel model)
    {
        var page = new StackPanel { Spacing = 12, Padding = new Thickness(16, 12, 16, 16) };
        page.Children.Add(Card(new StackPanel { Spacing = 8, Children = { hub, port } }));
        page.Children.Add(Card(new StackPanel { Spacing = 8, Children = { started, finished, duration } }));
        page.Children.Add(cancel);
        cancel.Click += async (_, _) =>
        {
            if (shown is { CanCancel: true } job)
            {
                cancel.IsEnabled = false;
                try
                {
                    await model.Send(new CancelJobRequest(job.Id));
                }
                finally
                {
                    cancel.IsEnabled = true;
                }
            }
        };
        var heading = Make.Text("Steps", "BodyStrongTextBlockStyle");
        heading.Margin = new Thickness(1, 8, 0, -6);
        page.Children.Add(heading);
        page.Children.Add(Card(steps));
        scroller.Content = page;
        Content = new Grid { Children = { scroller, empty } };
        Show(null, null);
    }

    public void Show(JobRecord? job, string? hubTitle)
    {
        Make.Collapse(scroller, job is null);
        Make.Collapse(empty, job is not null);
        Make.Collapse(cancel, job?.CanCancel != true);
        if (job is null)
        {
            shown = null;
            return;
        }
        if (shown?.Id != job.Id)
        {
            scroller.ChangeView(null, 0, null, true);
        }
        shown = job;
        hub.Value = hubTitle ?? job.Hub;
        port.Value = job.Port.ToString(CultureInfo.CurrentCulture);
        started.Value = ActivityWindow.LocalTime(job.StartedAt);
        Make.Collapse(finished, job.FinishedAt is null);
        finished.Value = job.FinishedAt is { } at ? ActivityWindow.LocalTime(at) : "";
        duration.Label.Text = job.FinishedAt is null ? "Elapsed" : "Duration";
        steps.Show(job.Run.Steps);
        Tick(DateTimeOffset.Now);
    }

    public void Tick(DateTimeOffset now)
    {
        if (shown is { } job)
        {
            duration.Value = job.Duration(now).Abbreviated();
        }
        steps.Tick(now);
    }

    private static Border Card(UIElement child) => new() { Style = Theme.Style("Card"), Child = child };
}
