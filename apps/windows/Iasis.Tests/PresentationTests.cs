using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

public class PresentationTests
{
    [Fact]
    public void AppleDevicesIsOpenedWhenInstalledAndOfferedWhenNot()
    {
        var state = Fixtures.State;
        Assert.Null(AppleDevicesNotice.For(state, installed: false));
        var appleDevices = new Prerequisite("apple-devices", "Apple Devices", "https://apps.microsoft.com/detail/9NP83LWLPZ9K", "Install Apple Devices.");
        state.Missing.Add(appleDevices);
        var missing = AppleDevicesNotice.For(state, installed: false)!;
        Assert.False(missing.Installed);
        Assert.False(missing.Warning);
        state.Hubs[0].Ports[1].Needs = "apple-devices";
        var stopped = AppleDevicesNotice.For(state, installed: true)!;
        Assert.True(stopped.Installed);
        Assert.True(stopped.Warning);
        Assert.Equal(stopped.Message, AppleDevicesNotice.Reason(appleDevices, stopped));
        Assert.Equal("Install Apple Devices.", AppleDevicesNotice.Reason(appleDevices, null));
    }

    [Fact]
    public void AHubCallsOutAnAccessErrorBeforeAPowerShortage()
    {
        var hub = Fixtures.State.Hubs[0];
        Assert.Null(hub.Message());
        hub.Shortage = Shortage.NoPower;
        Assert.Equal("Needs Power", hub.Message());
        hub.Notice = "Hub unreadable.";
        Assert.Equal("Hub unreadable.", hub.Message());
        Assert.Equal("Hub Needs Attention", hub.TrayMessage());
        hub.Ports.Clear();
        Assert.Equal("Hub Unavailable", hub.TrayMessage());
    }

    [Fact]
    public void ALateReadingCannotMoveTheThumbBackAfterRelease()
    {
        var level = new LightLevelEdit();
        level.Drag(63.8);
        Assert.Equal(64, level.Release(50));
        Assert.Equal(64, level.Value(50));
        level.Drag(72.2);
        Assert.Equal(72, level.Release(50));
        level.Reconcile(64);
        Assert.Equal(72, level.Value(64));
        level.Reconcile(72);
        Assert.Equal(58, level.Value(58));
    }

    [Fact]
    public void ARejectedWriteRestoresTheHubReading()
    {
        var level = new LightLevelEdit();
        level.Drag(53);
        level.Release(40);
        level.Reconcile(53);
        Assert.Equal(40, level.Value(40));
    }

    [Fact]
    public void ModelsMatchNamesAndIdentifiersEvenWhenTheIdentifierIsHidden()
    {
        var model = Fixtures.State.Images.Images[0].Models[0];
        Assert.False(model.Ambiguous);
        Assert.True(model.Matches("macbook air"));
        Assert.True(model.Matches("MACBOOKAIR10,1"));
        Assert.False(model.Matches("Mac mini"));
    }

    [Fact]
    public void OnlyTheDownloadingImageShowsProgress()
    {
        var store = Fixtures.State.Images;
        var ipad = store.Images[1];
        Assert.Equal(store.Images[0].Subtitle(null), store.Images[0].Subtitle(store.Fetch));
        Assert.Contains(" of ", ipad.Subtitle(store.Fetch));
    }

    [Fact]
    public void SizesReadAsFileExplorerShowsThem()
    {
        Assert.Equal("23.8 GB", Bytes.Format(25_595_954_706));
        Assert.Equal("10.1 GB", Bytes.Format(10_941_876_409));
        Assert.Equal("506 KB", Bytes.Format(518_144));
        Assert.Equal("1 image · 23.8 GB", ImageTitles.Summary(Fixtures.State.Images.Images));
    }

    [Fact]
    public void SetupRegionsReadFromTheirLocales()
    {
        Assert.Equal("AU", SetupChoices.Region("en_AU"));
        Assert.Equal("419", SetupChoices.Region("es_419"));
    }
}
