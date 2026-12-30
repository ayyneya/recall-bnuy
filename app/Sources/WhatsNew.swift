// Shown once after an update and from the Help menu, offline. Edit for each
// release with the public release notes: the same items, in the same order
// (most important first); short, plain sentences.
enum WhatsNew {
    static let version="2.2.0"
    static var items:[(symbol:String, title:String, detail:String)] { [
        ("sparkles",L("Smooth shader loading"),L("Fewer freezes in matches, most of all on a new installation. It’s on by default in Settings › Graphics and needs FEX.")),
        ("gauge.with.dots.needle.67percent",L("Efficient rendering"),L("Skips drawing work the game never uses, which can raise FPS a little. It’s on by default in Settings › Graphics and needs FEX.")),
        ("keyboard",L("Mouse and keyboard"),L("Fixed mouse and keyboard input freezing or arriving late when your Mac is very busy, such as in your first matches.")),
        ("gamecontroller",L("Controllers"),L("Fixed Xbox and Switch Pro controllers being reversed, mixed up or not found on Bluetooth, and up and down being reversed on some other gamepads. If you inverted your look controls in Overwatch to make up for it, set them back.")),
        ("checkmark.circle",L("Controller check"),L("Now finds PS4 and PS5 controllers too.")),
        ("hammer",L("Workshop codes"),L("Fixed Overwatch freezing when you import a Workshop code.")),
    ] }
}
