import SwiftUI
import AppKit
import QuartzCore

/// Settings › General's first card: the theme colour. Collapsed it shows the two colours, a summary and the glow;
/// open, the colour field, the hue, the hex field with Undo and one row of swatches (the mockup's v16).
struct BunniThemeCard: View {
    /// Opens on appearing (the screenshot harness only; the card always starts collapsed in the app).
    nonisolated(unsafe) static var openOnAppear=false
    @State private var open=false
    @State private var editor:ThemeEditor?
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body:some View {
        let theme=BunniTheme.shared,shape=RoundedRectangle(cornerRadius:LauncherStyle.radius,style:.continuous),rich=Bunni.rich
        VStack(alignment:.leading,spacing:0) {
            Button {
                if editor == nil { editor=ThemeEditor(dark:scheme == .dark) } else { editor?.sync() }
                withAnimation(reduceMotion ? nil : .spring(response:0.32,dampingFraction:0.86)) { open.toggle() }
                if !open { NSApp.appearance=nil }
            } label: { header(theme) }.buttonStyle(.plain)
                .accessibilityValue(open ? L("Expanded") : L("Collapsed")).accessibilityHint(theme.summary)
            if open,let editor {
                VStack(spacing:0) {
                    Rectangle().fill(Bunni.hair(scheme)).frame(height:1)
                    ThemePicker(editor:editor).padding(.horizontal,14).padding(.top,12).padding(.bottom,13)
                }.transition(.opacity.combined(with:.move(edge:.top)))
            }
        }
        .clipShape(shape)
        .background(LauncherStyle.surface(scheme),in:shape)
        .overlay { shape.strokeBorder(rich ? Bunni.rim : Bunni.hair(scheme),lineWidth:1) }
        .shadow(color:rich ? Bunni.shadow.opacity(0.5) : .clear,radius:rich ? 13 : 0,y:rich ? 10 : 0)
        .onDisappear { NSApp.appearance=nil }
        .onAppear { if Self.openOnAppear && !open { editor=ThemeEditor(dark:scheme == .dark);open=true } }
    }
    private func header(_ theme:BunniTheme)->some View {
        HStack(spacing:10) {
            HStack(spacing:-13) {
                ForEach([false,true],id:\.self) { dark in
                    let fill=Bunni.color((dark ? theme.darkPalette : theme.lightPalette).accent),gap=LauncherStyle.surface(scheme)
                    Canvas { context,size in
                        let c=CGPoint(x:size.width/2,y:size.height/2)
                        func disc(_ r:Double)->Path { Path(ellipseIn:CGRect(x:c.x-r,y:c.y-r,width:2*r,height:2*r)) }
                        context.fill(disc(14),with:.color(gap))
                        context.fill(disc(12),with:.color(Color.gray.opacity(0.35)))
                        context.fill(disc(11),with:.color(fill))
                    }.frame(width:28,height:28)
                }
            }.accessibilityHidden(true)
            VStack(alignment:.leading,spacing:1) {
                HStack(spacing:6) {
                    Text(L("Theme colour")).font(LauncherStyle.font(14,.semibold))
                    ThemeNewBadge()
                }
                Text(theme.summary).font(LauncherStyle.font(12)).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength:8)
            HStack(spacing:4) {
                Image(systemName:"dial.medium").font(.system(size:11,weight:.semibold))
                Text(verbatim:"\(Int((theme.glow*100).rounded()))%").font(LauncherStyle.font(12,.semibold)).monospacedDigit()
            }.foregroundStyle(.secondary).help(theme.glow < 0.005 ? L("No glow") : L("Glow {0}%",String(Int((theme.glow*100).rounded()))))
            Image(systemName:"chevron.down").font(.system(size:11,weight:.semibold)).foregroundStyle(.secondary)
                .rotationEffect(.degrees(open ? 180 : 0)).accessibilityHidden(true)
        }.padding(.horizontal,14).padding(.vertical,11).frame(maxWidth:.infinity,alignment:.leading).contentShape(Rectangle())
    }
}

/// NEW beside the card's title: the theme's fill and its label, breathing once when a change lands.
struct ThemeNewBadge: View {
    var body:some View {
        Text(L("NEW")).font(.system(size:9.5,weight:.heavy)).tracking(0.6).foregroundStyle(Bunni.onFill)
            .padding(.horizontal,6).padding(.vertical,2)
            .background(Bunni.fillStyle,in:RoundedRectangle(cornerRadius:6,style:.continuous))
            .shadow(color:Bunni.rich ? Bunni.shadow : .clear,radius:6,y:5)
            .bunniBreath(1)
    }
}

