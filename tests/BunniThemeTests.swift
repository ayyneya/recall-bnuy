import Foundation
import AppKit
import SwiftUI

// Bunni's theme colour (app/Sources/Bunni/BunniTheme.swift, BunniThemeEditor.swift): the two defaults are exact and
// stored as the spec says, every derived colour passes its contrast check for any colour the picker can reach (the
// mockup's "All 40 checks pass"), the readable regions hold, Discord's base colours keep their contrast in a new hue,
// the settings survive a relaunch, and the picker's rules (Together, Separate, unreadable colours, undo) work.
// Build and run (from the repository root):
//   swiftc -O -target arm64-apple-macos26.5 -parse-as-library $(find app/Sources -name '*.swift' ! -name Main.swift | sort) \
//     tests/BunniThemeTests.swift -o runtime/bunni-theme-tests && runtime/bunni-theme-tests

// Main.swift's AppDelegate, for the one menu action the app's views name.
final class AppDelegate: NSObject { @objc func forceQuit() {} }

@main struct BunniThemeTests {
    typealias M=ThemeMath
    static var failures=0,checks=0
    static func expect(_ ok:Bool,_ what:@autoclosure ()->String) {
        checks+=1
        if !ok { failures+=1;if failures <= 40 { print("FAIL: \(what())") } }
    }
    /// The mockup's designer's note: each token against what it touches, at its bar (text 4.5, shapes 3).
    static let table:[(String,KeyPath<ThemePalette,ThemeRGB>,[KeyPath<ThemePalette,ThemeRGB>?],Double)]=[
        ("accent",\.accent,[\.card,\.bg],3),("ink",\.ink,[\.bg,\.card,\.soft,\.soft2],4.5),("fill",\.fill,[\.card,\.bg],3),
        ("fill2",\.fill2,[\.card,\.bg],3),("on",\.on,[\.fill,\.fill2],4.5),("accent2",\.accent2,[\.card,\.bg],3),
        ("thumb",\.thumb,[\.accent,\.accent2],3),("off",\.off,[\.card,nil],3),("edge",\.edge,[\.card,\.soft2,\.bg],3),
        ("text",\.text,[\.bg,\.bg2,\.glow2,\.glow3,\.card,\.soft,\.soft2],4.5),("muted",\.muted,[\.bg,\.bg2,\.glow2,\.glow3,\.card,\.soft2],4.5),
        ("danger",\.danger,[\.bg,\.glow3,\.card],4.5),("bg",\.bg,[\.text],4.5),("bg2",\.bg2,[\.text,\.muted],4.5),
        ("glow2",\.glow2,[\.text,\.muted],4.5),("glow3",\.glow3,[\.text,\.muted,\.danger],4.5),("card",\.card,[\.text,\.muted],4.5),
        ("soft",\.soft,[\.text,\.ink],4.5),("soft3",\.soft3,[\.text,\.ink],4.5),("soft2",\.soft2,[\.text,\.muted],4.5),
    ]
    /// How many of the 40 checks fail for a palette pair; the failures named.
    static func audit(_ l:ThemePalette,_ d:ThemePalette)->[String] {
        var low:[String]=[]
        for (name,key,against,need) in table {
            for (mode,p) in [("light",l),("dark",d)] {
                let r=M.minCon(p[keyPath:key],against.map { $0.map { p[keyPath:$0] } ?? M.white })
                if (r*10).rounded(.down)/10 < need { low.append("\(name) \(mode) \(String(format:"%.2f",r))<\(need)") }
            }
        }
        return low
    }

    static func main() {
        defaults()
        derivedContrast()
        regions()
        discordRehue()
        persistence()
        picker()
        looks()
        sticker()
        discordHome()
        spreadKey()
        print(failures == 0 ? "BunniThemeTests: all \(checks) checks pass" : "BunniThemeTests: \(failures) of \(checks) checks failed")
        exit(failures == 0 ? 0 : 1)
    }

