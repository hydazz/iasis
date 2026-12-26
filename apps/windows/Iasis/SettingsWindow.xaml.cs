using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace Iasis;

public sealed partial class SettingsWindow : Window
{
    private readonly AgentModel model;
    private bool rendering;

    public SettingsWindow(AgentModel model)
    {
        this.model = model;
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        Chrome.Decorate(this);
        WindowLayout.Place(this, 820, 640, 560, 400);

        Navigation.SelectionChanged += (_, args) =>
        {
            var restore = ReferenceEquals(args.SelectedItem, Restore);
            Heading.Text = (string)(restore ? Restore : General).Content;
            Make.Collapse(GeneralSettings, restore);
            Make.Collapse(RestoreSettings, !restore);
            Scroller.ChangeView(null, 0, null, true);
            if (restore)
            {
                ShowRestore();
            }
            else
            {
                ShowStartup();
            }
        };
        Navigation.SelectedItem = General;
        Activated += (_, args) =>
        {
            // Task Manager can change the startup entry while Settings is open.
            if (args.WindowActivationState != WindowActivationState.Deactivated && General.IsSelected)
            {
                ShowStartup();
            }
        };
        Startup.Toggled += (_, _) =>
        {
            if (!rendering)
            {
                OpenAtSignIn.Set(Startup.IsOn);
                ShowStartup();
            }
        };

        ShutDown.Toggled += (_, _) => Change(new(ShutdownMacs: ShutDown.IsOn));
        Advance.Toggled += (_, _) => Change(new(AdvanceSetup: Advance.IsOn));
        Enroll.Toggled += (_, _) => Change(new(Setup: new SetupChange(Enroll: Enroll.IsOn)));
        Languages.SelectionChanged += (_, _) =>
        {
            if (Languages.SelectedItem is SetupLanguageChoice language)
            {
                Change(new(Setup: new SetupChange(Language: language.Id)));
            }
        };
        Regions.SelectionChanged += (_, _) =>
        {
            if (Regions.SelectedItem is SetupRegionChoice region)
            {
                Change(new(Setup: new SetupChange(Locale: region.Locale)));
            }
        };
        CreateIdentity.Click += (_, _) => model.Perform(new CreateSupervisionRequest());
        ExportIdentity.Click += (_, _) => Export();
        ImportIdentity.Click += (_, _) => Import();
        CopyFingerprint.Click += (_, _) =>
        {
            if (model.State?.Supervision.Fingerprint is { } fingerprint)
            {
                var package = new DataPackage();
                package.SetText(fingerprint);
                Clipboard.SetContent(package);
            }
        };
        model.SettingsChanged += ShowRestore;
        Closed += (_, _) => model.SettingsChanged -= ShowRestore;
    }

    private void ShowStartup()
    {
        rendering = true;
        Startup.IsOn = OpenAtSignIn.IsEnabled;
        rendering = false;
    }

    private void ShowRestore()
    {
        if (!Restore.IsSelected)
        {
            return;
        }
        rendering = true;
        var state = model.State;
        ShutDown.IsEnabled = Advance.IsEnabled = Enroll.IsEnabled = Languages.IsEnabled = Regions.IsEnabled = state is not null;
        if (state?.RestoreSettings is { } settings)
        {
            ShutDown.IsOn = settings.ShutdownMacs;
            Advance.IsOn = settings.AdvanceSetup;
            Enroll.IsOn = settings.Setup.Enroll;
            var setup = settings.Setup;
            var region = SetupChoices.Region(setup.Locale);
            Select(Languages, SetupChoices.Languages, choice => choice.Id == setup.Language,
                () => new(setup.Language, SetupChoices.LanguageName(setup.Language)));
            Select(Regions, SetupChoices.Regions, choice => choice.Id == region,
                () => new(region, SetupChoices.RegionName(region) ?? setup.Locale, setup.Locale));
        }
        rendering = false;

        var supervision = state?.Supervision;
        IdentityActions.IsEnabled = state is not null;
        CreateIdentity.IsEnabled = supervision is { Certificate: null, Problem: null };
        ExportIdentity.IsEnabled = supervision?.Certificate is not null;
        var fingerprint = supervision?.Fingerprint;
        CopyFingerprint.IsEnabled = fingerprint is not null;
        Identity.Description = supervision?.Certificate is not null ? supervision.Name ?? "Unnamed" : "No Identity";
        ToolTipService.SetToolTip(Identity, fingerprint is null ? null : $"SHA-256 {fingerprint}");
        Problem.Text = supervision?.Problem ?? "";
        Make.Collapse(Problem, supervision?.Problem is null);
    }

    // Keep an unrecognised language or region visible until the operator changes it.
    private static void Select<T>(ComboBox box, IReadOnlyList<T> choices, Func<T, bool> matches, Func<T> unknown) where T : class
    {
        var selected = choices.FirstOrDefault(matches);
        if (selected is null)
        {
            selected = unknown();
            box.ItemsSource = choices.Prepend(selected).ToList();
        }
        else
        {
            box.ItemsSource = choices;
        }
        box.SelectedItem = selected;
    }

    private async void Change(RestoreSettingsRequest change)
    {
        if (!rendering && !await model.Send(change))
        {
            ShowRestore();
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
        if (await Dialogs.Show(dialog, this) != ContentDialogResult.Primary)
        {
            return;
        }
        if (options.SelectedIndex == 0)
        {
            if (await Pickers.Save(this, name, "Certificate", ".cer") is { } file)
            {
                await Write(file, Convert.FromBase64String(certificate));
            }
        }
        else if (await Pickers.Save(this, name, "PKCS #12 Archive", ".p12") is { } file)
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
        if (await Pickers.Open(this, ".p12", ".pfx") is not { } file)
        {
            return;
        }
        var dialog = new ContentDialog
        {
            Title = "Import Supervision Identity",
            Content = new TextBlock
            {
                Text = "Importing replaces the supervision identity. Devices enrolled with the current certificate may ask you to tap Trust until they enroll with the new one.\n\nWindows asks for an administrator's approval, then the iasis command asks for the file's password.",
                TextWrapping = TextWrapping.Wrap,
            },
            PrimaryButtonText = "Replace…",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        };
        if (await Dialogs.Show(dialog, this) == ContentDialogResult.Primary)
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
