using System.Diagnostics;
using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Image = Iasis.Agent.Image;

namespace Iasis;

/// Stored restore images, downloads and imports.
public sealed partial class ImagesPage : SettingsPage
{
    private readonly Window owner;
    private readonly AgentModel model;
    private readonly StackPanel list = new() { Spacing = 4 };
    private readonly Dictionary<string, ImageCard> cards = [];
    private readonly SettingsCard importing = new() { HeaderIcon = new FontIcon { Glyph = Glyphs.Archive } };
    private readonly MarkView importMark = new();
    private readonly SettingsCard none = new() { Header = "No Images" };
    private readonly SettingsCard unavailable = new();
    private readonly TextBlock summary = new() { Style = Theme.Style("Secondary"), VerticalAlignment = VerticalAlignment.Center };
    private readonly DropDownButton add = new() { Content = "Add Image" };
    private readonly StackPanel footer;

    public ImagesPage(Window owner, AgentModel model)
    {
        this.owner = owner;
        this.model = model;
        Margin = new Thickness(0, 24, 0, 0);
        importing.Content = importMark;
        Children.Add(unavailable);
        Children.Add(list);
        var download = new MenuFlyoutItem { Text = "Download…" };
        var fromFile = new MenuFlyoutItem { Text = "From File…" };
        download.Click += (_, _) => ReleasePicker.Show(owner, model);
        fromFile.Click += async (_, _) =>
        {
            if (await Pickers.OpenImage(owner) is { } file)
            {
                await model.ImportImage(file);
            }
        };
        add.Flyout = new MenuFlyout { Items = { download, fromFile }, Placement = FlyoutPlacementMode.BottomEdgeAlignedRight };
        var line = new Grid { ColumnSpacing = 12, Margin = new Thickness(0, 8, 0, 0) };
        line.ColumnDefinitions.Add(new ColumnDefinition());
        line.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(add, 1);
        line.Children.Add(summary);
        line.Children.Add(add);
        footer = new StackPanel
        {
            Spacing = 8,
            Children =
            {
                line,
                new TextBlock
                {
                    Text = "Missing IPSWs download automatically during restore.",
                    Style = Theme.Style("CaptionSecondary"),
                    TextWrapping = TextWrapping.Wrap,
                },
            },
        };
        Children.Add(footer);
    }

    public override void Render()
    {
        var store = model.State?.Images;
        var available = store is { Error: null };
        unavailable.Header = store?.Error ?? "Agent Not Running";
        Make.Collapse(unavailable, available);
        Make.Collapse(list, !available);
        Make.Collapse(footer, !available);
        if (store is null || !available)
        {
            return;
        }
        var shown = new List<UIElement>();
        foreach (var image in store.Images)
        {
            if (!cards.TryGetValue(image.Id, out var card))
            {
                card = new ImageCard(model, this);
                cards[image.Id] = card;
            }
            card.Show(image, store.Fetch);
            shown.Add(card.Card);
        }
        foreach (var gone in cards.Keys.Except(store.Images.Select(image => image.Id)).ToList())
        {
            cards.Remove(gone);
        }
        if (model.Importing is { } import)
        {
            importing.Header = import.Name;
            var (mark, text) = import.Sent < import.Bytes
                ? (Mark.Progress(import.Fraction), $"Adding {(int)(import.Fraction * 100)}%")
                : (Mark.Progress(null), "Checking");
            importMark.Mark = mark;
            importMark.Activity = text;
            shown.Add(importing);
        }
        if (store.Images.Count == 0 && model.Importing is null)
        {
            shown.Add(none);
        }
        if (!list.Children.SequenceEqual(shown))
        {
            list.Children.Clear();
            foreach (var element in shown)
            {
                list.Children.Add(element);
            }
        }
        summary.Text = ImageTitles.Summary(store.Images);
    }

    internal void Remove(Image image)
    {
        if (!image.InUse)
        {
            model.Perform(image.Ready ? new RemoveRequest(image.Id) : new CancelDownloadRequest(image.Id));
        }
    }

