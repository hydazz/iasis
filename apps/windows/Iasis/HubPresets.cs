using CommunityToolkit.WinUI;
using Iasis.Agent;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Windows.System;
using Hub = Iasis.Agent.Hub;

namespace Iasis;

/// Every port's power policy, saved under a name to apply later or to start the hub with.
public sealed partial class HubPresets : StackPanel
{
    private readonly AgentModel model;
    private readonly Window owner;
    private readonly string serial;
    /// A row for each preset in `shown`, then one for a preset being added.
    private readonly ListView names = new() { SelectionMode = ListViewSelectionMode.Single, Padding = new Thickness(0, 4, 0, 4) };
    /// What the selected preset gives each port, by port number.
    private readonly StackPanel preview = new() { Spacing = 8, Margin = new Thickness(12, 14, 12, 14) };
    private List<string> previewed = [];
    private readonly Button add = DownloadControl.IconButton();
    private readonly Button remove = DownloadControl.IconButton();
    private readonly Button apply = new() { Content = "Apply", HorizontalAlignment = HorizontalAlignment.Right };
    private readonly ComboBox boot = new() { Header = "Boot Preset", HorizontalAlignment = HorizontalAlignment.Stretch };
    private List<Preset> shown = [];
    private Hub? hub;
    /// The preset on show. It stays while a new one is named, for cancelling to return to.
    private string? selection;
    /// A preset to show once the hub reports it.
    private string? saved;
    private bool placing;