    /// Bunni default is the initial state; both defaults are exact and stored as the spec's section 5 has them.
    static func defaults() {
        let suite=UserDefaults(suiteName:"bunni-theme-tests-\(UUID().uuidString)")!
        let theme=BunniTheme(defaults:suite)
        expect(theme.preset == .bunni,"a fresh theme is Bunni default (\(String(describing:theme.preset)))")
        expect(abs(theme.glow-1/3) < 1e-9,"Bunni default glows a third")
        expect(M.hex(theme.colours.dark) == "#FF5C93","Bunni default's Dark is #FF5C93 (\(M.hex(theme.colours.dark)))")
        expect(M.hex(theme.colours.light) == "#FE3075","Bunni default's Light is the closest readable, #FE3075 (\(M.hex(theme.colours.light)))")
        let recall=BunniTheme.defaultColours(.recall)
        expect(M.hex(recall.dark) == "#FF9E1A","Recall default's Dark is #FF9E1A (\(M.hex(recall.dark)))")
        let cc=M.rgb(recall.light)-ThemeRGB(0xCC,0x76,0x00)
        expect(max(abs(cc.x),abs(cc.y),abs(cc.z)) <= 1.5,"Recall default's Light is #CC7600, to a step (\(M.hex(recall.light)))")
        expect(BunniTheme.exact(recall,0.2) == .recall,"Recall's stored state is exact")
        expect(BunniTheme.exact(recall,0.25) == nil,"another glow is not exact")
        var apart=recall;apart.linked=false
        expect(BunniTheme.exact(apart,0.2) == nil,"Separate is not exact")
        // Exact palettes are the apps' literal colours, not derived.
        let p=BunniTheme.palette(dark:false,theme.colours,theme.glow)
        expect(M.hex(p.bg) == "#FFF0F6" && M.hex(p.ink) == "#C2185B" && M.hex(p.accent) == "#FF5C93","Bunni default uses BunniLook's literal colours")
        let r=BunniTheme.palette(dark:true,recall,0.2)
        expect(M.hex(r.bg) == "#17181B" && M.hex(r.card) == "#242529" && M.hex(r.accent) == "#FF9E1A","Recall default uses LauncherStyle's literal colours")
        expect(theme.summary == "Bunni default","the collapsed card says Bunni default")
    }

    /// For any colour each mode can read and any glow, every derived token passes (section 3: "All 40 checks pass").
    static func derivedContrast() {
        var plane=ThemePlane()
        var worst:[String]=[],tried=0
        for h in stride(from:0.0,to:360,by:15) {
            plane.curves(h)
            for s in stride(from:18.0,through:100,by:8.2) {
                for l in stride(from:18.0,through:86,by:6.8) {
                    let z=plane.zone(s,l)
                    guard z != .grey && z != .pale && z != .deep else { continue }
                    let c=BunniTheme.HSL(h:h,s:s,l:l)
                    // Light takes the colour if it can read it, else the closest; the same for Dark.
                    var pair=ThemeColours(light:c,dark:c);pair.lead(z == .dark,s,l,plane)
                    for f:Double in [0.0,0.12,0.2,1.0/3,0.5,2.0/3,1.0] {
                        tried+=1
                        let lp=ThemePalette.derived(dark:false,pair.light,glow:f),dp=ThemePalette.derived(dark:true,pair.dark,glow:f)
                        let low=audit(lp,dp)
                        expect(low.isEmpty,"\(M.hex(pair.light))/\(M.hex(pair.dark)) glow \(String(format:"%.2f",f)): \(low.joined(separator:", "))")
                        if !low.isEmpty && worst.count < 5 { worst.append(contentsOf:low) }
                    }
                }
            }
        }
        print("derived palettes audited: \(tried) colour × glow pairs, 40 checks each")
        // The swatches all pass too.
        let presets:[BunniTheme.HSL]=[.init(h:268,s:68,l:64),.init(h:204,s:78,l:52),.init(h:160,s:58,l:44),.init(h:18,s:86,l:60),.init(h:300,s:55,l:32),.init(h:48,s:92,l:62),.init(h:226,s:60,l:30)]
        for c in presets {
            var pl=ThemePlane();pl.curves(c.h)
            var pair=ThemeColours(light:c,dark:c);pair.lead(pl.zone(c.s,c.l) == .dark,c.s,c.l,pl)
            let low=audit(ThemePalette.derived(dark:false,pair.light,glow:1/3),ThemePalette.derived(dark:true,pair.dark,glow:1/3))
            expect(low.isEmpty,"swatch \(M.hex(c)): \(low)")
        }
        // Glow never changes the colour and stays within 18° of it.
        let teal=BunniTheme.HSL(h:178,s:70,l:34)
        for f:Double in [0.0,0.5,1.0] {
            let p=ThemePalette.derived(dark:false,teal,glow:f)
            expect(p.accent == M.rgb(teal),"glow \(f) keeps the accent")
            let h2=M.hsl(p.fill2).h,d=abs(((h2-178).truncatingRemainder(dividingBy:360)+540).truncatingRemainder(dividingBy:360)-180)
            expect(d <= 18.5,"glow \(f): the gradient end is \(d)° from the hue")
        }
        let none=ThemePalette.derived(dark:false,teal,glow:0)
        expect(none.bg2 == none.bg && none.glowAlpha == 0,"no glow at 0")
        expect(abs(ThemePalette.derived(dark:false,teal,glow:1).glowRadius-348) < 0.01,"full glow reaches 348 (240 × 1.45)")
        expect(abs(ThemePalette.derived(dark:true,teal,glow:1/3).glowRadius-240) < 0.01,"a third glows as far as Recall")
    }