    internal async void Inspect(Image image)
    {
        var models = new StackPanel { Spacing = 4 };
        foreach (var entry in image.Models)
        {
            models.Children.Add(ModelLabel(entry));
        }
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(Make.Text(Bytes.Format(image.Bytes), "Secondary"));
        if (image.InUse)
        {
            content.Children.Add(Make.Text("You can remove this image when the restore finishes.", "CaptionSecondary", wrap: true));
        }
        if (image.Path is { } path)
        {
            var filename = Make.Text(System.IO.Path.GetFileName(path), "CaptionSecondary", wrap: true);
            filename.IsTextSelectionEnabled = true;
            ToolTipService.SetToolTip(filename, path);
            content.Children.Add(filename);
            var reveal = new Button { Content = "Show in File Explorer" };
            reveal.Click += (_, _) => Process.Start("explorer.exe", $"/select,\"{path}\"");
            content.Children.Add(reveal);
        }
        var search = new TextBox { PlaceholderText = "Search by name or model identifier" };
        search.TextChanged += (_, _) =>
        {
            foreach (var label in models.Children.OfType<FrameworkElement>())
            {
                if (label.Tag is CatalogModel entry)
                {
                    Make.Collapse(label, !entry.Matches(search.Text));
                }
            }
        };
        content.Children.Add(new TextBlock { Text = "Supported Models", Style = Theme.Style("BodyStrongTextBlockStyle"), Margin = new Thickness(0, 8, 0, 0) });
        content.Children.Add(search);
        content.Children.Add(new ScrollViewer { Content = models, MaxHeight = 245 });
        var title = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 10,
            Children = { new FontIcon { Glyph = Glyphs.System(image.Os), FontSize = 20 }, new TextBlock { Text = $"{image.Title()} ({image.Build})" } },
        };
        var answer = await Dialogs.Show(new ContentDialog
        {
            Title = title,
            Content = content,
            SecondaryButtonText = "Remove Image",
            IsSecondaryButtonEnabled = !image.InUse,
            CloseButtonText = "Done",
            DefaultButton = ContentDialogButton.Close,
        }, owner);
        if (answer == ContentDialogResult.Secondary)
        {
            Remove(image);
        }
    }

    internal static FrameworkElement ModelLabel(CatalogModel entry)
    {
        var row = new Grid { Tag = entry, ColumnSpacing = 8 };
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.Children.Add(Make.Text(entry.Name, wrap: true));
        if (entry.Ambiguous)
        {
            var id = Make.Text(entry.Identifier, "CaptionSecondary");
            Grid.SetColumn(id, 1);
            row.Children.Add(id);
        }
        ToolTipService.SetToolTip(row, entry.Identifier);
        return row;
    }
}

/// One action slot in the picker, library and downloads flyout.
internal sealed class DownloadControl
{
    private readonly MarkView progress = new();
    private readonly FontIcon cancel = Make.Icon(Glyphs.Cancel);
    private readonly FontIcon symbol = Make.Icon(Glyphs.Download);
    private readonly FontIcon check = Make.Icon("\uE73E");
    private Request? action;
    private bool transferring;

    private readonly Button button = IconButton();

    internal static Button IconButton() => new()
    {
        Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
        BorderThickness = new Thickness(0),
        Padding = new Thickness(6),
    };

    public Grid View { get; }

    public DownloadControl(AgentModel model)
    {
        View = new Grid { Children = { button, check } };
        ToolTipService.SetToolTip(check, "Downloaded");
        AutomationProperties.SetName(check, "Downloaded");
        button.Click += (_, _) => model.Perform(action);
        button.RegisterPropertyChangedCallback(ButtonBase.IsPointerOverProperty, ShowAction);
        button.RegisterPropertyChangedCallback(UIElement.FocusStateProperty, ShowAction);
    }

    private void ShowAction(DependencyObject sender, DependencyProperty property) => Refresh();

    private void Refresh()
    {
        if (button.IsEnabled && action is CancelDownloadRequest && (button.IsPointerOver || button.FocusState == FocusState.Keyboard))
        {
            button.Content = cancel;
        }
        else
        {
            button.Content = transferring ? progress : symbol;
        }
    }

    public void Show(Image? image, Fetch? fetch, DownloadRequest? download = null)
    {
        var ready = image?.Ready == true;
        Make.Collapse(check, !ready);
        Make.Collapse(button, ready);
        transferring = false;
        string text;
        if (image is null)
        {
            action = download;
            symbol.Glyph = Glyphs.Download;
            text = "Download";
        }
        else if (ready)
        {
            action = null;
            return;
        }
        else if (image.Error is { } error)
        {
            action = new RetryDownloadRequest(image.Id);
            symbol.Glyph = "\uE72C";
            text = $"Retry Download\n{error}";
        }
        else
        {
            action = new CancelDownloadRequest(image.Id);
            if (fetch?.Id == image.Id)
            {
                transferring = true;
                progress.Mark = Mark.Progress(fetch.Fraction());
                text = $"Downloading {fetch.Percent()}%";
            }
            else
            {
                symbol.Glyph = "\uE823";
                text = "Queued";
            }
            text += image.InUse ? " · Required by a restore" : " · Cancel Download";
        }
        button.IsEnabled = image?.InUse != true && action is not null;
        ToolTipService.SetToolTip(button, text);
        AutomationProperties.SetName(button, text);
        Refresh();
    }
}

