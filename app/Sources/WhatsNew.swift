// Shown once after an update and from the Help menu, offline. Edit for each
// release with the public release notes: the same items, in the same order
// (most important first); short, plain sentences.
enum WhatsNew {
    static let version="2.0.0"
    static var items:[(symbol:String, title:String, detail:String)] { [
        ("cpu",L("New engine"),L("Overwatch now runs on FEX and doesn’t need Rosetta. You can switch back to Rosetta in Settings › Advanced.")),
        ("headphones",L("Surround sound"),L("Choose it for headphones or speakers in Settings › Audio.")),
        ("command",L("Key combos"),L("Send macOS shortcuts such as ⌃ Space to Overwatch instead.")),
        ("gamecontroller",L("Controller"),L("Check that every button reaches Overwatch as itself.")),
    ] }
}
