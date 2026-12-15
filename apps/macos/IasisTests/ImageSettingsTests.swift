import Testing

struct ImageSettingsTests {
    @Test func onlyTheDownloadingImageShowsProgress() throws {
        let store = try Fixtures.state.images
        let mac = store.images[0]
        let ipad = store.images[1]
        #expect(mac.subtitle(fetch: store.fetch) == mac.subtitle(fetch: nil))
        #expect(!mac.subtitle(fetch: nil).contains(" · "))
        #expect(ipad.subtitle(fetch: store.fetch).contains(" of "))
    }
}