/// One stored image or download.
internal sealed class ImageCard
{
    private readonly ImagesPage? page;
    private readonly FontIcon icon = new();
    private readonly Button info = DownloadControl.IconButton();
    private readonly DownloadControl download;
    private readonly TextBlock title = new();
    private readonly TextBlock build = new() { Style = Theme.Style("Secondary") };
    private readonly TextBlock description = new() { TextWrapping = TextWrapping.Wrap };
    private readonly TextBlock error = new() { Style = Theme.Style("CaptionSecondary"), TextWrapping = TextWrapping.Wrap, MaxLines = 2 };
    private Image image = new();

    public ImageCard(AgentModel model, ImagesPage? page = null)
    {
        this.page = page;
        download = new DownloadControl(model);
        var heading = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6, Children = { title, build } };
        Card = new SettingsCard { Header = heading, Description = new StackPanel { Children = { description, error } } };
        Card.Content = new Grid { Children = { info, download.View } };
        if (page is null)
        {
            return;
        }
        Card.HeaderIcon = icon;
        info.Content = Make.Icon(Glyphs.Info);
        ToolTipService.SetToolTip(info, "Show image details and supported models");
        AutomationProperties.SetName(info, "Get Info");
        info.Click += (_, _) => page.Inspect(image);
        Card.ContextRequested += (_, args) =>
        {
            args.Handled = true;
            var menu = Menu(image);
            if (args.TryGetPosition(Card, out var point))
            {
                menu.ShowAt(Card, new FlyoutShowOptions { Position = point });
            }
            else
            {
                menu.ShowAt(Card);
            }
        };
    }

    /// A subclass would take ButtonBase's style: the XAML type system can't see code-only types.
    public SettingsCard Card { get; }

    public void Show(Image image, Fetch? fetch)
    {
        this.image = image;
        icon.Glyph = Glyphs.System(image.Os);
        title.Text = image.Title();
        build.Text = $"({image.Build})";
        description.Text = image.Subtitle(fetch);
        var failure = image.Ready ? null : image.Error;
        error.Text = failure ?? "";
        Make.Collapse(error, failure is null);
        Make.Collapse(info, !image.Ready);
        Make.Collapse(download.View, image.Ready);
        if (!image.Ready)
        {
            download.Show(image, fetch);
        }
    }

    public void Tick(Fetch? fetch, DateTimeOffset now)
    {
        if (fetch?.Id == image.Id)
        {
            description.Text = image.Summary is { } name ? $"{name} · {fetch.Detail(now)}" : fetch.Detail(now);
        }
    }

    private MenuFlyout Menu(Image image)
    {
        var menu = new MenuFlyout();
        if (image.Ready)
        {
            var reveal = new MenuFlyoutItem { Text = "Show in File Explorer", IsEnabled = image.Path is not null };
            reveal.Click += (_, _) => Process.Start("explorer.exe", $"/select,\"{image.Path}\"");
            var inspect = new MenuFlyoutItem { Text = "Get Info" };
            inspect.Click += (_, _) => page?.Inspect(image);
            menu.Items.Add(reveal);
            menu.Items.Add(inspect);
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        var remove = new MenuFlyoutItem { Text = image.Ready ? "Remove Image" : image.Error is null ? "Cancel Download" : "Dismiss", IsEnabled = !image.InUse };
        remove.Click += (_, _) => page?.Remove(image);
        menu.Items.Add(remove);
        return menu;
    }
}

/// Chooses a model from the catalog and one of its signed releases to download.
internal static class ReleasePicker
{
    public static async void Show(Window owner, AgentModel model)
    {
        List<CatalogModel>? catalog = null;
        var search = new AutoSuggestBox
        {
            PlaceholderText = "Search by name or model identifier",
            QueryIcon = new SymbolIcon(Symbol.Find),
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(search, "Search Models");
        var models = new ListView { SelectionMode = ListViewSelectionMode.Single };
        var releases = new StackPanel { Spacing = 10, Padding = new Thickness(12) };
        var modelsState = Placeholder();
        var releasesState = Placeholder();
        var left = new Grid { Children = { models, modelsState.Panel } };
        var right = new Grid { Children = { new ScrollViewer { Content = releases }, releasesState.Panel } };
        var columns = new Grid { ColumnSpacing = 12, Height = 380 };
        columns.ColumnDefinitions.Add(new ColumnDefinition());
        columns.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(250) });
        var rightCard = new Border { Style = Theme.Style("Card"), Padding = new Thickness(0, 4, 0, 4), Child = right };
        Grid.SetColumn(rightCard, 1);
        columns.Children.Add(new Border { Style = Theme.Style("Card"), Padding = new Thickness(0, 4, 0, 4), Child = left });
        columns.Children.Add(rightCard);
        var dialog = new ContentDialog
        {
            Title = "Download Image",
            Content = new StackPanel { Spacing = 12, Children = { search, columns } },
            CloseButtonText = "Done",
            DefaultButton = ContentDialogButton.Close,
        };
        dialog.Resources["ContentDialogMaxWidth"] = 760.0;
        List<CatalogModel> matches = [];
        var controls = new List<(Release Release, DownloadControl Control)>();
        var asking = 0;