    /// Each bead is readable by its mode: the accent keeps 3:1 on the window and the card in its mode.
    static func regions() {
        var plane=ThemePlane()
        for h in stride(from:0.0,to:360,by:10) {
            plane.curves(h)
            for i in 0...20 {
                let s=18+Double(i)*4.1
                let top=plane.top(s),bottom=plane.bottom(s)
                for f:Double in [0.0,1.0/3,1.0] {
                    let lp=ThemePalette.derived(dark:false,.init(h:h,s:s,l:top),glow:f),dp=ThemePalette.derived(dark:true,.init(h:h,s:s,l:bottom),glow:f)
                    expect(M.minCon(lp.accent,[lp.card,lp.bg]) >= 3,"light's palest at h\(h) s\(s) reads (\(M.minCon(lp.accent,[lp.card,lp.bg])))")
                    expect(M.minCon(dp.accent,[dp.card,dp.bg]) >= 3,"dark's deepest at h\(h) s\(s) reads (\(M.minCon(dp.accent,[dp.card,dp.bg])))")
                }
            }
        }
    }

    /// Discord's base colours in a new hue keep their luminance, so every contrast they had.
    static func discordRehue() {
        for c in [ThemeRGB(255,150,96),ThemeRGB(222,96,36),ThemeRGB(186,70,16),ThemeRGB(236,106,46),ThemeRGB(255,176,128)] {
            for h in stride(from:0.0,to:360,by:30) {
                let r=M.rehue(c,hue:h,strength:0.8)
                expect(abs(M.lum(r)-M.lum(c)) < 0.004,"rehue of \(M.hex(c)) to \(h)° keeps its luminance (\(M.lum(r)) vs \(M.lum(c)))")
            }
        }
    }

    /// Written when a gesture ends, read back at launch; missing keys mean Bunni default.
    static func persistence() {
        let name="bunni-theme-tests-\(UUID().uuidString)",suite=UserDefaults(suiteName:name)!
        let theme=BunniTheme(defaults:suite)
        var c=ThemeColours(light:.init(h:178,s:70,l:34),dark:.init(h:178,s:70,l:62),linked:false)
        c.linked=false
        theme.preview(c,glow:0.6);theme.commit(motion:false)
        expect(theme.preset == nil,"a teal theme is not a default")
        let again=BunniTheme(defaults:suite)
        expect(again.colours == c,"the colours come back after a relaunch")
        expect(abs(again.glow-0.6) < 1e-9,"the glow comes back")
        expect(again.colours.linked == false,"Separate comes back")
        expect((suite.array(forKey:"bunni.theme.light") as? [Double])?.count == 3,"stored as bunni.theme.light [h, s, l]")
        suite.removePersistentDomain(forName:name)
    }