/// The open card: field, hue, hex and Undo, swatches.
private struct ThemePicker: View {
    let editor:ThemeEditor
    @State private var hexText=""
    @FocusState private var hexFocused:Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.appearsActive) private var appearsActive
    var body:some View {
        let _=editor.tick
        VStack(spacing:9) {
            ThemeField(editor:editor)
            ThemeHueSlider(editor:editor)
            HStack(spacing:8) {
                hexField
                Button { editor.undo() } label: {
                    Label(L("Undo"),systemImage:"arrow.uturn.backward").font(LauncherStyle.font(12.5,.semibold)).frame(maxWidth:.infinity,maxHeight:.infinity)
                }.buttonStyle(.plain).frame(height:32).background(Bunni.soft(scheme),in:RoundedRectangle(cornerRadius:10,style:.continuous))
                    .disabled(!editor.canUndo).opacity(editor.canUndo ? 1 : 0.45).help(L("Undo"))
            }
            ThemeSwatches(editor:editor)
        }
        // Cmd+Z undoes the last change while the hex field isn't being typed in (it has its own undo).
        .background {
            Button("") { editor.undo() }.keyboardShortcut("z",modifiers:.command).disabled(hexFocused || !editor.canUndo)
                .opacity(0).frame(width:0,height:0).accessibilityHidden(true)
        }
        .onAppear {
            editor.showMode={ dark in NSApp.appearance=NSAppearance(named:dark ? .darkAqua : .aqua) }
            editor.setActive(appearsActive && Moving.shared.now);hexText=String(ThemeMath.hex(editor.activeColour).dropFirst())
        }
        .onDisappear { editor.setActive(false);editor.showMode=nil }
        .onChange(of:appearsActive) { _,_ in editor.setActive(appearsActive && Moving.shared.now) }
        .onChange(of:Moving.shared.now) { _,now in editor.setActive(appearsActive && now) }
        .onChange(of:editor.tick) { _,_ in
            if !hexFocused { let v=String(ThemeMath.hex(editor.activeColour).dropFirst());if v != hexText { hexText=v } }
        }
        .onChange(of:hexFocused) { _,focused in if !focused { submitHex() } }
    }
    private func submitHex() {
        let current=String(ThemeMath.hex(editor.activeColour).dropFirst())
        if hexText.uppercased() != current { editor.enterHex(hexText) }
    }
    private var hexField:some View {
        HStack(spacing:6) {
            RoundedRectangle(cornerRadius:6,style:.continuous).fill(Bunni.color(editor.activeColour)).frame(width:18,height:18)
                .overlay { RoundedRectangle(cornerRadius:6,style:.continuous).strokeBorder(Color.gray.opacity(0.35),lineWidth:1) }
            Text(verbatim:"#").foregroundStyle(.secondary)
            TextField(L("Hex colour"),text:$hexText).textFieldStyle(.plain).labelsHidden()
                .font(.system(size:13,weight:.semibold,design:.monospaced)).focused($hexFocused)
                .onSubmit(submitHex)
                .onChange(of:hexText) { _,v in
                    let clean=String(v.uppercased().filter(\.isHexDigit).prefix(6))
                    if clean != v { hexText=clean }
                }
        }.padding(.horizontal,9).frame(maxWidth:.infinity).frame(height:32)
            .background(Bunni.track(scheme),in:RoundedRectangle(cornerRadius:10,style:.continuous))
            .overlay { RoundedRectangle(cornerRadius:10,style:.continuous).strokeBorder(hexFocused ? Bunni.pink(scheme) : Bunni.edge(scheme),lineWidth:hexFocused ? 2 : 1.5) }
            .offset(x:editor.hexX.x)
            .accessibilityElement(children:.combine).accessibilityLabel(L("Hex colour"))
    }
}

