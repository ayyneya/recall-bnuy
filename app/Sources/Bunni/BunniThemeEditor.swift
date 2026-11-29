import SwiftUI
import AppKit
import QuartzCore

// The theme colour's picker, as the mockup's script has it (bunni-theme-picker.html): two beads on a colour field (sun
// = Light, moon = Dark), the limit lines each mode can read, the string and link button between the beads, the glow dial,
// and the springs that move them. Springs are stepped in 4 ms slices by a timer that runs only while something moves or
// a pointer is down, and never while the window isn't in front.

/// One spring: semi-implicit Euler, damping 2·√k·z.
final class ThemeSpring {
    var x:Double,v=0.0,t:Double,k:Double,z:Double
    let eps:Double
    init(_ x:Double,_ k:Double,_ z:Double,_ eps:Double) { self.x=x;t=x;self.k=k;self.z=z;self.eps=eps }
    var rest:Bool { abs(x-t) < eps && abs(v) < eps*25 }
}

@Observable final class ThemeEditor {
    typealias M=ThemeMath
    enum Hover { case none,knob,ghost,ring }
    enum Mode { case together,solo,ring }
    /// What the status pill says: a sentence with {0} and {1} for the sun and moon icons it names.
    struct Hint: Equatable { var text:String;var icons:[String]=[] }
    static let sun="sun.max.fill",moon="moon.fill"
    static func icon(_ dark:Bool)->String { dark ? moon : sun }

    /// Redraws: every frame while something moves, and after every change.
    private(set) var tick=0
    private(set) var hint=Hint(text:"")
    /// A short message in the status pill (a colour it couldn't read, Together, Undone), for 1.6 seconds.
    private(set) var message:Hint?
    private(set) var canUndo=false

    @ObservationIgnored private(set) var colours:ThemeColours
    /// Which bead is yours (watched: the hue slider shows its hue).
    private(set) var edit:Bool
    @ObservationIgnored private(set) var fun:Double
    @ObservationIgnored private(set) var plane=ThemePlane()
    @ObservationIgnored let theme:BunniTheme
    /// The window shows the mode of the bead last touched while editing (nil: the Mac's).
    @ObservationIgnored var showMode:((Bool)->Void)?

    // The springs (section 7 of the spec).
    @ObservationIgnored let kx=ThemeSpring(0,560,0.82,0.12)
    @ObservationIgnored let ky=ThemeSpring(0,560,0.82,0.12)
    @ObservationIgnored let gx=ThemeSpring(0,420,0.78,0.12)
    @ObservationIgnored let gy=ThemeSpring(0,420,0.78,0.12)
    @ObservationIgnored let sc=ThemeSpring(1,760,0.6,0.002)
    @ObservationIgnored let gsc=ThemeSpring(0,620,0.62,0.004)
    @ObservationIgnored let sq=ThemeSpring(0,900,0.3,0.003)
    @ObservationIgnored let st=ThemeSpring(0,760,0.42,0.004)
    @ObservationIgnored let bulge=ThemeSpring(0,600,0.2,0.15)
    @ObservationIgnored let hexX=ThemeSpring(0,1400,0.2,0.08)
    @ObservationIgnored let wob=ThemeSpring(0,300,0.22,0.05)
    @ObservationIgnored let gl:ThemeSpring
    @ObservationIgnored let tix=ThemeSpring(0,420,0.85,0.2)
    @ObservationIgnored let tiy=ThemeSpring(0,420,0.85,0.2)
    private var springs:[ThemeSpring] { [kx,ky,gx,gy,sc,gsc,sq,st,bulge,hexX,wob,gl,tix,tiy] }

    static let hit=19.0,ringRadius=25.0,arcStart=Double.pi*0.75,arcSweep=Double.pi*1.5,tieReach=46.0,wallReach=3.0,detent=7.0