    /// The picker's rules without the window.
    static func picker() {
        let name="bunni-theme-tests-\(UUID().uuidString)",suite=UserDefaults(suiteName:name)!
        let theme=BunniTheme(defaults:suite)
        let editor=ThemeEditor(theme:theme,dark:false)
        // A swatch, Together: both modes take the hue, each the closest colour it can read.
        editor.choosePreset(.init(h:204,s:78,l:52),name:"Sky")
        expect(theme.colours.light.h == 204 && theme.colours.dark.h == 204,"Sky sets both hues together")
        expect(theme.colours.linked,"a swatch keeps Together")
        expect(abs(theme.glow-1/3) < 1e-9,"a swatch keeps the glow")
        expect(theme.preset == nil,"Sky is not a default")
        // An unreadable colour moves to the closest readable one.
        editor.enterHex("FFFFFF")
        expect(theme.colours.light.s >= ThemeMath.sMin && theme.colours.dark.l <= ThemeMath.lMax,"white is moved inside the walls")
        editor.enterHex("12")
        expect(editor.hexX.v < 0,"a short hex shakes the field")
        // Undo goes back one gesture.
        editor.undo()
        expect(theme.colours.light.h == 204,"Undo goes back to Sky (\(theme.colours.light.h))")
        // Separate: a preset sets only the mode that can read it.
        editor.mark();editor.setLinked(false);editor.land()
        expect(!theme.colours.linked,"the link button separates")
        let before=theme.colours.dark
        editor.choosePreset(.init(h:226,s:60,l:30),name:"Ink blue")
        expect(theme.colours.dark == before,"Separate: Ink blue (too deep for Dark) leaves Dark alone")
        expect(ThemeMath.hex(theme.colours.light) == ThemeMath.hex(BunniTheme.HSL(h:226,s:60,l:30)),"Separate: Light takes Ink blue")
        // Joining takes the active bead's colour for both.
        editor.mark();editor.setLinked(true);editor.land()
        expect(theme.colours.linked && theme.colours.dark.h == theme.colours.light.h,"joining shares the hue")
        // The defaults set both modes, Together, and their glow.
        editor.chooseDefault(.recall)
        expect(theme.preset == .recall && abs(theme.glow-0.2) < 1e-9,"R is Recall default at 20%")
        expect(theme.summary == "Recall default","the card says Recall default")
        editor.chooseDefault(.bunni)
        expect(theme.preset == .bunni,"B is Bunni default again")
        // The glow keys: ] and = up 5%, [ and - down.
        editor.nudgeGlow(true,repeating:false)
        expect(abs(theme.glow-0.4) < 1e-9,"] raises the glow a step of 5%, to 40% (\(theme.glow))")
        expect(theme.preset == nil,"40% is no longer Bunni default")
        expect(theme.look == .bunni,"but 40% still draws Bunni's own colours (the dial changes only the light)")
        // Saved as the gesture ended.
        expect(abs(BunniTheme(defaults:suite).glow-0.4) < 1e-9,"the glow was saved when the key was let go")
        // Losing focus stops the clock and ends any drag.
        editor.down(CGPoint(x:200,y:120),1);editor.setActive(false)
        expect(!editor.pointer.down,"losing focus ends the drag")
        suite.removePersistentDomain(forName:name)
    }

    // MARK: 1.6.7.4 (theme-fixes-1.6.7.4-spec.md)

    /// The glow dial only changes the light: a default's colour above its glow keeps its literal colours, below it fades
    /// towards grey at the same luminance; at exactly the default's glow nothing differs.
    static func looks() {
        for (preset,high,low,bg,card) in [(BunniTheme.Preset.bunni,0.6,0.1,"#1B1120","#2A1A2F"),(.recall,0.5,0.1,"#17181B","#242529")] {
            let suite=UserDefaults(suiteName:"bunni-theme-tests-\(UUID().uuidString)")!
            let theme=BunniTheme(defaults:suite),app=BunniTheme.apps[preset]!
            theme.preview(BunniTheme.defaultColours(preset),glow:high)
            let d=theme.palette(.dark)
            expect(theme.preset == nil && theme.look == preset,"\(preset) at \(high): not exact, but its look (\(String(describing:theme.look)))")
            expect(M.hex(d.bg) == bg && M.hex(d.card) == card,"\(preset) at \(high) keeps its ground and cards (\(M.hex(d.bg)), \(M.hex(d.card)))")
            expect(d.glowAlpha > app.dark.glowAlpha,"\(preset) at \(high): the light grows (\(d.glowAlpha))")
            theme.preview(BunniTheme.defaultColours(preset),glow:low)
            let g=theme.palette(.dark)
            expect(theme.look == nil,"\(preset) at \(low) is no longer its look")
            expect(abs(M.lum(g.bg)-M.lum(app.dark.bg)) < 0.004,"\(preset) at \(low): the ground keeps its luminance")
            expect(M.hsl(g.bg).s < M.hsl(app.dark.bg).s,"\(preset) at \(low): the ground is greyer")
            for dark in [false,true] {
                let a=dark ? app.dark : app.light
                expect(ThemePalette.family(app:a,preset:preset,dark:dark,glow:preset.glow) == a,"\(preset) \(dark ? "dark" : "light"): at its own glow the family is the literal palette")
                let f=ThemePalette.family(app:a,preset:preset,dark:dark,glow:1)
                expect(M.minCon(f.text,[f.bg2,f.glow2]) >= 4.5,"\(preset) \(dark ? "dark" : "light") at full glow: text keeps 4.5 (\(M.minCon(f.text,[f.bg2,f.glow2])))")
            }
        }
        // One light: never more than a quarter of the way to the glow's colour in Dark.
        for h in stride(from:0.0,to:360,by:15) {
            let p=ThemePalette.derived(dark:true,.init(h:h,s:75,l:55),glow:1)
            expect(p.glowAlpha+p.wash2 <= 0.25 && p.wash3 == 0 && p.glow3 == p.bg,"h\(h) at full glow: one gentle light (\(p.glowAlpha+p.wash2))")
        }
    }