/// The colour field: the plane of the current hue (x saturation, y lightness), the lines each mode can read, the
/// beads, the string, the link button and the glow dial.
private struct ThemeField: View {
    let editor:ThemeEditor
    @State private var dragging=false
    @State private var image=ThemePlaneImage()
    @Environment(\.colorScheme) private var scheme
    @Environment(\.displayScale) private var displayScale
    private static let overflow=24.0
    var body:some View {
        let _=editor.tick
        GeometryReader { box in
            let plane=editor.plane
            ZStack(alignment:.topLeading) {
                Canvas { context,_ in draw(&context) }
                    .frame(width:plane.width+2*Self.overflow,height:plane.height+2*Self.overflow).offset(x:-Self.overflow,y:-Self.overflow)
                    .allowsHitTesting(false)
                labels(plane)
                // The dial and both beads in one canvas, round one pixel-aligned centre each, so every fill sits
                // exactly inside its rings (owner, November 29).
                Canvas { context,_ in beads(&context) }
                    .frame(width:plane.width+2*Self.overflow,height:plane.height+2*Self.overflow).offset(x:-Self.overflow,y:-Self.overflow)
                    .allowsHitTesting(false).accessibilityHidden(true)
                tie.position(x:snap(editor.tix.x),y:snap(editor.tiy.x))
            }
            .frame(width:box.size.width,height:box.size.height,alignment:.topLeading)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance:0,coordinateSpace:.local)
                .onChanged { value in
                    let t=CACurrentMediaTime()
                    if !dragging { dragging=true;editor.down(value.startLocation,t) }
                    editor.move(value.location,t)
                }
                .onEnded { _ in dragging=false;editor.up() })
            .onContinuousHover(coordinateSpace:.local) { phase in
                switch phase { case .active(let p): editor.hovering(p); case .ended: editor.hovering(nil) }
            }
            .pointerStyle(editor.pointer.down ? .grabActive : editor.hover != .none ? .grabIdle : .rectSelection)
            .onAppear { editor.resize(box.size) }
            .onChange(of:box.size) { _,size in editor.resize(size) }
        }
        .overlay(alignment:statusLow ? .bottomTrailing : .topTrailing) {
            pill(editor.message ?? editor.hint,on:false,upper:false).padding(7)
        }
        .aspectRatio(16/9,contentMode:.fit)
        .focusable().focusEffectDisabled()
        .onKeyPress(phases:[.down,.repeat]) { press in
            let repeating=press.phase == .repeat,shift=press.modifiers.contains(.shift)
            switch press.key {
            case .leftArrow: editor.arrow(dx:-1,dy:0,shift:shift,repeating:repeating);return .handled
            case .rightArrow: editor.arrow(dx:1,dy:0,shift:shift,repeating:repeating);return .handled
            case .upArrow: editor.arrow(dx:0,dy:1,shift:shift,repeating:repeating);return .handled
            case .downArrow: editor.arrow(dx:0,dy:-1,shift:shift,repeating:repeating);return .handled
            default: break
            }
            switch press.characters {
            case "[","-": editor.nudgeGlow(false,repeating:repeating);return .handled
            case "]","=","+": editor.nudgeGlow(true,repeating:repeating);return .handled
            default: return .ignored
            }
        }
        .accessibilityElement(children:.contain).accessibilityLabel(L("Theme colour"))
        .accessibilityHint(L("Drag a bead to choose a colour. Turn its ring for more glow."))
    }

    // MARK: drawing

    private func draw(_ context:inout GraphicsContext) {
        let e=editor,p=e.plane,o=Self.overflow,W=p.width,H=p.height
        context.translateBy(x:o,y:o)
        var field=context
        let frame=Path(roundedRect:CGRect(x:0,y:0,width:W,height:H),cornerRadius:12,style:.continuous)
        field.clip(to:frame)
        if let cg=image.image(for:p) { field.draw(Image(decorative:cg,scale:1).interpolation(.high),in:CGRect(x:0,y:0,width:W,height:H)) }
        let r=e.reach,b=e.bulge.x
        let pale=[Double](repeating:p.y(ThemeMath.lMax),count:p.xs.count),deep=[Double](repeating:p.y(ThemeMath.lMin),count:p.xs.count)
        // The other bead's limit: dashed, this bead may cross it.
        if r != .both {
            field.stroke(trace(r == .dark ? p.tops : p.bottoms,edge:.none,bend:0),with:.color(.white.opacity(0.75)),style:StrokeStyle(lineWidth:1.25,dash:[4,5]))
        }
        for (ys,edge,solid) in [(r == .dark ? pale : p.tops,ThemePlane.Edge.top,r != .dark),(r == .light ? deep : p.bottoms,.bottom,r != .light)] where solid {
            let line=trace(ys,edge:edge,bend:b)
            field.stroke(line,with:.color(.black.opacity(0.2)),style:StrokeStyle(lineWidth:4.5,lineCap:.round,lineJoin:.round))
            field.stroke(line,with:.color(.white),style:StrokeStyle(lineWidth:2.25,lineCap:.round,lineJoin:.round))
        }
        if e.colours.linked && e.split { strand(&field,e.gx.x,e.gy.x,e.kx.x,e.ky.x,bend:e.wob.x,alpha:min(1,e.gsc.x*1.3)) }
        if e.snapA > 0 {
            let (ax,ay,bx,by)=e.cutLine,u=e.snapA*0.5
            strand(&field,ax,ay,ax+(bx-ax)*u,ay+(by-ay)*u,bend:(1-e.snapA)*14,alpha:e.snapA)
            strand(&field,bx,by,bx+(ax-bx)*u,by+(ay-by)*u,bend:(e.snapA-1)*14,alpha:e.snapA)
        }
        if e.flash > 0.02 && (e.contact.edge == .top || e.contact.edge == .bottom) {
            let c=e.contact,pt=CGPoint(x:c.x+c.nx*b,y:c.y+c.ny*b)
            field.stroke(trace(c.edge == .top ? (r == .dark ? pale : p.tops) : (r == .light ? deep : p.bottoms),edge:c.edge,bend:b),
                         with:.radialGradient(Gradient(colors:[.white.opacity(min(1,e.flash*0.8)),.white.opacity(0)]),center:pt,startRadius:0,endRadius:54),lineWidth:5)
        }
        context.stroke(frame,with:.color(Bunni.edge(scheme)),lineWidth:1.5)
    }
    /// A point on the screen's pixel grid.
    private func snap(_ v:Double)->Double { (v*displayScale).rounded()/displayScale }
    private func beads(_ context:inout GraphicsContext) {
        context.translateBy(x:Self.overflow,y:Self.overflow)
        ring(&context)
        bead(&context,ghost:true)
        bead(&context,ghost:false)
    }
    private func trace(_ ys:[Double],edge:ThemePlane.Edge,bend b:Double)->Path {
        let e=editor,p=e.plane,c=e.contact,bent=c.edge == edge && edge != .none && abs(b) > 0.03
        var path=Path()
        guard !ys.isEmpty else { return path }
        path.move(to:CGPoint(x:0,y:ys[0]))
        for j in 0..<min(ys.count,p.xs.count) {
            var x=p.xs[j],y=ys[j]
            if bent { let q=exp(-((x-c.x)*(x-c.x)+(y-c.y)*(y-c.y))/(2*26*26));x+=c.nx*b*q;y+=c.ny*b*q }
            path.addLine(to:CGPoint(x:x,y:y))
        }
        path.addLine(to:CGPoint(x:p.width,y:ys[ys.count-1]))
        return path
    }
    private func strand(_ context:inout GraphicsContext,_ ax:Double,_ ay:Double,_ bx:Double,_ by:Double,bend:Double,alpha:Double) {
        let len=max(1,hypot(bx-ax,by-ay)),w=1.2+2.4/(1+len/60)
        var path=Path();path.move(to:CGPoint(x:ax,y:ay))
        path.addQuadCurve(to:CGPoint(x:bx,y:by),control:CGPoint(x:(ax+bx)/2-(by-ay)/len*bend,y:(ay+by)/2+(bx-ax)/len*bend))
        var c=context;c.opacity=alpha
        c.stroke(path,with:.color(.black.opacity(0.28)),style:StrokeStyle(lineWidth:w+2,lineCap:.round))
        c.stroke(path,with:.color(.white),style:StrokeStyle(lineWidth:w,lineCap:.round))
    }
    private static func arc(_ c:CGPoint,_ r:Double,_ from:Double,_ to:Double)->Path {
        var path=Path(),steps=max(2,Int(abs(to-from)/(Double.pi/40)))
        if steps > 200 { steps=200 }
        for i in 0...steps {
            let a=from+(to-from)*Double(i)/Double(steps),pt=CGPoint(x:c.x+cos(a)*r,y:c.y+sin(a)*r)
            if i == 0 { path.move(to:pt) } else { path.addLine(to:pt) }
        }
        return path
    }
    /// Glow: a small dial round the bead you hold; the white arc is the level, the dot its handle.
    private func ring(_ context:inout GraphicsContext) {
        let e=editor,c=CGPoint(x:snap(e.kx.x),y:snap(e.ky.x)),f=ThemeMath.clamp(e.gl.x,0,1),hot=e.hover == .ring || (e.pointer.down && e.pointer.mode == .ring)
        let R=ThemeEditor.ringRadius,a0=ThemeEditor.arcStart,a1=a0+ThemeEditor.arcSweep*f
        context.fill(Path(ellipseIn:CGRect(x:c.x-R-3,y:c.y-R-3,width:2*R+6,height:2*R+6)),
                     with:.radialGradient(Gradient(stops:[.init(color:.white.opacity(0.08+0.55*f),location:13/(R+3)),.init(color:.white.opacity(0),location:1)]),center:c,startRadius:0,endRadius:R+3))
        let track=Self.arc(c,R,a0,a0+ThemeEditor.arcSweep)
        context.stroke(track,with:.color(.black.opacity(0.34)),style:StrokeStyle(lineWidth:hot ? 6.5 : 5.5,lineCap:.round))
        context.stroke(track,with:.color(.white.opacity(0.4)),style:StrokeStyle(lineWidth:1,lineCap:.round))
        if f > 0.004 { context.stroke(Self.arc(c,R,a0,a1),with:.color(.white),style:StrokeStyle(lineWidth:hot ? 4 : 3.25,lineCap:.round)) }
        let h=CGPoint(x:snap(c.x+cos(a1)*R),y:snap(c.y+sin(a1)*R))
        for (radius,colour) in [(hot ? 7.5 : 6.5,Color.black.opacity(0.5)),(hot ? 6.5 : 5.5,.white),(hot ? 4.5 : 3.5,Bunni.color(e.activeColour))] {
            context.fill(Path(ellipseIn:CGRect(x:h.x-radius,y:h.y-radius,width:2*radius,height:2*radius)),with:.color(colour))
        }
    }

    // MARK: the beads and their labels

    private static func onColour(_ c:ThemeRGB)->Color { ThemeMath.lum(c) > 0.3 ? Color(red:43/255,green:31/255,blue:39/255) : .white }
    /// A bead: its colour, a white ring and (the one you hold) a dark edge, all round the same centre; the sun or moon
    /// on it, upright while it turns.
    private func bead(_ context:inout GraphicsContext,ghost:Bool) {
        let e=editor,dark=ghost ? !e.edit : e.edit,c=ghost ? e.colour(dark) : e.activeColour,single=e.one && !ghost
        let along=ghost ? max(0,e.gsc.x) : (1+e.st.x*0.38-e.sq.x*0.22)*e.sc.x,across=ghost ? max(0,e.gsc.x) : (1-e.st.x*0.18+e.sq.x*0.16)*e.sc.x
        let angle=ghost ? 0 : e.angle,opacity=ghost ? min(1,max(0,e.gsc.x)*1.5) : 1
        guard opacity > 0.001,along > 0.001,across > 0.001 else { return }
        var g=context
        g.opacity=opacity
        g.translateBy(x:snap(ghost ? e.gx.x : e.kx.x),y:snap(ghost ? e.gy.x : e.ky.x))
        g.rotate(by:.radians(angle))
        g.scaleBy(x:along,y:across)
        let disc=Path(ellipseIn:CGRect(x:-15,y:-15,width:30,height:30))
        var shade=g
        shade.addFilter(.shadow(color:.black.opacity(0.4),radius:ghost ? 3 : 4,x:0,y:ghost ? 2 : 3))
        shade.fill(disc,with:.color(Bunni.color(c)))
        g.fill(disc,with:.color(Bunni.color(c)))
        g.stroke(Path(ellipseIn:CGRect(x:-13.5,y:-13.5,width:27,height:27)),with:.color(.white),lineWidth:3)
        if !ghost { g.stroke(Path(ellipseIn:CGRect(x:-15.75,y:-15.75,width:31.5,height:31.5)),with:.color(.black.opacity(0.55)),lineWidth:1.5) }
        g.rotate(by:.radians(-angle))
        let ink=Self.onColour(c)
        if single {
            let sun=g.resolve(Text(Image(systemName:ThemeEditor.sun)).font(.system(size:8.5,weight:.bold)).foregroundColor(ink.opacity(e.edit ? 0.35 : 1)))
            let moon=g.resolve(Text(Image(systemName:ThemeEditor.moon)).font(.system(size:8.5,weight:.bold)).foregroundColor(ink.opacity(e.edit ? 1 : 0.35)))
            let ws=sun.measure(in:CGSize(width:100,height:100)).width,wm=moon.measure(in:CGSize(width:100,height:100)).width
            g.draw(sun,at:CGPoint(x:-(ws+wm)/2+ws/2,y:0),anchor:.center)
            g.draw(moon,at:CGPoint(x:(ws+wm)/2-wm/2,y:0),anchor:.center)
        } else {
            g.draw(g.resolve(Text(Image(systemName:ThemeEditor.icon(dark))).font(.system(size:11.5,weight:.bold)).foregroundColor(ink)),at:.zero,anchor:.center)
        }
    }
    private var tie:some View {
        let linked=editor.colours.linked
        return Button {
            editor.mark();editor.setLinked(!linked);editor.land()
        } label: {
            Image(systemName:"link").font(.system(size:11,weight:.semibold))
                .overlay { if !linked { Rectangle().frame(width:1.6,height:17).rotationEffect(.degrees(-45)) } }
                .foregroundStyle(linked ? Bunni.pink(scheme) : Bunni.secondary(scheme))
                .frame(width:24,height:24)
                .background(linked ? LauncherStyle.surface(scheme) : Bunni.track(scheme),in:Circle())
                .overlay { Circle().strokeBorder(Bunni.edge(scheme),lineWidth:1.5) }
                .shadow(color:.black.opacity(0.4),radius:2.5,y:2)
                .contentShape(Circle().inset(by:-5))
        }.buttonStyle(.plain)
            .help(linked ? L("Together. Click to separate") : L("Separate. Click to join"))
            .accessibilityLabel(L("Light and Dark together")).accessibilityValue(linked ? L("On") : L("Off"))
    }
    private func pill(_ hint:ThemeEditor.Hint,on:Bool,upper:Bool)->some View {
        ThemeHintText(hint:hint,upper:upper).font(.system(size:upper ? 9 : 9.5,weight:.bold)).tracking(upper ? 0.7 : 0.3)
            .foregroundStyle(on ? Color(red:43/255,green:31/255,blue:39/255) : .white)
            .padding(.leading,upper ? 5 : 8).padding(.trailing,upper ? 7 : 8).padding(.vertical,upper ? 3 : 4)
            .background(on ? Color.white.opacity(0.93) : Color.black.opacity(upper ? 0.3 : 0.5),in:Capsule())
            .overlay { if !on && upper { Capsule().strokeBorder(.white.opacity(0.45),lineWidth:1) } }
            .fixedSize().allowsHitTesting(false)
    }
    @ViewBuilder private func labels(_ plane:ThemePlane)->some View {
        let s=34.0,t=plane.top(s),b=plane.bottom(s),x=plane.point(s,0).x,r=editor.reach,tied=editor.colours.linked
        pill(.init(text:L("{0}dark only"),icons:[ThemeEditor.moon]),on:r == .dark || tied,upper:true).position(x:x,y:plane.y((ThemeMath.lMax+t)/2))
        pill(.init(text:L("{0}{1}both"),icons:[ThemeEditor.sun,ThemeEditor.moon]),on:true,upper:true).position(x:x,y:plane.y((t+b)/2))
        pill(.init(text:L("{0}light only"),icons:[ThemeEditor.sun]),on:r == .light || tied,upper:true).position(x:x,y:plane.y((b+ThemeMath.lMin)/2))
    }
    /// The status pill moves to the bottom when the held bead is under it.
    private var statusLow:Bool { editor.ky.x < editor.plane.height*0.42 && editor.kx.x > editor.plane.width*0.45 }
}