    struct Pointer {
        var x=0.0,y=0.0,ox=0.0,oy=0.0,vx=0.0,vy=0.0,tm=0.0
        var down=false,pending=false,mode=Mode.together,cut=false,armed=false,join=false,tap=false
        var h0=0.0,sx=0.0,sy=0.0,a=0.0,fr=0.0
    }
    struct Contact { var x=0.0,y=0.0,nx=0.0,ny = -1.0,f=0.0,r=1.0,edge=ThemePlane.Edge.none }
    @ObservationIgnored private(set) var pointer=Pointer()
    @ObservationIgnored private(set) var catching=false
    @ObservationIgnored private(set) var blocked=false
    @ObservationIgnored private(set) var twang=false
    @ObservationIgnored private(set) var stuck=false
    @ObservationIgnored private(set) var split=false
    @ObservationIgnored private(set) var flash=0.0
    @ObservationIgnored private(set) var snapA=0.0
    @ObservationIgnored private(set) var angle=0.0
    @ObservationIgnored private(set) var hover=Hover.none
    @ObservationIgnored private(set) var contact=Contact()
    @ObservationIgnored private(set) var cutLine=(0.0,0.0,0.0,0.0)
    @ObservationIgnored private var tieSide=1.0
    @ObservationIgnored private var history:[(ThemeColours,Bool,Double)]=[]
    @ObservationIgnored private var markedAt:(ThemeColours,Double)?
    @ObservationIgnored private var timer:Timer?
    @ObservationIgnored private var last=0.0
    @ObservationIgnored private var active=true
    @ObservationIgnored private var messageID=0
    @ObservationIgnored var hueDragging=false

