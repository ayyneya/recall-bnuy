// Shown once after an update and from the Help menu, offline. Edit for each
// release with the public release notes: the same items, in the same order
// (most important first); short, plain sentences.
enum WhatsNew {
    static let version="2.1.0"
    static var items:[(symbol:String, title:String, detail:String)] { [
        ("sparkles",L("Smoother matches"),L("The shaders Recall prepares now load on Macs in every language, so matches stutter less.")),
        ("person.crop.circle.badge.checkmark",L("Korean accounts"),L("Overwatch no longer closes right after it starts on the new engine.")),
        ("character.bubble",L("Typing in chat"),L("Korean, Chinese and Japanese now come out right in Overwatch’s chat.")),
    ] }
}