/// A hint's sentence with its sun and moon icons in place of {0} and {1}.
private struct ThemeHintText: View {
    let hint:ThemeEditor.Hint
    var upper=false
    var body:some View {
        var text=Text(verbatim:"")
        var rest=upper ? hint.text.uppercased() : hint.text
        while let open=rest.range(of:"{") {
            let lead=Text(verbatim:String(rest[..<open.lowerBound]))
            text=Text("\(text)\(lead)")
            let after=rest[open.upperBound...]
            guard let close=after.firstIndex(of:"}"),let index=Int(after[..<close]),hint.icons.indices.contains(index) else { rest=String(after);continue }
            let icon=Text(Image(systemName:hint.icons[index]))
            text=Text("\(text)\(icon) ")
            rest=String(after[after.index(after:close)...])
        }
        let tail=Text(verbatim:rest)
        return Text("\(text)\(tail)")
    }
}

/// The plane of one hue as a picture, made again only when the hue or the field's size changes.
private final class ThemePlaneImage {
    private var key:(Double,Double,Double)?
    private var cached:CGImage?
    func image(for plane:ThemePlane)->CGImage? {
        let k=(plane.hue,plane.width,plane.height)
        if let key,key == k { return cached }
        key=k
        let w=Int(plane.width/3),h=Int(plane.height/3)
        guard w > 2,h > 2 else { return nil }
        var pixels=[UInt8](repeating:255,count:w*h*4)
        for j in 0..<h {
            for i in 0..<w {
                let (s,l)=plane.sl(CGPoint(x:(Double(i)+0.5)*plane.width/Double(w),y:(Double(j)+0.5)*plane.height/Double(h)))
                let c=ThemeMath.rgb(plane.hue,ThemeMath.clamp(s,ThemeMath.sMin,100),ThemeMath.clamp(l,ThemeMath.lMin,ThemeMath.lMax)),o=(j*w+i)*4
                pixels[o]=UInt8(ThemeMath.clamp(c.x.rounded(),0,255));pixels[o+1]=UInt8(ThemeMath.clamp(c.y.rounded(),0,255));pixels[o+2]=UInt8(ThemeMath.clamp(c.z.rounded(),0,255))
            }
        }
        let data=Data(pixels) as CFData
        guard let provider=CGDataProvider(data:data) else { return nil }
        cached=CGImage(width:w,height:h,bitsPerComponent:8,bitsPerPixel:32,bytesPerRow:w*4,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                       bitmapInfo:CGBitmapInfo(rawValue:CGImageAlphaInfo.noneSkipLast.rawValue),provider:provider,decode:nil,shouldInterpolate:true,intent:.defaultIntent)
        return cached
    }
}

