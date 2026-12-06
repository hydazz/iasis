using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Iasis;

/// General, Restore, Hubs and Images settings.
public sealed partial class SettingsWindow : Window
{
    private readonly AgentModel model;
    private readonly NavigationView navigation = new()
    {
        PaneDisplayMode = NavigationViewPaneDisplayMode.Left,
        IsSettingsVisible = false,
        IsBackButtonVisible = NavigationViewBackButtonVisible.Collapsed,
        IsPaneToggleButtonVisible = false,
        OpenPaneLength = 220,
    };
    private readonly ScrollViewer scroller = new();
    private SettingsPage? page;

    public SettingsWindow(App app, AgentModel model)
    {
        this.model = model;
        foreach (var (title, glyph) in new[] { ("General", Glyphs.Settings), ("Restore", Glyphs.Restore), ("Hubs", Glyphs.Hubs), ("Images", "\uEDA2") })
        {
            navigation.MenuItems.Add(new NavigationViewItem { Content = title, Tag = title, Icon = new FontIcon { Glyph = glyph } });
        }
        navigation.Content = scroller;
        navigation.SelectionChanged += (_, args) => Open((args.SelectedItem as NavigationViewItem)?.Tag as string ?? "General");
        Chrome.Frame(this, "Settings", navigation);
        WindowLayout.Place(this, 820, 640, 560, 400);
        model.Changed += Render;
        Activated += (_, args) =>
        {
            if (args.WindowActivationState != WindowActivationState.Deactivated)
            {
                page?.Activated();
            }
        };
        Closed += (_, _) => model.Changed -= Render;
        navigation.SelectedItem = navigation.MenuItems[0];
    }

    private void Open(string name)
    {
        page = name switch
        {
            "Restore" => new RestorePage(this, model),
            "Hubs" => new HubsPage(model),
            "Images" => new ImagesPage(this, model),
            _ => new GeneralPage(),
        };
        scroller.Content = new StackPanel
        {
            Padding = new Thickness(32, 8, 32, 32),
            MaxWidth = 1000,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            Children =
            {
                new TextBlock { Text = name, Style = Theme.Style("TitleTextBlockStyle"), Margin = new Thickness(0, 0, 0, 4) },
                page,
            },
        };
        scroller.ChangeView(null, 0, null, true);
        page.Render();
    }

    private void Render() => page?.Render();
}

/// A settings page that follows the agent's state while it is shown.
public abstract partial class SettingsPage : StackPanel
{
    protected SettingsPage()
    {
        Spacing = 4;
    }

    public abstract void Render();

    public virtual void Activated()
    {
    }

    protected void Section(string title) =>
        Children.Add(new TextBlock { Text = title, Style = Theme.Style("SectionHeader") });

    protected void Footer(string text) => Children.Add(new TextBlock
    {
        Text = text,
        Style = Theme.Style("CaptionSecondary"),
        TextWrapping = TextWrapping.Wrap,
        Margin = new Thickness(1, 4, 0, 0),
    });

    protected SettingsCard Card(string header, object? content = null, string? glyph = null)
    {
        var card = new SettingsCard { Header = header, Content = content };
        if (glyph is not null)
        {
            card.HeaderIcon = new FontIcon { Glyph = glyph };
        }
        Children.Add(card);
        return card;
    }

    protected static ToggleSwitch Toggle(Action<bool> changed)
    {
        var toggle = new ToggleSwitch();
        toggle.Toggled += (_, _) =>
        {
            if (toggle.Tag is not true)
            {
                changed(toggle.IsOn);
            }
        };
        return toggle;
    }

    /// Sets a switch without reporting it as the user's change.
    protected static void Set(ToggleSwitch toggle, bool on)
    {
        toggle.Tag = true;
        toggle.IsOn = on;
        toggle.Tag = null;
    }
}

public sealed partial class GeneralPage : SettingsPage
{
    private readonly ToggleSwitch openAtSignIn;

    public GeneralPage()
    {
        Section("Application");
        openAtSignIn = Toggle(enabled =>
        {
            OpenAtSignIn.Set(enabled);
            Render();
        });
        Card("Open at Sign-In", openAtSignIn).Description = "Start Iasis in the notification area when you sign in to Windows.";
    }

    /// Task Manager and Settings can change the startup entry while Iasis is open.
    public override void Activated() => Render();

    public override void Render() => Set(openAtSignIn, OpenAtSignIn.IsEnabled);
}