    /// The sticker: vivid in every hue, white reads against its outline, the inner ear apart from it; the values the
    /// spec computed.
    static func sticker() {
        for h in stride(from:0.0,to:360,by:15) {
            for l:Double in [30,50,70] {
                let t=M.sticker(M.rgb(h,60,l))
                expect(M.con(t.tag,M.white) >= 2.05,"h\(h) l\(l): white on the outline \(M.con(t.tag,M.white))")
                expect(M.con(t.tag,t.inner) >= 1.4,"h\(h) l\(l): outline against inner ear \(M.con(t.tag,t.inner))")
                expect(M.lch(t.tag).c >= 0.11,"h\(h) l\(l): the outline is vivid (\(M.lch(t.tag).c))")
            }
        }
        let fixed:[(ThemeRGB,String)]=[(M.parse("85E0E0")!,"1BC6C7"),(M.rgb(204,78,52),"15A5FC"),(M.rgb(160,58,44),"1BCA96"),(M.rgb(48,92,62),"D1B017"),
                                        (M.rgb(268,68,64),"933BE5"),(M.rgb(226,60,30),"2E50F0"),(M.rgb(300,55,32),"E756E6"),(M.rgb(18,86,60),"FC6511"),(M.parse("FF9E1A")!,"FD9C17")]
        for (c,want) in fixed {
            let got=M.sticker(c).tag,d=got-M.parse(want)!
            expect(max(abs(d.x),abs(d.y),abs(d.z)) <= 3,"\(M.hex(c))'s outline is #\(want) (\(M.hex(got)))")
        }
        // The ears stay inside the canvas, which reaches 24 units past the 150 × 120 box.
        let ears=BunniEars(),room=CGRect(x:-24,y:-24,width:198,height:168)
        var date=Date(),out=0
        ears.advance(to:date,moving:true)
        for _ in 0..<20000 {
            date=date.addingTimeInterval(1/60);ears.advance(to:date,moving:true)
            for shape in ears.shapes() where !room.contains(shape.outer.boundingRect.insetBy(dx:-6,dy:-6)) { out+=1 }
        }
        expect(out == 0,"the ears never leave the canvas (\(out) frames out)")
    }

    /// The Discord panel on home outside Bunni look: the app's own surfaces, readable.
    static func discordHome() {
        var palettes:[(String,ThemePalette,Bool)]=[]
        for (name,app) in [("Bunni",BunniTheme.apps[.bunni]!),("Recall",BunniTheme.apps[.recall]!)] { palettes+=[(name,app.light,false),(name,app.dark,true)] }
        for c in [BunniTheme.HSL(h:268,s:68,l:64),.init(h:204,s:78,l:52),.init(h:160,s:58,l:44),.init(h:18,s:86,l:60),.init(h:300,s:55,l:32),.init(h:48,s:92,l:62),.init(h:226,s:60,l:30)] {
            var pl=ThemePlane();pl.curves(c.h)
            var pair=ThemeColours(light:c,dark:c);pair.lead(pl.zone(c.s,c.l) == .dark,c.s,c.l,pl)
            palettes+=[(M.hex(c),ThemePalette.derived(dark:false,pair.light,glow:1/3),false),(M.hex(c),ThemePalette.derived(dark:true,pair.dark,glow:1/3),true)]
        }
        for (name,p,dark) in palettes {
            let v=Bunni.Discord.plain(p,dark:dark),mode=dark ? "dark" : "light"
            expect(M.con(M.white,v.button.0) >= 4.5,"\(name) \(mode): white on Customize \(M.con(M.white,v.button.0))")
            expect(M.con(v.text.0,v.embed.0) >= 4.5,"\(name) \(mode): text on the embed \(M.con(v.text.0,v.embed.0))")
            expect(M.con(v.header.0,v.embed.0) >= 3.9,"\(name) \(mode): header on the embed \(M.con(v.header.0,v.embed.0))")
        }
    }

    /// The light's picture depends only on what it shows: moving a bead in one hue at one glow makes none.
    static func spreadKey() {
        for dark in [false,true] {
            let a=ThemePalette.derived(dark:dark,.init(h:178,s:40,l:40),glow:0.6),b=ThemePalette.derived(dark:dark,.init(h:178,s:85,l:55),glow:0.6)
            expect(a.spread == b.spread,"\(dark ? "dark" : "light"): the same hue and glow make the same picture")
            expect(a.accent != b.accent,"(the two colours differ)")
        }
    }
}