/// The hue: Together moves both beads' hue and fits them again; Separate, the active bead's only.
private struct ThemeHueSlider: View {
    let editor:ThemeEditor
    var body:some View {
        let _=editor.tick
        let hue=editor.colours[editor.edit].h
        GeometryReader { box in
            let w=box.size.width
            ZStack(alignment:.leading) {
                Capsule().fill(LinearGradient(colors:stride(from:0.0,through:360,by:30).map { Bunni.color(ThemeMath.rgb($0,80,58)) },startPoint:.leading,endPoint:.trailing))
                    .frame(height:6)
                Circle().fill(.white).frame(width:20,height:20).shadow(color:.black.opacity(0.35),radius:1.5,y:1)
                    .overlay { Circle().stroke(.black.opacity(0.2),lineWidth:0.5) }
                    .offset(x:(w-20)*hue/359)
            }.frame(height:20).frame(maxHeight:.infinity).contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance:0).onChanged { v in
                    if !editor.hueDragging { editor.hueDragging=true;editor.mark() }
                    editor.setHue(ThemeMath.clamp(((v.location.x-10)/max(1,w-20)*359).rounded(),0,359))
                }.onEnded { _ in editor.hueDragging=false;editor.land() })
        }.frame(height:24)
            .accessibilityElement().accessibilityLabel(L("Hue")).accessibilityValue(String(Int(hue.rounded())))
            .accessibilityAdjustableAction { direction in
                editor.mark();editor.setHue((hue+(direction == .increment ? 5 : -5)+360).truncatingRemainder(dividingBy:360));editor.land()
            }
    }
}

