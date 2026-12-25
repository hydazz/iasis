//! The test state: one hub whose ports cover an empty port, a Mac in DFU, an
//! iPad restoring, a restored Mac and a faulted port.

use iasis_api::{Reply, State};

const STATE: &str = r#"{"state":{"version":"0.1.0",
"hubs":[{"serial":"A0000000A5150010","name":"Repair Bench","title":"Repair Bench","session":77,"firmware":"0.1.0","upstream_mbps":10000,"supply":"external","supply_profiles":[],"pool":{"budget_mw":70443,"reserved_mw":69662},"host":true,"restores":true,"brightness":50,"notice":null,"ports":[
{"number":1,"connected_devices":[],"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":true,"light":{"hue":"off","pulse":false,"dim":false},"occupied":false,"status":{"state":"empty"},"generation":1,"usb":null,"debug_usb":false,"link":null,"feed":"off","power":null,"reserved_mw":0,"fault":null,"dfu":false,"restart":false,"advance_setup":null,"restore":false,"enabled":true,"job":null,"operations":[]},
{"number":2,"connected_devices":[],"power_cycle":true,"power_policy":{"mode":"automatic"},"switchable":true,"light":{"hue":"green","pulse":false,"dim":false},"occupied":true,"status":{"state":"dfu"},"generation":2,"device":"MacBook Air (13-inch, M5)","kind":"macbook","model":"Mac17,3","serial":"TESTDEVICE23","mode":"dfu","ecid":"00100000a5150007","usb":"apple","link":"usb2","debug_usb":true,"feed":"external","power":{"agreement":"pd","millivolts":9000,"milliamps":3000},"reserved_mw":28440,"fault":null,"dfu":false,"restart":true,"advance_setup":null,"restore":false,"enabled":true,"job":null,"operations":[]},
{"number":3,"connected_devices":[],"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":false,"light":{"hue":"purple","pulse":true,"dim":false},"occupied":true,"status":{"state":"working","kind":"restore","percent":43},"generation":3,"device":"iPad","kind":"ipad","mode":"restore","usb":"apple","debug_usb":false,"link":"usb2","feed":"external","power":{"agreement":"pd","millivolts":5000,"milliamps":3000},"reserved_mw":16740,"fault":null,"dfu":false,"restart":false,"advance_setup":null,"restore":false,"enabled":true,"job":1,"operations":[{"kind":"restore","state":"running","status":"43%"}]},
{"number":4,"connected_devices":[],"power_cycle":true,"power_policy":{"mode":"automatic"},"switchable":true,"light":{"hue":"green","pulse":false,"dim":false},"occupied":true,"status":{"state":"finished","kind":"restore"},"generation":4,"device":"Mac","kind":"mac","ecid":"00020000a5150009","usb":"apple","debug_usb":false,"link":"usb3","feed":"external","power":{"agreement":"pd","millivolts":9000,"milliamps":2600},"reserved_mw":24482,"fault":null,"dfu":true,"restart":true,"advance_setup":null,"restore":true,"enabled":true,"job":2,"operations":[{"kind":"restore","state":"complete","status":"Complete"}]},
{"number":5,"connected_devices":[],"power_cycle":false,"power_policy":{"mode":"automatic"},"switchable":true,"light":{"hue":"red","pulse":false,"dim":false},"occupied":true,"status":{"state":"fault"},"generation":5,"usb":null,"debug_usb":false,"link":null,"feed":"off","power":null,"reserved_mw":0,"fault":"Protection tripped","dfu":false,"restart":false,"advance_setup":null,"restore":false,"enabled":true,"job":null,"operations":[]}]}],
"updating_hubs":[],"jobs":[
{"id":1,"can_cancel":false,"kind":"restore","hub":"A0000000A5150010","port":3,"device":"iPad","serial":null,"started_at":"2027-01-15T05:14:20Z","operations":[{"kind":"restore","state":"running","status":"43%"}],"run":{"ecid":null,"steps":[{"kind":"restore","state":"active","progress":{"name":"Sending filesystem","percent":43}},{"kind":"set_region","state":"pending"},{"kind":"activate","state":"pending"},{"kind":"request_enrollment","state":"pending"}]}},
{"id":2,"can_cancel":false,"kind":"restore","hub":"A0000000A5150010","port":4,"device":"Mac","serial":null,"started_at":"2027-01-15T05:10:20Z","finished_at":"2027-01-15T05:39:20Z","operations":[{"kind":"restore","state":"complete","status":"Complete"}],"run":{"ecid":"00020000a5150009","steps":[{"kind":"restore","state":"complete"}]}}],
"images":{"images":[
{"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","os":"macOS","version":"27.2.1","build":"26B131","bytes":25595954706,"models":[{"identifier":"MacBookAir10,1","name":"MacBook Air (M1, Late 2020)","ambiguous":false,"kind":"macbook"},{"identifier":"Macmini9,1","name":"Mac mini (M1, Late 2020)","ambiguous":false,"kind":"mac_mini"}],"ready":true,"error":null,"path":"/var/lib/iasis/images/UniversalMac_27.2.1_26B131_Restore.ipsw","in_use":false},
{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","os":"iPadOS","version":"27.2.1","build":"24B156","bytes":10941876409,"models":[],"ready":false,"error":null,"path":null,"in_use":false}],
"fetch":{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","version":"27.2.1","build":"24B156","bytes":10941876409,"done":4704986855}},
"sharing":{"enabled":true,"ready":true,"problem":null,
"ports":[{"hub":"A0000000A5150010","port":3,"active":true},{"hub":"A0000000A5150010","port":4,"active":false,"problem":"Cannot open USB interface"}]},
"restore_settings":{"shutdown_macs":false,"advance_setup":false,"setup":{"language":"en-AU","locale":"en_AU","enroll":false}},
"supervision":{"name":"Iasis on bench","certificate":"MIIBszCCAVmgAwIBAgIIb3Vy","problem":null},
"missing":[],"overall":"attention"}}"#;

pub fn state() -> State {
    match serde_json::from_str(STATE).expect("the fixture is a state reply") {
        Reply::State(state) => *state,
        reply => panic!("the fixture is {reply:?}"),
    }
}
