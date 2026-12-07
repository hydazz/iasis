using System.Security.Cryptography;
using CommunityToolkit.WinUI.Controls;
using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace Iasis;

/// What happens after an erase, and the supervision identity.
public sealed partial class RestorePage : SettingsPage
{
    private readonly Window owner;
    private readonly AgentModel model;
    private readonly ToggleSwitch shutDown;
    private readonly ToggleSwitch advance;
    private readonly ToggleSwitch enroll;
    private readonly ComboBox language = new() { MinWidth = 220 };
    private readonly ComboBox region = new() { MinWidth = 220 };
    private readonly SettingsCard identity;
    private readonly MenuFlyoutItem create = new() { Text = "Create Identity" };
    private readonly MenuFlyoutItem export = new() { Text = "Export…" };
    private readonly MenuFlyoutItem copyFingerprint = new() { Text = "Copy Fingerprint" };
    private readonly DropDownButton identityActions = new() { Content = new FontIcon { Glyph = Glyphs.More, FontSize = 14 } };
    private readonly TextBlock problem = new() { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, Margin = new Thickness(1, 4, 0, 0) };
    private List<string> languages = [];
    private List<string> regions = [];
    private bool loading;

    public RestorePage(Window owner, AgentModel model)
    {
        this.owner = owner;
        this.model = model;
        Section("After Erasing a Mac");
        shutDown = Toggle(on => Change(new RestoreSettingsRequest(ShutdownMacs: on)));
        Card("Shut Down", shutDown);

        Section("iPhone and iPad Setup");
        advance = Toggle(on => Change(new RestoreSettingsRequest(AdvanceSetup: on)));
        Card("Advance Setup After Erase", advance);
        Card("Language", language);
        Card("Region", region);
        enroll = Toggle(on => Change(new RestoreSettingsRequest(Setup: new SetupChange(Enroll: on))));
        Card("Request Enrollment", enroll);
        Footer("These settings apply to restores started from the app, the CLI or the hub.");
        language.SelectionChanged += (_, _) =>
        {
            if (!loading && language.SelectedIndex >= 0)
            {
                var id = languages[language.SelectedIndex];
                Change(new RestoreSettingsRequest(Setup: new SetupChange(Language: id)));
            }
        };
        region.SelectionChanged += (_, _) =>
        {
            if (!loading && region.SelectedIndex >= 0
                && SetupChoices.Regions.FirstOrDefault(choice => choice.Id == regions[region.SelectedIndex]) is { } choice)
            {
                Change(new RestoreSettingsRequest(Setup: new SetupChange(Locale: choice.Locale)));
            }
        };

        Section("Supervision");
        var import = new MenuFlyoutItem { Text = "Import…" };
        create.Click += async (_, _) => await model.Send(new CreateSupervisionRequest());
        export.Click += (_, _) => Export();
        import.Click += (_, _) => Import();
        copyFingerprint.Click += (_, _) =>
        {
            if (Fingerprint(model.State?.Supervision) is { } fingerprint)
            {
                var package = new DataPackage();
                package.SetText(fingerprint);
                Clipboard.SetContent(package);
            }
        };
        identityActions.Flyout = new MenuFlyout { Items = { create, export, import, new MenuFlyoutSeparator(), copyFingerprint } };
        ToolTipService.SetToolTip(identityActions, "Identity Actions");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(identityActions, "Identity Actions");
        identity = Card("Identity", identityActions);
        Children.Add(problem);
        Footer("Add this certificate to an enrollment profile to let supervised devices pair without a Trust prompt.");
    }

    public override void Render()
    {
        RenderSettings(model.State?.RestoreSettings);

        var supervision = model.State?.Supervision;
        identityActions.IsEnabled = model.State is not null;
        create.IsEnabled = supervision is { Certificate: null, Problem: null };
        export.IsEnabled = supervision?.Certificate is not null;
        var fingerprint = Fingerprint(supervision);
        copyFingerprint.IsEnabled = fingerprint is not null;
        identity.Description = supervision?.Certificate is not null ? supervision.Name ?? "Unnamed" : "No Identity";
        ToolTipService.SetToolTip(identity, fingerprint is null ? null : $"SHA-256 {fingerprint}");
        problem.Text = supervision?.Problem ?? "";
        Make.Collapse(problem, supervision?.Problem is null);
    }

