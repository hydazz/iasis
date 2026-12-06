using System.Globalization;
using Iasis.Agent;
using Iasis.Devices;
using Xunit;

namespace Iasis.Tests;

public class PresentationTests
{
    [Fact]
    public void TheTrayIconFollowsConnectedHubsAndPortLights()
    {
        var state = Fixtures.State;
        Assert.Equal(TrayStatus.Offline, TrayStatuses.Of(null));
        Assert.Equal(TrayStatus.Fault, TrayStatuses.Of(state));
        state.Hubs[0].Ports.RemoveAll(port => port.Light.Hue == Hue.Red);
        state.Images.Fetch = null;
        Assert.Equal(TrayStatus.Busy, TrayStatuses.Of(state));
        state.Hubs[0].Ports.RemoveAll(port => port.Light.Pulse);
        Assert.Equal(TrayStatus.Ready, TrayStatuses.Of(state));
        state.Hubs[0].Ports[0].Run = new OperationRun { Steps = [new() { Kind = StepKind.SetRegion, State = StepState.Active }] };
        Assert.Equal(TrayStatus.Busy, TrayStatuses.Of(state));
        state.Hubs[0].Ports[0].Run!.Steps[0].State = StepState.Complete;
        Assert.Equal(TrayStatus.Ready, TrayStatuses.Of(state));
        state.Images.Fetch = Fixtures.State.Images.Fetch;
        Assert.Equal(TrayStatus.Busy, TrayStatuses.Of(state));
        state.Hubs[0].Notice = "Cannot read hub";
        Assert.Equal(TrayStatus.Fault, TrayStatuses.Of(state));
        state.Hubs.Clear();
        Assert.Equal(TrayStatus.Offline, TrayStatuses.Of(state));
    }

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
    public void ImageTitlesDistinguishDeviceModels()
    {
        var images = Fixtures.State.Images.Images;
        Assert.Equal("Mac", images[0].DeviceTitle());
        var ipad = images[1];
        Assert.Equal("iPad (Wi-Fi, 10th generation)", ipad.DeviceTitle());
        ipad.Models.Add("iPad (Cellular, 10th generation)");
        Assert.Equal("iPad (10th generation)", ipad.DeviceTitle());
        ipad.Models = ["iPad (WiFi, 9th generation)", "iPad (Cellular, 10th generation)"];
        Assert.Contains("9th generation", ipad.DeviceTitle());
        Assert.Contains("10th generation", ipad.DeviceTitle());
    }

    [Fact]
    public void SizesReadAsFileExplorerShowsThem()
    {
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-AU");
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