/// B (Bunni default) and R (Recall default), then the presets, all one size.
private struct ThemeSwatches: View {
    let editor:ThemeEditor
    @Environment(\.colorScheme) private var scheme
    static var presets:[(String,BunniTheme.HSL)] { [
        (L("Lavender"),.init(h:268,s:68,l:64)),(L("Sky"),.init(h:204,s:78,l:52)),(L("Mint"),.init(h:160,s:58,l:44)),(L("Peach"),.init(h:18,s:86,l:60)),
        (L("Plum"),.init(h:300,s:55,l:32)),(L("Butter"),.init(h:48,s:92,l:62)),(L("Ink blue"),.init(h:226,s:60,l:30)),
    ] }
    var body:some View {
        let _=editor.tick
        let theme=editor.theme,l=ThemeMath.hex(editor.colours.light),d=ThemeMath.hex(editor.colours.dark)
        HStack(spacing:0) {
            chip(theme.preset == .bunni,colour:ThemeMath.parse(BunniTheme.Preset.bunni.hex)!,letter:"B",name:L("Bunni default")) { editor.chooseDefault(.bunni) }
            Spacer(minLength:4)
            chip(theme.preset == .recall,colour:ThemeMath.parse(BunniTheme.Preset.recall.hex)!,letter:"R",name:L("Recall default")) { editor.chooseDefault(.recall) }
            Spacer(minLength:4)
            Rectangle().fill(Bunni.edge(scheme)).frame(width:1,height:18)
            ForEach(Self.presets,id:\.0) { preset in
                let hex=ThemeMath.hex(preset.1)
                Spacer(minLength:4)
                chip(theme.preset == nil && (hex == l || hex == d),colour:ThemeMath.rgb(preset.1),letter:nil,name:preset.0) { editor.choosePreset(preset.1,name:preset.0) }
            }
        }
    }
    private func chip(_ current:Bool,colour:ThemeRGB,letter:String?,name:String,action:@escaping ()->Void)->some View {
        // One canvas on an even frame: the ring, the gap and the colour round the same pixel centre (owner, November 29:
        // the colour sat off centre in its ring).
        let ring=current ? Bunni.pink(scheme) : Bunni.edge(scheme),gap=LauncherStyle.surface(scheme)
        return Button(action:action) {
            Canvas { context,size in
                let c=CGPoint(x:size.width/2,y:size.height/2)
                func disc(_ r:Double)->Path { Path(ellipseIn:CGRect(x:c.x-r,y:c.y-r,width:2*r,height:2*r)) }
                context.fill(disc(current ? 15 : 14.5),with:.color(ring))
                context.fill(disc(current ? 13 : 13),with:.color(gap))
                context.fill(disc(11),with:.color(Bunni.color(colour)))
            }
            .frame(width:30,height:30)
            .overlay {
                if let letter { Text(verbatim:letter).font(.system(size:11,weight:.heavy)).foregroundStyle(ThemeMath.lum(colour) > 0.3 ? Color(red:43/255,green:31/255,blue:39/255) : .white) }
            }
            .contentShape(Circle())
        }.buttonStyle(.plain).help(name).accessibilityLabel(name).accessibilityAddTraits(current ? .isSelected : [])
    }
}

