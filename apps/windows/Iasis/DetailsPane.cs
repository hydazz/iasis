using CommunityToolkit.WinUI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace Iasis;

/// The trailing details pane beside a list, or over it in a narrow window. Picking a row opens it.
internal sealed class DetailsPane
{
    private readonly SplitView split;
    private readonly AppBarToggleButton toggle;
    private readonly UIElement overlayBase;
    private readonly double narrowWidth;
    private bool narrow;
    private bool openOnRelease;

    public DetailsPane(FrameworkElement root, SplitView split, AppBarToggleButton toggle, UIElement overlayBase, ListViewBase list, double narrowWidth, bool preferred)
    {
        this.split = split;
        this.toggle = toggle;
        this.overlayBase = overlayBase;
        this.narrowWidth = narrowWidth;
        Preferred = preferred;
        split.IsPaneOpen = preferred;
        toggle.IsChecked = preferred;
        toggle.Click += (_, _) =>
        {
            var open = toggle.IsChecked == true;
            if (!narrow)
            {
                Preferred = open;
            }
            split.IsPaneOpen = open;
        };
        // Widening from the overlay closes the pane on its own, even when it should stay beside the list.
        split.PaneClosing += (_, args) => args.Cancel = !narrow && Preferred;
        split.PaneClosed += (_, _) => toggle.IsChecked = false;
        root.SizeChanged += Resize;
        // List items handle pointer input for selection, so these see only handled events.
        list.AddHandler(UIElement.TappedEvent, new TappedEventHandler(Tapped), true);
        list.AddHandler(UIElement.DoubleTappedEvent, new DoubleTappedEventHandler(DoubleTapped), true);
        list.AddHandler(UIElement.PointerReleasedEvent, new PointerEventHandler(PointerReleased), true);
    }

    /// Whether the pane shows while the window is wide enough for it.
    public bool Preferred { get; private set; }

    public void Open()
    {
        if (!narrow)
        {
            Preferred = true;
        }
        split.IsPaneOpen = true;
        toggle.IsChecked = true;
    }

    private static bool OnItem(object source) =>
        source is ListViewItem || (source as DependencyObject)?.FindAscendant<ListViewItem>() is not null;

    private void Resize(object sender, SizeChangedEventArgs args)
    {
        var isNarrow = args.NewSize.Width < narrowWidth;
        if (isNarrow == narrow && args.PreviousSize.Width > 0)
        {
            return;
        }
        narrow = isNarrow;
        split.DisplayMode = narrow ? SplitViewDisplayMode.Overlay : SplitViewDisplayMode.Inline;
        overlayBase.Visibility = narrow ? Visibility.Visible : Visibility.Collapsed;
        split.IsPaneOpen = !narrow && Preferred;
        toggle.IsChecked = split.IsPaneOpen;
    }

    private void Tapped(object sender, TappedRoutedEventArgs args)
    {
        if (!narrow && OnItem(args.OriginalSource))
        {
            Open();
        }
    }

    private void DoubleTapped(object sender, DoubleTappedRoutedEventArgs args)
    {
        if (!OnItem(args.OriginalSource))
        {
            return;
        }
        // A mouse double-click arrives on the second press. Opened then, the overlay pane would
        // take the release as a click outside it and close.
        if (args.PointerDeviceType == Microsoft.UI.Input.PointerDeviceType.Mouse)
        {
            openOnRelease = true;
        }
        else
        {
            Open();
        }
    }

    private void PointerReleased(object sender, PointerRoutedEventArgs args)
    {
        if (openOnRelease)
        {
            openOnRelease = false;
            Open();
        }
    }
}