        void ShowModels()
        {
            var text = search.Text.Trim();
            matches = catalog?.Where(entry => entry.Matches(text)).ToList() ?? [];
            models.ItemsSource = matches.Select(entry =>
            {
                var row = new Grid { ColumnSpacing = 10 };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                row.ColumnDefinitions.Add(new ColumnDefinition());
                row.Children.Add(Make.Icon(Glyphs.Kind(entry.Kind), 16));
                var label = ImagesPage.ModelLabel(entry);
                Grid.SetColumn(label, 1);
                row.Children.Add(label);
                return row;
            }).ToList();
            if (catalog is not null)
            {
                modelsState.Show(matches.Count == 0 ? ("No Results", $"No models match “{text}”.") : null);
            }
        }

        string? identifier = null;
        void UpdateDownloads()
        {
            var store = model.State?.Images;
            foreach (var (release, control) in controls)
            {
                var file = store?.Images.Find(i => i.Id == release.Image);
                control.Show(file, store?.Fetch, identifier is not null && store is { Error: null }
                    ? new DownloadRequest(identifier, release.Build) : null);
            }
        }

        async void ShowReleases()
        {
            var ask = ++asking;
            controls.Clear();
            releases.Children.Clear();
            if (models.SelectedIndex < 0 || models.SelectedIndex >= matches.Count)
            {
                releasesState.Show(("Select a Model", ""));
                return;
            }
            identifier = matches[models.SelectedIndex].Identifier;
            releasesState.Busy();
            try
            {
                var found = await model.Releases(identifier);
                if (ask != asking)
                {
                    return;
                }
                foreach (var release in found)
                {
                    var control = new DownloadControl(model);
                    controls.Add((release, control));
                    var row = new Grid { ColumnSpacing = 6 };
                    row.ColumnDefinitions.Add(new ColumnDefinition());
                    row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                    row.Children.Add(new StackPanel
                    {
                        Spacing = 2,
                        Children = { Make.Text(release.Title()), Make.Text($"{release.Build} · {Bytes.Format(release.Bytes)}", "CaptionSecondary") },
                    });
                    Grid.SetColumn(control.View, 1);
                    row.Children.Add(control.View);
                    releases.Children.Add(row);
                }
                UpdateDownloads();
                releasesState.Show(null);
            }
            catch (Exception error)
            {
                if (ask == asking)
                {
                    releasesState.Show(("Releases Unavailable", error.Message));
                }
            }
        }

        search.TextChanged += (_, _) => ShowModels();
        models.SelectionChanged += (_, _) => ShowReleases();
        dialog.Opened += async (_, _) =>
        {
            modelsState.Busy();
            releasesState.Show(("Select a Model", ""));
            try
            {
                var connected = model.State?.Hubs.SelectMany(hub => hub.Ports).Select(port => port.Model).ToHashSet();
                catalog = (await model.Catalog()).OrderByDescending(entry => connected?.Contains(entry.Identifier) == true)
                    .ThenBy(entry => entry.Name, Comparer<string>.Create(Numeric.Compare)).ToList();
                ShowModels();
            }
            catch (Exception error)
            {
                modelsState.Show(("Catalog Unavailable", error.Message));
            }
        };
        model.Changed += UpdateDownloads;
        try
        {
            await Dialogs.Show(dialog, owner);
        }
        finally
        {
            model.Changed -= UpdateDownloads;
            asking++;
        }
    }

    private static Status Placeholder() => new();

    /// The empty, busy or failed state over a list.
    private sealed class Status
    {
        private readonly TextBlock title = new() { Style = Theme.Style("BodyStrongTextBlockStyle"), HorizontalAlignment = HorizontalAlignment.Center, TextAlignment = TextAlignment.Center };
        private readonly TextBlock message = new() { Style = Theme.Style("Secondary"), TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center };
        private readonly ProgressRing ring = new() { IsActive = true };

        public Status()
        {
            Panel = new StackPanel
            {
                Spacing = 6,
                Padding = new Thickness(16),
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
                Children = { ring, title, message },
            };
        }

        public StackPanel Panel { get; }

        public void Busy()
        {
            Make.Collapse(Panel, false);
            Make.Collapse(ring, false);
            Make.Collapse(title, true);
            Make.Collapse(message, true);
        }

        public void Show((string Title, string Message)? state)
        {
            Make.Collapse(Panel, state is null);
            Make.Collapse(ring, true);
            title.Text = state?.Title ?? "";
            message.Text = state?.Message ?? "";
            Make.Collapse(title, false);
            Make.Collapse(message, string.IsNullOrEmpty(state?.Message));
        }
    }
}