    /// Lists a language or region Iasis doesn't know first.
    private void RenderSettings(RestoreSettings? settings)
    {
        foreach (var control in new Control[] { shutDown, advance, language, region, enroll })
        {
            control.IsEnabled = settings is not null;
        }
        if (settings is null)
        {
            return;
        }
        loading = true;
        Set(shutDown, settings.ShutdownMacs);
        Set(advance, settings.AdvanceSetup);
        Set(enroll, settings.Setup.Enroll);

        var setup = settings.Setup;
        var languageChoices = SetupChoices.Languages.Select(choice => (choice.Id, choice.Name)).ToList();
        if (!languageChoices.Any(choice => choice.Id == setup.Language))
        {
            languageChoices.Insert(0, (setup.Language, SetupChoices.LanguageName(setup.Language)));
        }
        Fill(language, ref languages, languageChoices, setup.Language);
        var code = SetupChoices.Region(setup.Locale);
        var regionChoices = SetupChoices.Regions.Select(choice => (choice.Id, choice.Name)).ToList();
        if (!regionChoices.Any(choice => choice.Id == code))
        {
            regionChoices.Insert(0, (code, SetupChoices.RegionName(code) ?? setup.Locale));
        }
        Fill(region, ref regions, regionChoices, code);
        loading = false;
    }

    /// The controls show the agent's settings again if it refuses the change.
    private async void Change(RestoreSettingsRequest change)
    {
        if (!await model.Send(change))
        {
            Render();
        }
    }

    private static void Fill(ComboBox box, ref List<string> ids, List<(string Id, string Name)> choices, string selected)
    {
        var fresh = choices.Select(choice => choice.Id).ToList();
        if (!fresh.SequenceEqual(ids))
        {
            ids = fresh;
            box.ItemsSource = choices.Select(choice => choice.Name).ToList();
        }
        box.SelectedIndex = ids.IndexOf(selected);
    }

    private static string? Fingerprint(Supervision? supervision)
    {
        if (supervision?.Certificate is not { } certificate)
        {
            return null;
        }
        try
        {
            return string.Join(":", SHA256.HashData(Convert.FromBase64String(certificate)).Select(part => part.ToString("X2", System.Globalization.CultureInfo.InvariantCulture)));
        }
        catch (FormatException)
        {
            return null;
        }
    }

    private async void Export()
    {
        if (model.State?.Supervision is not { Certificate: { } certificate } supervision)
        {
            return;
        }
        var name = supervision.Name ?? "Unnamed";
        var options = new RadioButtons
        {
            Items = { "Certificate for an enrollment profile (.cer)", "Identity backup with private key (.p12)" },
            SelectedIndex = 0,
        };
        var warning = new TextBlock
        {
            Text = "Anyone with this file and its password can pair with devices that trust the certificate.",
            TextWrapping = TextWrapping.Wrap,
            Style = Theme.Style("Secondary"),
        };
        var approval = new TextBlock
        {
            Text = "Windows asks for an administrator's approval, then the iasis command asks for a password to protect the file.",
            TextWrapping = TextWrapping.Wrap,
        };
        var keyNotes = new StackPanel { Spacing = 12, Children = { warning, approval } };
        var dialog = new ContentDialog
        {
            Title = "Export Supervision Identity",
            Content = new StackPanel { Spacing = 12, Children = { options, keyNotes } },
            PrimaryButtonText = "Export…",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        };
        options.SelectionChanged += (_, _) => Make.Collapse(keyNotes, options.SelectedIndex != 1);
        Make.Collapse(keyNotes, true);
        if (await Dialogs.Show(dialog, owner) != ContentDialogResult.Primary)
        {
            return;
        }
        if (options.SelectedIndex == 0)
        {
            if (await Pickers.Save(owner, name, "Certificate", ".cer") is { } file)
            {
                await Write(file, Convert.FromBase64String(certificate));
            }
        }
        else if (await Pickers.Save(owner, name, "PKCS #12 Archive", ".p12") is { } file)
        {
            await TransferIdentity("export", file);
        }
    }

    private async Task Write(string file, byte[] data)
    {
        try
        {
            await File.WriteAllBytesAsync(file, data);
        }
        catch (Exception error)
        {
            model.Report(error);
        }
    }

    private async void Import()
    {
        if (await Pickers.Open(owner, ".p12", ".pfx") is not { } file)
        {
            return;
        }
        var dialog = new ContentDialog
        {
            Title = "Import Supervision Identity",
            Content = new TextBlock
            {
                Text = "Importing replaces this computer's supervision identity. Devices enrolled with its current certificate may ask you to tap Trust until they enroll with the new one.\n\nWindows asks for an administrator's approval, then the iasis command asks for the file's password.",
                TextWrapping = TextWrapping.Wrap,
            },
            PrimaryButtonText = "Replace…",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        };
        if (await Dialogs.Show(dialog, owner) == ContentDialogResult.Primary)
        {
            await TransferIdentity("import", file);
        }
    }

    private async Task TransferIdentity(string command, string file)
    {
        try
        {
            await Elevated.RunIasis("supervision", command, file);
        }
        catch (Exception error)
        {
            model.Report(error);
        }
    }
}
