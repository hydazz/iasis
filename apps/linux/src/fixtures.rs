//! The test state: one hub whose ports cover an empty port, a Mac in DFU, an
//! iPad restoring, a restored Mac and a faulted port.

use iasis_api::{Reply, State};

const STATE: &str = r#"{"state":{"version":"0.1.0",
"hubs":[{"serial":"a0000000a5150010","name":"Repair Bench","title":"Repair Bench","session":77,"firmware":"0.1.0","upstream_mbps":10000,"supply":"brick","pool":{"budget_mw":70443,"allocated_mw":68970},"host":true,"restores":true,"brightness":50,"notice":null,"ports":[
{"number":1,"light":{"hue":"off","pulse":false,"dim":false},"occupied":false,"status":{"state":"empty"},"generation":1,"usb":null,"debug_usb":false,"link":null,"power":null,"allocated_mw":0,"fault":null,"dfu":false,"reboot":false,"advance_setup":null,"restore":false,"enabled":true,"job":null,"run":null},
{"number":2,"light":{"hue":"green","pulse":false,"dim":false},"occupied":true,"status":{"state":"dfu"},"generation":2,"device":"MacBook Air (13-inch, M5)","kind":"macbook","model":"Mac17,3","serial":"TESTDEVICE23","mode":"dfu","ecid":"00100000a5150007","usb":"apple","link":"usb2","debug_usb":true,"power":{"agreement":"pd","millivolts":9000,"milliamps":3000},"allocated_mw":28350,"fault":null,"dfu":false,"reboot":true,"advance_setup":null,"restore":false,"enabled":true,"job":null,"run":null},
{"number":3,"light":{"hue":"purple","pulse":true,"dim":false},"occupied":true,"status":{"state":"working","step":"restore","percent":43},"generation":3,"device":"iPad","kind":"ipad","mode":"restore","usb":"apple","debug_usb":false,"link":"usb2","power":{"agreement":"pd","millivolts":5000,"milliamps":3000},"allocated_mw":16050,"fault":null,"dfu":false,"reboot":false,"advance_setup":null,"restore":false,"enabled":true,"job":1,"run":{"ecid":null,"steps":[{"kind":"restore","state":"active","system":{"os":"iPadOS","version":"27.2.1","build":"24B156"},"progress":{"name":"Sending filesystem","percent":43}},{"kind":"set_region","state":"pending","language":{"language":"en-AU","locale":"en_AU"}},{"kind":"activate","state":"pending"},{"kind":"request_enrollment","state":"pending"}]}},
{"number":4,"light":{"hue":"green","pulse":false,"dim":false},"occupied":true,"status":{"state":"finished","kind":"restore","outcome":"succeeded"},"generation":4,"device":"Mac","kind":"mac","ecid":"00020000a5150009","usb":"apple","debug_usb":false,"link":"usb3","power":{"agreement":"pd","millivolts":9000,"milliamps":2600},"allocated_mw":24570,"fault":null,"dfu":true,"reboot":true,"advance_setup":null,"restore":true,"enabled":true,"job":2,"run":{"ecid":"00020000a5150009","steps":[{"kind":"restore","state":"complete","system":{"os":"macOS","version":"27.2.1","build":"26B131"},"progress":{"name":"Complete","percent":100}}]}},
{"number":5,"light":{"hue":"red","pulse":false,"dim":false},"occupied":true,"status":{"state":"fault"},"generation":5,"usb":null,"debug_usb":false,"link":null,"power":null,"allocated_mw":0,"fault":"Protection tripped","dfu":false,"reboot":false,"advance_setup":null,"restore":false,"enabled":true,"job":null,"run":null}]}],
"updating_hubs":[],"jobs":[
{"id":1,"kind":"restore","hub":"a0000000a5150010","port":3,"device":"iPad","serial":null,"started_at":"2027-01-15T05:14:20Z","run":{"ecid":null,"steps":[{"kind":"restore","state":"active","progress":{"name":"Sending filesystem","percent":43}},{"kind":"set_region","state":"pending"},{"kind":"activate","state":"pending"},{"kind":"request_enrollment","state":"pending"}]}},
{"id":2,"kind":"restore","hub":"a0000000a5150010","port":4,"device":"Mac","serial":null,"started_at":"2027-01-15T05:10:20Z","finished_at":"2027-01-15T05:39:20Z","outcome":"succeeded","run":{"ecid":"00020000a5150009","steps":[{"kind":"restore","state":"complete"}]}}],
"images":{"images":[
{"id":"UniversalMac_27.2.1_26B131_Restore.ipsw","os":"macOS","version":"27.2.1","build":"26B131","bytes":25595954706,"models":["MacBook Air (M1, Late 2020)","Mac mini (M1, Late 2020)","MacBook Pro (M3 Max, 14-inch, Nov 2023)"],"ready":true,"error":null,"path":"/var/lib/iasis/images/UniversalMac_27.2.1_26B131_Restore.ipsw","in_use":false},
{"id":"iPad_Fall_2022_27.2.1_24B156_Restore.ipsw","os":"iPadOS","version":"27.2.1","build":"24B156","bytes":10941876409,"models":["iPad (WiFi, 10th generation)"],"ready":false,"error":null,"path":null,"in_use":false}],
"fetch":{"id":"iPad_Fall_2022_27.2.1_24B156_Restore.ipsw","version":"27.2.1","build":"24B156","bytes":10941876409,"done":4704986855}},
"sharing":{"enabled":true,"ready":true,"problem":null,
"ports":[{"hub":"a0000000a5150010","port":3,"active":true},{"hub":"a0000000a5150010","port":4,"active":false,"problem":"Cannot open USB interface"}]},
"restore_settings":{"shutdown_macs":false,"advance_setup":false,"setup":{"language":"en-AU","locale":"en_AU","enroll":false}},
"supervision":{"name":"Iasis on bench","certificate":"MIIBszCCAVmgAwIBAgIIb3Vy","problem":null},
"missing":[],"overall":"attention"}}"#;

pub fn state() -> State {
    match serde_json::from_str(STATE).expect("the fixture is a state reply") {
        Reply::State(state) => *state,
        reply => panic!("the fixture is {reply:?}"),
    }
}

/// The contract's example state, with a port in each status.
pub fn contract() -> State {
    serde_json::from_str(include_str!("../../../crates/api/fixtures/state.json"))
        .expect("the contract's example is a state")
}
