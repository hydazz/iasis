using System.Diagnostics;
using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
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
                model.ImportImage(file);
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
                card = new ImageCard(this);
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
            model.Perform(new RemoveRequest(image.Id));
        }
    }

    internal async void Inspect(Image image)
    {
        var models = new StackPanel { Spacing = 4 };
        foreach (var name in image.Models)
        {
            models.Children.Add(new TextBlock { Text = name, IsTextSelectionEnabled = true, TextWrapping = TextWrapping.Wrap });
        }
        var facts = new StackPanel
        {
            Spacing = 8,
            Children =
            {
                new FactRow("Build") { Value = image.Build },
                new FactRow("Size") { Value = Bytes.Format(image.Bytes) },
            },
        };
        var content = new StackPanel { Spacing = 12, Children = { facts } };
        if (image.InUse)
        {
            content.Children.Add(Make.Text("You can remove this image when the restore finishes.", "CaptionSecondary", wrap: true));
        }
        if (image.Path is { } path)
        {
            content.Children.Add(Make.Text(path, "CaptionSecondary", wrap: true));
            var reveal = new Button { Content = "Show in File Explorer" };
            reveal.Click += (_, _) => Process.Start("explorer.exe", $"/select,\"{path}\"");
            content.Children.Add(reveal);
        }
        var search = new TextBox { PlaceholderText = "Search by name or model identifier" };
        search.TextChanged += (_, _) =>
        {
            foreach (var label in models.Children.OfType<TextBlock>())
            {
                Make.Collapse(label, !label.Text.Contains(search.Text, StringComparison.OrdinalIgnoreCase));
            }
        };
        content.Children.Add(new TextBlock { Text = "Supported Models", Style = Theme.Style("BodyStrongTextBlockStyle"), Margin = new Thickness(0, 8, 0, 0) });
        content.Children.Add(search);
        content.Children.Add(models);
        var title = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 10,
            Children = { new FontIcon { Glyph = Glyphs.System(image.Os), FontSize = 20 }, new TextBlock { Text = image.Title() } },
        };
        var answer = await Dialogs.Show(new ContentDialog
        {
            Title = title,
            Content = new ScrollViewer { Content = content, MaxHeight = 360 },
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
}

/// One stored image or download.
internal sealed class ImageCard
{
    private readonly ImagesPage page;
    private readonly FontIcon icon = new();
    private readonly Button info = Subtle(Glyphs.Info);
    private readonly MarkView mark = new();
    private readonly Button cancel = Subtle(Glyphs.Cancel);
    private readonly TextBlock title = new();
    private readonly TextBlock build = new() { Style = Theme.Style("Secondary") };
    private readonly TextBlock description = new() { TextWrapping = TextWrapping.Wrap };
    private readonly TextBlock error = new() { Style = Theme.Style("CaptionSecondary"), TextWrapping = TextWrapping.Wrap, MaxLines = 2 };
    private Image image = new();

    public ImageCard(ImagesPage page)
    {
        this.page = page;
        var heading = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6, Children = { title, build } };
        Card = new SettingsCard { HeaderIcon = icon, Header = heading, Description = new StackPanel { Children = { description, error } } };
        ToolTipService.SetToolTip(info, "Show image details and supported models");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(info, "Get Info");
        ToolTipService.SetToolTip(cancel, "Cancel this download");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(cancel, "Cancel Download");
        var stop = cancel.Content;
        cancel.Content = mark;
        void ShowAction(DependencyObject sender, DependencyProperty property) =>
            cancel.Content = cancel.IsPointerOver || cancel.FocusState == FocusState.Keyboard ? stop : mark;
        cancel.RegisterPropertyChangedCallback(ButtonBase.IsPointerOverProperty, ShowAction);
        cancel.RegisterPropertyChangedCallback(UIElement.FocusStateProperty, ShowAction);
        Card.Content = new Grid { Children = { info, cancel } };
        info.Click += (_, _) => page.Inspect(image);
        cancel.Click += (_, _) => page.Remove(image);
        Card.ContextRequested += (_, args) =>
        {
            args.Handled = true;
            var menu = Menu();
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
        Make.Collapse(cancel, image.Ready);
        if (!image.Ready)
        {
            (mark.Mark, mark.Activity) = image.Error is not null
                ? (Mark.Failed, "Not Downloaded")
                : fetch?.Id == image.Id
                    ? (Mark.Progress(fetch.Fraction()), $"Downloading {fetch.Percent()}%")
                    : (Mark.Progress(0), "Waiting to Download");
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetHelpText(cancel, mark.Activity);
        }
    }

    private static Button Subtle(string glyph) => new()
    {
        Content = new FontIcon { Glyph = glyph, FontSize = 16 },
        Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
        BorderThickness = new Thickness(0),
        Padding = new Thickness(6),
    };

    private MenuFlyout Menu()
    {
        var menu = new MenuFlyout();
        if (image.Ready)
        {
            var reveal = new MenuFlyoutItem { Text = "Show in File Explorer", IsEnabled = image.Path is not null };
            reveal.Click += (_, _) => Process.Start("explorer.exe", $"/select,\"{image.Path}\"");
            var inspect = new MenuFlyoutItem { Text = "Get Info" };
            inspect.Click += (_, _) => page.Inspect(image);
            menu.Items.Add(reveal);
            menu.Items.Add(inspect);
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        var remove = new MenuFlyoutItem { Text = image.Ready ? "Remove Image" : "Cancel Download", IsEnabled = !image.InUse };
        remove.Click += (_, _) => page.Remove(image);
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
        var releases = new ListView { SelectionMode = ListViewSelectionMode.Single };
        var modelsState = Placeholder();
        var releasesState = Placeholder();
        var left = new Grid { Children = { models, modelsState.Panel } };
        var right = new Grid { Children = { releases, releasesState.Panel } };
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
            PrimaryButtonText = "Download",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
            IsPrimaryButtonEnabled = false,
        };
        dialog.Resources["ContentDialogMaxWidth"] = 760.0;
        List<CatalogModel> matches = [];
        List<Release> signed = [];
        var asking = 0;

        void ShowModels()
        {
            var text = search.Text.Trim();
            matches = catalog is null ? [] : catalog.Where(entry => text.Length == 0
                || entry.Name.Contains(text, StringComparison.CurrentCultureIgnoreCase)
                || entry.Identifier.Contains(text, StringComparison.CurrentCultureIgnoreCase)).ToList();
            models.ItemsSource = matches.Select(entry =>
            {
                var row = new StackPanel
                {
                    Orientation = Orientation.Horizontal,
                    Spacing = 10,
                    Children = { Make.Icon(Glyphs.Kind(entry.Kind), 16), new TextBlock { Text = entry.Name } },
                };
                ToolTipService.SetToolTip(row, entry.Identifier);
                return row;
            }).ToList();
            if (catalog is not null)
            {
                modelsState.Show(matches.Count == 0 ? ("No Results", $"No models match “{text}”.") : null);
            }
        }

        string? StatusOf(Release release)
        {
            var file = model.State?.Images.Images.Find(image => image.Id == release.Image && image.Error is null);
            return file is null ? null : file.Ready ? "Downloaded" : "Downloading…";
        }

        async void ShowReleases()
        {
            var ask = ++asking;
            signed = [];
            releases.ItemsSource = null;
            dialog.IsPrimaryButtonEnabled = false;
            if (models.SelectedIndex < 0 || models.SelectedIndex >= matches.Count)
            {
                releasesState.Show(("Select a Model", ""));
                return;
            }
            var identifier = matches[models.SelectedIndex].Identifier;
            releasesState.Busy();
            try
            {
                var found = await model.Releases(identifier);
                if (ask != asking)
                {
                    return;
                }
                signed = found;
                releases.ItemsSource = found.Select(release => new StackPanel
                {
                    Spacing = 2,
                    Padding = new Thickness(0, 4, 0, 4),
                    Children =
                    {
                        new TextBlock { Text = release.Title() },
                        Make.Text($"{release.Build} · {StatusOf(release) ?? Bytes.Format(release.Bytes)}", "CaptionSecondary"),
                    },
                }).ToList();
                releasesState.Show(found.Count == 0 ? ("No Signed Releases", "") : null);
                if (found.Count > 0)
                {
                    releases.SelectedIndex = 0;
                }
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
        releases.SelectionChanged += (_, _) => dialog.IsPrimaryButtonEnabled =
            releases.SelectedIndex >= 0 && releases.SelectedIndex < signed.Count && StatusOf(signed[releases.SelectedIndex]) is null;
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
        if (await Dialogs.Show(dialog, owner) == ContentDialogResult.Primary
            && models.SelectedIndex >= 0 && models.SelectedIndex < matches.Count
            && releases.SelectedIndex >= 0 && releases.SelectedIndex < signed.Count)
        {
            model.Perform(new DownloadRequest(matches[models.SelectedIndex].Identifier, signed[releases.SelectedIndex].Build));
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