    public HubPresets(Window owner, AgentModel model, string serial)
    {
        this.owner = owner;
        this.model = model;
        this.serial = serial;
        Spacing = 8;

        add.Content = Make.Icon(Glyphs.Add);
        AutomationProperties.SetName(add, "Add");
        ToolTipService.SetToolTip(add, "Add");
        remove.Content = Make.Icon(Glyphs.Remove);
        AutomationProperties.SetName(remove, "Remove");
        ToolTipService.SetToolTip(remove, "Remove");
        AutomationProperties.SetName(names, "Presets");
        names.ItemContainerStyle = ActivityWindow.ItemStyle();

        var panes = new Grid { MinHeight = 168 };
        panes.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(112) });
        panes.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        panes.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var bar = new Grid { Padding = new Thickness(6), ColumnSpacing = 2 };
        bar.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        bar.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        bar.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var box = new Grid();
        box.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        box.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        box.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Place(panes, names, column: 0);
        Place(panes, new Border { Width = 1, Style = Theme.Style("Divider") }, column: 1);
        Place(panes, preview, column: 2);
        Place(bar, add, column: 0);
        Place(bar, remove, column: 1);
        Place(bar, apply, column: 2);
        Place(box, panes, row: 0);
        Place(box, new Border { Height = 1, Style = Theme.Style("Divider") }, row: 1);
        Place(box, bar, row: 2);
        Children.Add(new Border { Style = Theme.Style("Card"), Padding = new Thickness(0), Child = box });
        Children.Add(boot);

        names.SelectionChanged += (_, _) =>
        {
            if (placing)
            {
                return;
            }
            if (Selected is { } preset)
            {
                selection = preset.Name;
            }
            Preview();
        };
        // The list keeps Enter for itself, so take the keys on the way down to a row. The name
        // editor inside a row has its own.
        names.PreviewKeyDown += (_, args) =>
        {
            if (args.Key is VirtualKey.Enter or VirtualKey.F2 && args.OriginalSource is ListViewItem && names.SelectedItem is PresetRow row)
            {
                args.Handled = true;
                Rename(row);
            }
        };
        names.DoubleTapped += (_, args) => Rename(Row(args.OriginalSource));
        names.ContextRequested += Menu;
        add.Click += (_, _) => Add();
        remove.Click += (_, _) => Remove(Selected);
        apply.Click += (_, _) => Apply(Selected);
        boot.SelectionChanged += (_, _) =>
        {
            if (!placing)
            {
                SetBoot();
            }
        };
    }

    private Preset? Selected => names.SelectedItem is PresetRow { Preset: { } name } ? shown.Find(preset => preset.Name == name) : null;

    private static void Place(Grid grid, FrameworkElement element, int column = 0, int row = 0)
    {
        Grid.SetColumn(element, column);
        Grid.SetRow(element, row);
        grid.Children.Add(element);
    }

    private static PresetRow? Row(object source) => source as PresetRow ?? (source as FrameworkElement)?.FindAscendant<PresetRow>();

    public void Show(Hub current)
    {
        hub = current;
        add.IsEnabled = !current.PresetsFull;
        var same = shown.Count == current.Presets.Count && shown.Zip(current.Presets).All(pair =>
            pair.First.Name == pair.Second.Name && pair.First.Boot == pair.Second.Boot &&
            pair.First.Active == pair.Second.Active && pair.First.Display.SequenceEqual(pair.Second.Display));
        shown = current.Presets;
        if (same)
        {
            Preview();
        }
        else
        {
            List();
        }
    }

    /// Lists the presets again, which also ends any naming.
    private void List()
    {
        placing = true;
        names.Items.Clear();
        foreach (var preset in shown)
        {
            names.Items.Add(new PresetRow(preset.Name, preset.Active));
        }
        var index = shown.FindIndex(preset => preset.Name == saved);
        if (index >= 0)
        {
            saved = null;
        }
        else
        {
            // Follow the list when the preset on show leaves it.
            index = shown.FindIndex(preset => preset.Name == selection);
            index = index >= 0 ? index : shown.FindIndex(preset => preset.Active);
            index = index >= 0 ? index : Math.Min(shown.Count - 1, 0);
        }
        selection = shown.ElementAtOrDefault(index)?.Name;
        names.SelectedIndex = index;
        placing = false;
        Preview();
        PlaceBoot();
    }

    /// Shows what the selection gives each port, and what the buttons can do with it.
    private void Preview()
    {
        var preset = Selected;
        // A new preset stores the policies in effect.
        var adding = names.SelectedItem is PresetRow { Preset: null };
        var policies = preset?.Display ?? (adding ? hub?.Display.Policies : null) ?? [];
        if (!previewed.SequenceEqual(policies))
        {
            previewed = policies;
            preview.Children.Clear();
            foreach (var (policy, index) in policies.Select((policy, index) => (policy, index)))
            {
                var row = new FactRow($"{index + 1}") { Value = policy };
                AutomationProperties.SetName(row.Label, $"Port {index + 1}");
                preview.Children.Add(row);
            }
        }
        remove.IsEnabled = preset is not null;
        apply.IsEnabled = preset is { Active: false };
    }

    private void Add()
    {
        if (names.Items.OfType<PresetRow>().Any(row => row.Preset is null))
        {
            return;
        }
        var row = new PresetRow(null, false);
        names.Items.Add(row);
        names.SelectedItem = row;
        Rename(row);
    }

    private void Rename(PresetRow? row) =>
        // Ending can come from the list changing, so the list changes after it.
        row?.Edit(typed => DispatcherQueue.TryEnqueue(() => Named(row.Preset, typed)));

    /// Takes the name typed into a row. An empty or unchanged one leaves things as they were.
    private async void Named(string? was, string typed)
    {
        if (typed.Length > 0 && typed != was && hub is { } current)
        {
            if (was is null ? await Save(current, typed) : await model.Send(new RenamePresetRequest(serial, was, typed)))
            {
                saved = typed;
            }
        }
        List();
        names.Focus(FocusState.Programmatic);
    }

    /// Stores the policies in effect under a name. Saving over the boot preset changes what the
    /// hub starts with.
    private async Task<bool> Save(Hub current, string name)
    {
        var boots = current.Presets.Any(preset => preset.Boot && preset.Name == name) &&
            current.Ports.Any(port => port.PowerPolicy.Mode == PolicyMode.Supply);
        var confirmed = !boots || await Dialogs.Confirm(owner, model, Hazard.BootPreset, "Boot With These Settings?", "Save");
        return confirmed && await model.Send(new SavePresetRequest(serial, name));
    }

    private void Menu(UIElement sender, ContextRequestedEventArgs args)
    {
        if (Row(args.OriginalSource) is not { Preset: not null } row)
        {
            return;
        }
        args.Handled = true;
        names.SelectedItem = row;
        var rename = new MenuFlyoutItem { Text = "Rename" };
        rename.Click += (_, _) => Rename(row);
        var overwrite = new MenuFlyoutItem
        {
            Text = "Overwrite",
            IsEnabled = shown.Any(preset => preset.Name == row.Preset && !preset.Active),
        };
        overwrite.Click += async (_, _) =>
        {
            if (hub is { } current && row.Preset is { } name)
            {
                await Save(current, name);
            }
        };
        var removing = new MenuFlyoutItem { Text = "Remove" };
        removing.Click += (_, _) => Remove(Selected);
        var menu = new MenuFlyout { Items = { rename, overwrite, removing } };
        if (args.TryGetPosition(row, out var point))
        {
            menu.ShowAt(row, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(row);
        }
    }

    /// Shows the agent's boot preset in the picker.
    private void PlaceBoot()
    {
        placing = true;
        boot.ItemsSource = shown.Select(preset => preset.Name).Prepend("None").ToList();
        boot.SelectedIndex = shown.FindIndex(preset => preset.Boot) + 1;
        Make.Collapse(boot, shown.Count == 0);
        placing = false;
    }

    private void Remove(Preset? preset)
    {
        if (preset is not null)
        {
            model.Perform(new RemovePresetRequest(serial, preset.Name));
        }
    }

    private async void Apply(Preset? preset)
    {
        if (preset is not null &&
            (!preset.Supplies() || await Dialogs.Confirm(owner, model, Hazard.PowerSupply, $"Apply {preset.Name}?", "Apply")))
        {
            model.Perform(new ApplyPresetRequest(serial, preset.Name));
        }
    }

    private async void SetBoot()
    {
        var preset = shown.ElementAtOrDefault(boot.SelectedIndex - 1);
        var confirmed = preset?.Supplies() != true ||
            await Dialogs.Confirm(owner, model, Hazard.BootPreset, $"Boot With {preset.Name}?", "Boot With Preset");
        if (!confirmed || !await model.Send(new SetBootPresetRequest(serial, preset?.Name)))
        {
            PlaceBoot();
        }
    }
}

