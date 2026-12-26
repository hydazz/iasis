using Iasis.Agent;
using Iasis.Devices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Iasis;

/// Chooses a model from the catalog and one of its signed releases to download.
public sealed partial class ReleasePicker : ContentDialog
{
    private readonly AgentModel model;
    private List<CatalogModel>? catalog;
    private CancellationTokenSource? loading;

    public ReleasePicker(AgentModel model)
    {
        this.model = model;
        InitializeComponent();
        Opened += LoadCatalog;
        Closed += (_, _) =>
        {
            loading?.Cancel();
            model.ImagesChanged -= UpdateDownloads;
        };
    }

    private async void LoadCatalog(ContentDialog sender, ContentDialogOpenedEventArgs args)
    {
        model.ImagesChanged += UpdateDownloads;
        using var request = new CancellationTokenSource();
        loading = request;
        try
        {
            var connected = model.State?.Hubs.SelectMany(hub => hub.Ports).Select(port => port.Model).ToHashSet();
            var found = await model.Catalog(request.Token);
            request.Token.ThrowIfCancellationRequested();
            catalog = found.OrderByDescending(entry => connected?.Contains(entry.Identifier) == true)
                .ThenBy(entry => entry.Name, Comparer<string>.Create(Numeric.Compare)).ToList();
            ShowModels();
        }
        catch (OperationCanceledException) when (request.IsCancellationRequested) { }
        catch (Exception error)
        {
            ModelMessage.Text = $"Catalog Unavailable\n{error.Message}";
        }
        finally
        {
            loading = null;
            LoadingModels.IsActive = false;
        }
    }

    private void Filter(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => ShowModels();

    private void ShowModels()
    {
        if (catalog is null)
        {
            return;
        }
        var text = Search.Text.Trim();
        var matches = catalog.Where(entry => entry.Matches(text)).ToList();
        var previous = Models.SelectedItem as CatalogModel;
        // Replacing ItemsSource briefly clears the selection even when it still matches.
        Models.SelectionChanged -= SelectModel;
        Models.ItemsSource = matches;
        Models.SelectedItem = previous is not null && matches.Contains(previous) ? previous : null;
        Models.SelectionChanged += SelectModel;
        ModelMessage.Text = matches.Count == 0 ? $"No Results\nNo models match “{text}”." : "";
        if (previous is not null && Models.SelectedItem is null)
        {
            ClearReleases();
        }
    }

    private void ClearReleases()
    {
        loading?.Cancel();
        Releases.ItemsSource = null;
        LoadingReleases.IsActive = false;
        ReleaseMessage.Text = "Select a Model";
    }

    private async void SelectModel(object sender, SelectionChangedEventArgs args)
    {
        ClearReleases();
        if (Models.SelectedItem is not CatalogModel entry)
        {
            return;
        }
        using var request = new CancellationTokenSource();
        loading = request;
        LoadingReleases.IsActive = true;
        ReleaseMessage.Text = "";
        try
        {
            var found = await model.Releases(entry.Identifier, request.Token);
            request.Token.ThrowIfCancellationRequested();
            Releases.ItemsSource = found.Select(release => new ReleaseRow(model, entry, release)).ToList();
            UpdateDownloads();
            ReleaseMessage.Text = found.Count == 0 ? "No Downloads" : "";
        }
        catch (Exception error)
        {
            if (!request.IsCancellationRequested)
            {
                ReleaseMessage.Text = $"Releases Unavailable\n{error.Message}";
            }
        }
        finally
        {
            if (loading == request)
            {
                loading = null;
                LoadingReleases.IsActive = false;
            }
        }
    }

    private void UpdateDownloads()
    {
        foreach (var row in Releases.Items.OfType<ReleaseRow>())
        {
            row.Update(model.State?.Images);
        }
    }
}

public sealed class ReleaseRow(AgentModel model, CatalogModel entry, Release release)
{
    private readonly DownloadControl download = new(model);

    public string Title => release.Title();
    public string Detail => $"{release.Build} · {Bytes.Format(release.Bytes)}";
    public Grid Action => download.View;

    public void Update(ImageStore? store) =>
        download.Show(store?.Images.Find(image => image.Id == release.Image), store?.Fetch,
            store is { Error: null } ? new DownloadRequest(entry.Identifier, release.Build) : null);
}