    private var calm:Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }

    init(theme:BunniTheme = .shared,dark:Bool) {
        self.theme=theme
        colours=theme.colours;fun=theme.glow;edit=dark
        gl=ThemeSpring(theme.glow,340,0.9,0.002)
        layout();snap();hint=base()
    }

    // MARK: the model

    var reach:ThemePlane.Reach { colours.linked ? .both : edit ? .dark : .light }
    func at(_ dark:Bool)->CGPoint { plane.point(colours[dark].s,colours[dark].l) }
    var isSplit:Bool { colours.split }
    var leader:Bool { colours.leader(edit,plane) }
    var one:Bool { colours.linked && !split }
    var activeColour:ThemeRGB { theme.palette(edit ? .dark : .light).accent }
    func colour(_ dark:Bool)->ThemeRGB { M.rgb(colours[dark]) }
    var glowText:Hint { fun < 0.005 ? Hint(text:L("No glow")) : Hint(text:L("Glow {0}%",String(Int((fun*100).rounded())))) }
    func base()->Hint {
        if !isSplit { return colours.linked ? Hint(text:L("{0}{1} One colour"),icons:[Self.sun,Self.moon]) : Hint(text:L("{0}{1} Same, untied"),icons:[Self.sun,Self.moon]) }
        if colours.linked { let l=leader;return Hint(text:L("{0} leads, {1} waits"),icons:[Self.icon(l),Self.icon(!l)]) }
        return Hint(text:L("{0} {1} Separate"),icons:[Self.sun,Self.moon])
    }
    private func setHint(_ h:Hint) { if h != hint { hint=h } }
    func say(_ h:Hint) {
        messageID+=1;let id=messageID;message=h
        DispatchQueue.main.asyncAfter(deadline:.now()+1.6) { [weak self] in if self?.messageID == id { self?.message=nil } }
    }
    func layout() { plane.curves(colours[edit].h);render() }
    private func render() { tick &+= 1 }
    /// Every view follows the colours as they change; they're saved when the gesture ends (commit).
    private func apply() { theme.preview(colours,glow:fun);render() }

    // MARK: undo: one step per gesture

    func mark() {
        markedAt=(colours,fun)
        if let top=history.last,top.0 == colours && top.2 == fun { return }
        history.append((colours,edit,fun));if history.count > 40 { history.removeFirst() }
        canUndo=true
    }
    private var changed:Bool { markedAt.map { $0.0 != colours || $0.1 != fun } ?? false }
    /// A gesture ended: saved, and the change's motion plays once if anything changed.
    func land() {
        let moved=changed;markedAt=nil
        theme.commit(motion:moved && !calm && active)
    }
    func undo() {
        guard !pointer.down else { return }
        while let top=history.popLast() {
            if top.0 == colours && top.2 == fun { continue }
            colours=top.0;fun=top.2
            if top.1 != edit { setEdit(top.1) }
            layout();apply();setHint(base());say(Hint(text:L("Undone")));theme.commit(motion:false)
            canUndo = !history.isEmpty;kick();return
        }
        canUndo=false
    }

    // MARK: changes

    /// Which bead is yours. Nothing moves: the two beads trade emphasis, and the window shows that mode.
    func setEdit(_ dark:Bool) {
        guard dark != edit else { return }
        edit=dark
        for (a,b) in [(kx,gx),(ky,gy)] { swap(&a.x,&b.x);swap(&a.v,&b.v);swap(&a.t,&b.t) }
        if gsc.x > 0.5 { let s=sc.x;sc.x=gsc.x;gsc.x=s }
        layout();apply();showMode?(dark);kick()
    }
    func setLinked(_ v:Bool) {
        guard v != colours.linked else { return }
        colours.linked=v
        if v { let c=colours[edit];colours[!edit].h=c.h;plane.curves(c.h);colours.lead(edit,c.s,c.l,plane);sq.v+=6 }
        say(Hint(text:v ? L("Together") : L("Separate: each bead moves on its own")))
        layout();apply();setHint(base());kick()
    }
    private func cut() {
        cutLine=(gx.x,gy.x,kx.x,ky.x);snapA=1;colours.linked=false;pointer.cut=false
        layout();apply();say(Hint(text:L("String snapped. They move separately now")))
    }
    func setHue(_ h:Double) {
        if colours.linked {
            let ld=leader;colours.light.h=h;colours.dark.h=h;plane.curves(h);colours.lead(ld,colours[ld].s,colours[ld].l,plane)
        } else { colours[edit].h=h;plane.curves(h);colours.put(edit,colours[edit].s,colours[edit].l,plane) }
        layout();apply();setHint(base());kick()
    }
    func setGlow(_ v:Double) { fun=M.clamp(v,0,1);apply();kick() }
    /// A colour from the hex field or a swatch: an unreadable one moves to the closest readable one, and says so.
    func tryColour(_ c:BunniTheme.HSL,label:String) {
        var (h,s,l)=((c.h.truncatingRemainder(dividingBy:360)+360).truncatingRemainder(dividingBy:360),c.s,c.l)
        plane.curves(h)
        var z=plane.zone(s,l)
        if z == .grey || z == .pale || z == .deep {
            hexX.v-=520
            say(Hint(text:z == .grey ? L("{0} was too grey to read. Using the closest",label) : z == .pale ? L("{0} was too pale to read. Using the closest",label)
                                     : L("{0} was too deep to read. Using the closest",label)))
            s=max(s,M.sMin);l=M.clamp(l,M.lMin,M.lMax);z=plane.zone(s,l)
        }
        var m=edit
        if colours.linked { colours.light.h=h;colours.dark.h=h;m=colours.lead(edit,s,l,plane) }
        else { m=z == .both ? edit : z == .dark;colours[m].h=h;colours.put(m,s,l,plane) }
        if m != edit { setEdit(m) }
        layout();apply();setHint(base());kick()
    }
    func chooseDefault(_ preset:BunniTheme.Preset) {
        mark()
        colours.linked=true;tieSide=1;fun=preset.glow
        tryColour(ThemeMath.hsl(ThemeMath.parse(preset.hex)!),label:preset == .bunni ? L("Bunni default") : L("Recall default"))
        land()
    }
    func choosePreset(_ c:BunniTheme.HSL,name:String) { mark();tryColour(c,label:name);land() }
    /// The hex field: three or six digits; anything else shakes it.
    func enterHex(_ text:String) {
        guard let rgb=ThemeMath.parse(text) else { hexX.v-=380;render();kick();return }
        mark();tryColour(ThemeMath.hsl(rgb),label:ThemeMath.hex(rgb));land()
    }

    // MARK: the pointer (field coordinates, points)

    private func under(_ x:Double,_ y:Double)->Hover {
        let dk=hypot(x-kx.x,y-ky.x),dg=gsc.x > 0.3 ? hypot(x-gx.x,y-gy.x) : 1e9
        return min(dk,dg) > Self.hit ? (dk < Self.ringRadius+9 ? .ring : .none) : dk <= dg ? .knob : .ghost
    }
    func hovering(_ p:CGPoint?) {
        guard !pointer.down else { return }
        let h=p.map { under($0.x,$0.y) } ?? .none
        if h != hover { hover=h;kick() }
    }
    var cursorGrab:Bool { pointer.down || hover != .none }
    private func track(_ p:CGPoint,_ time:Double) {
        let x=p.x+pointer.ox,y=p.y+pointer.oy,dt=max(1,(time-pointer.tm)*1000)
        if pointer.tm > 0 { pointer.vx=pointer.vx*0.5+(x-pointer.x)/dt*500;pointer.vy=pointer.vy*0.5+(y-pointer.y)/dt*500 }
        pointer.x=x;pointer.y=y;pointer.tm=time
    }
    func down(_ p:CGPoint,_ time:Double) {
        guard !pointer.down,active else { return }
        let hit0=under(p.x,p.y),hit=hit0 == .ring ? .none : hit0,one=colours.linked && !isSplit
        mark()
        pointer=Pointer();stuck=false;twang=false
        if hit0 == .ring {
            pointer.mode = .ring;pointer.a=atan2(p.y-ky.x,p.x-kx.x);pointer.fr=fun;pointer.down=true;hover = .none
            setHint(glowText);kick();return
        }
        pointer.tap=hit == .knob && one
        var m=hit == .ghost ? !edit : edit
        if one { pointer.mode = .together }
        else if hit != .none {
            if !colours.linked { pointer.mode = .solo } else if m == leader { pointer.mode = .together } else { pointer.mode = .solo;pointer.cut=true }
        } else {
            let n=plane.nearest(p,.any),(s,l)=plane.sl(n.point),z=plane.zone(s,l)
            if colours.linked {
                let ld=leader
                if z == .both || (ld ? z == .dark : z == .light) { pointer.mode = .together;m=ld } else { pointer.mode = .solo;m = !ld;pointer.cut=true }
            } else {
                pointer.mode = .solo
                m=z != .both ? z == .dark : hypot(p.x-gx.x,p.y-gy.x) < hypot(p.x-kx.x,p.y-ky.x) ? !edit : edit
            }
        }
        if m != edit { setEdit(m) }
        if hit != .none {
            let t=at(edit);pointer.ox=t.x-p.x;pointer.oy=t.y-p.y;pointer.pending=true;pointer.sx=p.x;pointer.sy=p.y
            catching = !colours.linked && !isSplit
        } else { catching=true;if pointer.cut { cut() } }
        if pointer.mode == .solo { pointer.h0=colours[edit].h;pointer.join=ThemeColours.readable(edit,colours[!edit],width:plane.width,height:plane.height) }
        track(p,time);pointer.down=true;blocked=false;hover = .none;kick()
    }
    func move(_ p:CGPoint,_ time:Double) {
        guard pointer.down else { return }
        if pointer.mode == .ring {
            let x=p.x-kx.x,y=p.y-ky.x,a=atan2(y,x)
            var d=a-pointer.a;d-=(d/(2 * .pi)).rounded()*2 * .pi;pointer.a=a
            if hypot(x,y) > 6 { pointer.fr=M.clamp(pointer.fr+d/Self.arcSweep,-0.06,1.06) }
            var v=M.clamp(pointer.fr,0,1)
            for s in [1.0/3,2.0/3] where abs(v-s) < 0.025 { v=s }
            setGlow(v);gl.x=fun;gl.t=fun;gl.v=0;setHint(glowText);return
        }
        if pointer.pending {
            if hypot(p.x-pointer.sx,p.y-pointer.sy) < 3 { return }
            pointer.pending=false;if pointer.cut { cut() }
        }
        track(p,time);kick()
    }
    func up() {
        guard pointer.down else { return }
        pointer.down=false
        if pointer.mode == .ring { pointer.mode = .together;setHint(base());render();kick();land();return }
        let tap=pointer.pending && pointer.tap
        if !pointer.pending && pointer.mode == .solo && stuck { colours.linked=true;sq.v+=10;flash=1;contact.edge = .none;say(Hint(text:L("Together"))) }
        if blocked { twang=true;bulge.v-=bulge.x*5 }
        pointer.pending=false;pointer.cut=false;blocked=false;stuck=false;catching=false
        layout();apply();setHint(base());kick()
        if tap { setEdit(!edit);setHint(base()) }
        land()
    }

    // MARK: driving the bead held

    private static func rub(_ d:Double,_ r:Double)->Double { (1-1/(d*0.55/r+1))*r }
    /// Together: the pointer goes anywhere readable; each bead follows as far as its mode can read.
    private func driveTogether() {
        let p=CGPoint(x:pointer.x,y:pointer.y),n=plane.nearest(p,.any),wall=n.distance > 0.5
        var fx=n.point.x,fy=n.point.y,tx=fx,ty=fy
        if wall { let f=Self.rub(n.distance,Self.wallReach);tx+=(p.x-n.point.x)/n.distance*f;ty+=(p.y-n.point.y)/n.distance*f }
        let nb=plane.nearest(CGPoint(x:fx,y:fy),.both),hit = !wall && nb.distance > 0 && nb.distance < Self.detent
        if hit { fx=nb.point.x;tx=fx;fy=nb.point.y;ty=fy }
        if hit != stuck { stuck=hit;catching=true }
        let was=split,(s,l)=plane.sl(CGPoint(x:fx,y:fy)),m=colours.lead(edit,s,l,plane)
        if m != edit { setEdit(m) }
        split=isSplit
        if split != was { contact=Contact(x:nb.point.x,y:nb.point.y,nx:0,ny:0,f:0,r:1,edge:nb.edge);flash=0.9;if split { wob.v+=140 } else { sq.v+=10 } }
        if split { let dx=kx.x-gx.x,dy=ky.x-gy.x,len=max(1e-9,hypot(dx,dy));wob.v+=(-pointer.vx*dy+pointer.vy*dx)/len*0.012 }
        blocked=false;bulge.t=0;kx.t=tx;ky.t=ty
        setHint(base());apply()
    }
    /// Separate: one bead, inside its own mode's colours; its line holds it back. Dropped on the other, they join.
    private func driveSolo() {
        let o = !edit,p=CGPoint(x:pointer.x,y:pointer.y),n=plane.nearest(p,edit ? .dark : .light)
        var tx=n.point.x,ty=n.point.y,msg:Hint?=nil,hit=false
        if pointer.join {
            let other=at(o),d=hypot(n.point.x-other.x,n.point.y-other.y)
            if d > 16 { pointer.armed=true } else if pointer.armed && d < 12 { hit=true;tx=other.x;ty=other.y }
        }
        if hit != stuck { stuck=hit;catching=true;if hit { sq.v+=8;flash=0.6 } }
        if hit { blocked=false;contact.f=0;msg=Hint(text:L("Let go to join")) }
        else if n.distance < 0.5 { blocked=false;contact.f=0 }
        else {
            let nx=(p.x-n.point.x)/n.distance,ny=(p.y-n.point.y)/n.distance
            let line=(n.edge == .top && !edit) || (n.edge == .bottom && edit),r=line ? 30 : Self.wallReach,f=Self.rub(n.distance,r)
            tx+=nx*f;ty+=ny*f
            if !blocked { blocked=true;let v=M.clamp((pointer.vx*nx+pointer.vy*ny)/1400,0,1);sq.v+=v*26;flash=max(flash,v) }
            contact=Contact(x:n.point.x,y:n.point.y,nx:nx,ny:ny,f:f,r:line ? r : 40,edge:n.edge)
            if line { msg=Hint(text:L("{0} stops here"),icons:[Self.icon(edit)]) }
        }
        bulge.t=blocked ? contact.f : 0;kx.t=tx;ky.t=ty
        let h=hit ? colours[o].h : pointer.h0
        if h != colours[edit].h { colours[edit].h=h;layout() }
        if hit { colours[edit].s=colours[o].s;colours[edit].l=colours[o].l }
        else { let (s,l)=plane.sl(n.point);colours.put(edit,s,l,plane) }
        setHint(msg ?? base());apply()
    }
    private func targets() {
        let off = !colours.linked && !isSplit ? 10.0 : 0,a=at(edit),b=at(!edit),w=plane.width
        kx.t=M.clamp(a.x+off,17,w-17);ky.t=a.y;gx.t=M.clamp(b.x-off,17,w-17);gy.t=b.y;gl.t=fun;tieTargets()
    }
    /// The link button rides on the string; when the beads are close it steps aside, towards the middle of the field.
    private func tieTargets() {
        let ax=kx.t,ay=ky.t,single=colours.linked && !isSplit,bx=single ? ax : gx.t,by=single ? ay : gy.t
        let mx=(ax+bx)/2,my=(ay+by)/2,dx=bx-ax,dy=by-ay,len=hypot(dx,dy)
        var cx=plane.width/2-mx,cy=plane.height/2-my
        let cl=hypot(cx,cy)
        if cl < 6 { cx=0;cy = -1 } else { cx/=cl;cy/=cl }
        var ux=cx,uy=cy
        if len > 2 {
            let px = -dy/len,py=dx/len
            if (px*cx+py*cy)*tieSide < -0.15 { tieSide = -tieSide }
            let w=min(1,len/30);ux=px*tieSide*w+cx*(1-w);uy=py*tieSide*w+cy*(1-w)
            let l=max(1e-9,hypot(ux,uy));ux/=l;uy/=l
        }
        let off=max(0,Self.tieReach*Self.tieReach-len*len/4).squareRoot()
        tix.t=M.clamp(mx+ux*off,14,plane.width-14);tiy.t=M.clamp(my+uy*off,14,plane.height-14)
    }
    /// Everything at its target at once (a new size, focus lost, Reduce Motion).
    func snap() {
        targets();split=isSplit;gsc.t=colours.linked && !split ? 0 : 0.84
        for s in [kx,ky,gx,gy,gsc,gl,tix,tiy] { s.x=s.t;s.v=0 }
    }
    func resize(_ size:CGSize) {
        guard size.width > 60,abs(size.width-plane.width) > 0.5 || abs(size.height-plane.height) > 0.5 else { return }
        plane.resize(size.width,size.height);layout()
        if !pointer.down { snap() }
        render()
    }
    /// Reloads what the theme holds (the card opened, or the theme changed from elsewhere).
    func sync() {
        guard !pointer.down,theme.colours != colours || theme.glow != fun else { return }
        colours=theme.colours;fun=theme.glow;layout();snap();setHint(base());render()
    }

    // MARK: the clock: runs only while something is unsettled, a flash fades or a pointer is down

    func kick() {
        guard active,timer == nil else { return }
        last=0
        let t=Timer(timeInterval:1/120,repeats:true) { [weak self] _ in self?.step() }
        RunLoop.main.add(t,forMode:.common);timer=t
    }
    private func stop() { timer?.invalidate();timer=nil;last=0 }
    /// The window lost focus or was hidden: the drag ends, everything jumps to its end, the clock stops. Back in front,
    /// it waits for the next touch.
    func setActive(_ value:Bool) {
        guard value != active else { return }
        active=value
        if !value { up();snap();flash=0;snapA=0;sq.x=sq.t;sq.v=0;st.x=0;st.t=0;st.v=0;bulge.x=0;bulge.t=0;bulge.v=0;wob.x=0;wob.v=0;hexX.x=0;hexX.v=0;stop();render() }
    }
    private func step() {
        let now=CACurrentMediaTime(),dt=last > 0 ? min(0.034,now-last) : 1.0/60;last=now
        targets()
        let driving=pointer.down && !pointer.pending && pointer.mode != .ring
        if !driving { bulge.t=0;blocked=false }
        if driving {
            if pointer.mode == .together { driveTogether() } else { driveSolo() }
            let a=kx.t,b=ky.t;targets();kx.t=a;ky.t=b
        }
        split=isSplit
        let single=colours.linked && !split
        gsc.t=single ? 0 : 0.84+(hover == .ghost ? 0.1 : 0);sc.t=(driving ? 1.14 : 1)+(hover == .knob && !driving ? 0.08 : 0)
        if single && gsc.rest { gx.x=kx.x;gx.t=kx.x;gy.x=ky.x;gy.t=ky.x;gx.v=0;gy.v=0 }
        st.t=blocked ? contact.f/contact.r : 0
        let lock=driving && !catching
        if catching { kx.k=1500;ky.k=1500;kx.z=0.88;ky.z=0.88 } else { kx.k=twang ? 640 : 560;ky.k=kx.k;kx.z=twang ? 0.5 : 0.82;ky.z=kx.z }
        let n=max(1,Int((dt/0.004).rounded(.up))),h=dt/Double(n),calm=calm
        for _ in 0..<n {
            for o in springs {
                if calm || (lock && (o === kx || o === ky)) || (blocked && o === st) { o.x=o.t;o.v=0;continue }
                let c=2*o.k.squareRoot()*o.z;o.v+=(-o.k*(o.x-o.t)-c*o.v)*h;o.x+=o.v*h
            }
        }
        var moving=false
        for o in springs { if o.rest { o.x=o.t;o.v=0 } else { moving=true } }
        if catching && hypot(kx.x-kx.t,ky.x-ky.t) < 1.5 { catching=false }
        if twang && kx.rest && ky.rest { twang=false }
        pointer.vx*=0.8;pointer.vy*=0.8
        if calm { flash=0;snapA=0 } else { flash*=exp(-dt*8);snapA*=exp(-dt*11) }
        if flash < 0.01 { flash=0 }
        if snapA < 0.02 { snapA=0 }
        if blocked { angle=atan2(contact.ny,contact.nx) }
        render()
        if !(moving || catching || flash > 0 || snapA > 0 || pointer.down) { stop() }
    }

    // MARK: the keyboard (field focused)

    /// Arrows move the active (or leading) bead by 1.5, Shift by 5.
    func arrow(dx:Double,dy:Double,shift:Bool,repeating:Bool) {
        guard !pointer.down else { return }
        if !repeating { mark() }
        let k=shift ? 5.0 : 1.5
        if colours.linked {
            let ld=leader,m=colours.lead(ld,colours[ld].s+dx*k,colours[ld].l+dy*k,plane)
            if m != edit { setEdit(m) }
        } else {
            let c=colours[edit],p=plane.point(M.clamp(c.s+dx*k,0,100),M.clamp(c.l+dy*k,0,100)),n=plane.nearest(p,edit ? .dark : .light),(s,l)=plane.sl(n.point)
            colours.put(edit,s,l,plane)
            if n.distance > 0.5 {
                contact=Contact(x:n.point.x,y:n.point.y,nx:(p.x-n.point.x)/n.distance,ny:(p.y-n.point.y)/n.distance,f:0,r:1,edge:n.edge)
                sq.v+=9;bulge.v+=110;flash=0.8
            }
        }
        apply();setHint(base());kick();land()
    }
    /// [ and - lower the glow by 5%, ] and = raise it.
    func nudgeGlow(_ up:Bool,repeating:Bool) {
        if !repeating { mark() }
        setGlow(((fun+(up ? 0.05 : -0.05))*20).rounded()/20);gl.t=fun
        say(glowText);land()
    }
}