/// A preset's name in the list, typed in place when it's added or renamed.
internal sealed partial class PresetRow : Grid
{
    private readonly TextBlock name;
    private TextBox? field;

    public PresetRow(string? preset, bool active)
    {
        Preset = preset;
        AutomationProperties.SetName(this, preset ?? "New Preset");
        name = Make.Text(preset ?? "");
        name.VerticalAlignment = VerticalAlignment.Center;
        ColumnSpacing = 8;
        ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Children.Add(name);
        if (active)
        {
            var applied = Make.Icon(Glyphs.Check);
            AutomationProperties.SetName(applied, "Applied");
            SetColumn(applied, 1);
            Children.Add(applied);
        }
    }

    /// Null for the preset being added.
    public string? Preset { get; }

    /// Takes a name in place and reports it once: Enter or leaving keeps what's typed, Escape
    /// the name it had.
    public void Edit(Action<string> named)
    {
        if (field is not null)
        {
            return;
        }
        var typing = new TextBox { Text = Preset ?? "", PlaceholderText = "Name", VerticalAlignment = VerticalAlignment.Center };
        Make.LimitToHubText(typing);
        AutomationProperties.SetName(typing, "Name");
        void End(bool keep)
        {
            if (field is not null)
            {
                field = null;
                named(keep ? typing.Text.Trim() : Preset ?? "");
            }
        }
        typing.KeyDown += (_, args) =>
        {
            if (args.Key is VirtualKey.Enter or VirtualKey.Escape)
            {
                args.Handled = true;
                End(args.Key == VirtualKey.Enter);
            }
        };
        typing.LostFocus += (_, _) => End(true);
        typing.Loaded += (_, _) =>
        {
            typing.Focus(FocusState.Programmatic);
            typing.SelectAll();
        };
        field = typing;
        Make.Collapse(name, true);
        Children.Add(typing);
    }
}