// MARK: motion when a change lands ("Breath": once, on release; never at rest, in the background or with Reduce Motion)

extension View {
    /// Takes one springy breath when a theme change lands (amplitude 0.13, 620 ms, 35 ms apart by `index`).
    func bunniBreath(_ index:Int=0,when on:Bool=true)->some View { modifier(BunniBreath(index:index,on:on)) }
}
private struct BunniBreath: ViewModifier {
    let index:Int
    let on:Bool
    @State private var playing:Date?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    func body(content:Content)->some View {
        let theme=BunniTheme.shared
        TimelineView(.animation(minimumInterval:nil,paused:playing == nil)) { context in
            content.scaleEffect(scale(context.date))
        }
        .task(id:theme.landed) {
            guard let landed=theme.landed,on,!reduceMotion,theme.motion != .off,Moving.shared.now,Date().timeIntervalSince(landed) < 0.2 else { return }
            playing=landed
            try? await Task.sleep(for:.milliseconds(660+35*index))
            if playing == landed { playing=nil }
        }
        .onChange(of:Moving.shared.now) { _,now in if !now { playing=nil } }
    }
    private func scale(_ date:Date)->Double {
        guard let playing,Moving.shared.now else { return 1 }
        let t=(date.timeIntervalSince(playing)-0.035*Double(index))/0.62
        guard t > 0,t < 1 else { return 1 }
        return 1+0.13*exp(-5.2*t)*sin(15*t)
    }
}
/// The top glow blooms once when a theme change lands.
struct BunniBloom: View {
    @State private var playing:Date?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var scheme
    var body:some View {
        let theme=BunniTheme.shared
        Group {
            if let playing {
                TimelineView(.animation(minimumInterval:nil,paused:!Moving.shared.now)) { context in
                    let t=context.date.timeIntervalSince(playing)/0.8,o=t < 0.3 ? t/0.3*0.3 : max(0,0.3*(1-(t-0.3)/0.7))
                    GeometryReader { box in
                        EllipticalGradient(colors:[Bunni.color(theme.palette(scheme).accent),Bunni.color(theme.palette(scheme).accent,0)],center:.center,startRadiusFraction:0,endRadiusFraction:0.72)
                            .frame(width:box.size.width*1.2,height:box.size.height*0.46*1.8).position(x:box.size.width/2,y:0)
                            .opacity(Moving.shared.now ? o : 0)
                    }
                }
            }
        }
        .task(id:theme.landed) {
            guard let landed=theme.landed,!reduceMotion,theme.motion != .off,Moving.shared.now,Date().timeIntervalSince(landed) < 0.2 else { return }
            playing=landed
            try? await Task.sleep(for:.milliseconds(820))
            if playing == landed { playing=nil }
        }
        .onChange(of:Moving.shared.now) { _,now in if !now { playing=nil } }
    }
}
