// Shown once after an update and from the Help menu, offline. Edit for each
// release with the public release notes: the same items, in the same order
// (most important first); short, plain sentences.
enum WhatsNew {
    static let version="2.0.0"
    static var items:[(symbol:String, title:String, detail:String)] { [
        ("cpu",L("New engine"),L("Overwatch now runs on FEX and no longer needs Rosetta. The first start takes a little longer.")),
        ("headphones",L("Headphone surround"),L("An experimental switch in Settings › Audio plays 7.1 sound mixed for your headphones.")),
        ("command",L("Key combos"),L("Send macOS shortcuts such as ⌃ Space to Overwatch instead.")),
        ("gamecontroller",L("Controller"),L("Check that every button reaches Overwatch as itself.")),
    ] }
}
