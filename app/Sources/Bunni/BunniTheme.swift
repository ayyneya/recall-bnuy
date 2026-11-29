import SwiftUI
import AppKit

// Bunni's theme colour (Settings › General › Theme colour): one colour for Light and one for Dark, and how far it glows
// into the app. The maths is the mockup's (bunni-theme-picker.html, v16) as it is: WCAG contrast, the readable
// regions of each mode, the derived colours and the OKLCH glow. The two defaults are the apps' own colours, not derived.

/// A colour as 0 to 255 a channel.
typealias ThemeRGB = SIMD3<Double>

enum ThemeMath {
    /// The outer walls: too grey, too pale, too deep for any mode.
    static let sMin=18.0,lMax=86.0,lMin=18.0
    /// Curve samples per hue, and the contrast the theme colour keeps (3, plus a hair).
    static let samples=128,need=3.06
    static let white=ThemeRGB(255,255,255),inkDark=ThemeRGB(30,18,26)

    static func clamp(_ v:Double,_ a:Double,_ b:Double)->Double { v < a ? a : v > b ? b : v }
    static func ramp(_ f:Double,_ a:Double,_ b:Double)->Double { clamp((f-a)/(b-a),0,1) }
    static func mix(_ a:ThemeRGB,_ b:ThemeRGB,_ t:Double)->ThemeRGB { a+(b-a)*t }
    static func rgb(_ h:Double,_ s:Double,_ l:Double)->ThemeRGB {
        let h=(h.truncatingRemainder(dividingBy:360)+360).truncatingRemainder(dividingBy:360),s=s/100,l=l/100
        func k(_ n:Double)->Double { (n+h/30).truncatingRemainder(dividingBy:12) }
        let a=s*min(l,1-l)
        func f(_ n:Double)->Double { l-a*max(-1,min(k(n)-3,min(9-k(n),1))) }
        return ThemeRGB(f(0)*255,f(8)*255,f(4)*255)
    }
    static func rgb(_ c:BunniTheme.HSL)->ThemeRGB { rgb(c.h,c.s,c.l) }
    static func hsl(_ c:ThemeRGB)->BunniTheme.HSL {
        let r=c.x/255,g=c.y/255,b=c.z/255,mx=max(r,g,b),mn=min(r,g,b),l=(mx+mn)/2
        var h=0.0,s=0.0
        if mx != mn {
            let d=mx-mn
            s=l > 0.5 ? d/(2-mx-mn) : d/(mx+mn)
            h=mx == r ? (g-b)/d+(g < b ? 6 : 0) : mx == g ? (b-r)/d+2 : (r-g)/d+4
            h*=60
        }
        return BunniTheme.HSL(h:h,s:s*100,l:l*100)
    }
    static func lin(_ c:Double)->Double { let c=c/255;return c <= 0.03928 ? c/12.92 : pow((c+0.055)/1.055,2.4) }
    static func lum(_ c:ThemeRGB)->Double { 0.2126*lin(c.x)+0.7152*lin(c.y)+0.0722*lin(c.z) }
    static func con(_ a:ThemeRGB,_ b:ThemeRGB)->Double { let x=lum(a),y=lum(b);return (max(x,y)+0.05)/(min(x,y)+0.05) }
    static func minCon(_ c:ThemeRGB,_ surfaces:[ThemeRGB])->Double { surfaces.reduce(99) { min($0,con(c,$1)) } }
    static func hex(_ c:ThemeRGB)->String {
        let v={ (x:Double) in Int(clamp(x.rounded(),0,255)) }
        return String(format:"#%02X%02X%02X",v(c.x),v(c.y),v(c.z))
    }
    static func hex(_ c:BunniTheme.HSL)->String { hex(rgb(c)) }
    static func parse(_ text:String)->ThemeRGB? {
        var v=text.filter(\.isHexDigit)
        if v.count == 3 { v=v.map { "\($0)\($0)" }.joined() }
        guard v.count == 6,let n=UInt32(v,radix:16) else { return nil }
        return ThemeRGB(Double(n >> 16 & 255),Double(n >> 8 & 255),Double(n & 255))
    }
    static func hex3(_ value:UInt32)->ThemeRGB { ThemeRGB(Double(value >> 16 & 255),Double(value >> 8 & 255),Double(value & 255)) }
    /// Yellows and greens look neon as big surfaces, so backgrounds carry less of them.
    static func tame(_ h:Double)->Double {
        let d=abs(((h-95).truncatingRemainder(dividingBy:360)+540).truncatingRemainder(dividingBy:360)-180)
        return d < 75 ? 1-0.45*(1-d/75) : 1
    }
    struct Surfaces { var bg,card,soft2,line:(Double,Double,Double) }
    static func surfaces(dark:Bool,_ h:Double)->Surfaces {
        let k=tame(h)
        return dark ? Surfaces(bg:(h,22,9),card:(h,18,14),soft2:(h,14,11),line:(h,15,22))
                    : Surfaces(bg:(h,70*k,95),card:(h,60*k,98.5),soft2:(h,30*k,93),line:(h,30*k,89))
    }
    /// Slides lightness (never hue) until the colour clears `need` against everything it sits on.
    static func tune(_ h:Double,_ s:Double,_ l:Double,_ on:[ThemeRGB],_ need:Double,_ dir:Double)->ThemeRGB {
        let c=rgb(h,s,l)
        if minCon(c,on) >= need { return c }
        var a=l,b:Double=dir > 0 ? 100 : 0
        for _ in 0..<12 { let m=(a+b)/2;if minCon(rgb(h,s,m),on) >= need { b=m } else { a=m } }
        return rgb(h,s,b)
    }
    /// The nearest lightness (same hue) that passes; else a colour known to pass.
    static func seek(_ h:Double,_ s:Double,_ l:Double,_ ok:(ThemeRGB)->Bool,_ fallback:ThemeRGB)->ThemeRGB {
        var d=0.0
        while d <= 100 {
            for x in [l-d,l+d] where x >= 0 && x <= 100 { let c=rgb(h,s,x);if ok(c) { return c } }
            d+=0.25
        }
        return fallback
    }
    /// OKLCH, so a glow is equally gentle in every hue.
    static func okHue(_ c:ThemeRGB)->Double {
        let r=lin(c.x),g=lin(c.y),b=lin(c.z)
        let l=cbrt(0.4122214708*r+0.5363325363*g+0.0514459929*b),m=cbrt(0.2119034982*r+0.6806995451*g+0.1073969566*b),s=cbrt(0.0883024619*r+0.2817188376*g+0.6299787005*b)
        return atan2(0.0259040371*l+0.7827717662*m-0.808675766*s,1.9779984951*l-2.428592205*m+0.4505937099*s)*180 / .pi
    }
    private static func gam(_ c:Double)->Double { 255*(c <= 0.0031308 ? 12.92*max(0,c) : 1.055*pow(min(1,c),1/2.4)-0.055) }
    static func lch(_ L:Double,_ chroma:Double,_ hue:Double)->ThemeRGB {
        let h=hue * .pi/180
        var c=chroma
        for _ in 0..<30 {
            let a=c*cos(h),b=c*sin(h)
            let l0=L+0.3963377774*a+0.2158037573*b,m0=L-0.1055613458*a-0.0638541728*b,s0=L-0.0894841775*a-1.291485548*b
            let l=l0*l0*l0,m=m0*m0*m0,s=s0*s0*s0
            let r=4.0767416621*l-3.3077115913*m+0.2309699292*s,g = -1.2684380046*l+2.6097574011*m-0.3413193965*s,q = -0.0041960863*l-0.7034186147*m+1.707614701*s
            if min(r,g,q) >= -0.001 && max(r,g,q) <= 1.001 { return ThemeRGB(gam(r),gam(g),gam(q)) }
            c*=0.88
        }
        let v=gam(L*L*L);return ThemeRGB(v,v,v)
    }
    /// OKLab (L, a, b) of a colour, and back (clamped to sRGB): straight lines in OKLab keep one hue and move lightness
    /// and chroma together, so a blend never dips through a darker, greyer (brown, olive) middle.
    static func lab(_ c:ThemeRGB)->SIMD3<Double> {
        let r=lin(c.x),g=lin(c.y),b=lin(c.z)
        let l=cbrt(0.4122214708*r+0.5363325363*g+0.0514459929*b),m=cbrt(0.2119034982*r+0.6806995451*g+0.1073969566*b),s=cbrt(0.0883024619*r+0.2817188376*g+0.6299787005*b)
        return SIMD3(0.2104542553*l+0.793617785*m-0.0040720468*s,1.9779984951*l-2.428592205*m+0.4505937099*s,0.0259040371*l+0.7827717662*m-0.808675766*s)
    }
    /// sRGB, 0 to 255, unrounded (so a picture can dither it).
    static func rgb(lab v:SIMD3<Double>)->ThemeRGB {
        let l0=v.x+0.3963377774*v.y+0.2158037573*v.z,m0=v.x-0.1055613458*v.y-0.0638541728*v.z,s0=v.x-0.0894841775*v.y-1.291485548*v.z
        let l=l0*l0*l0,m=m0*m0*m0,s=s0*s0*s0
        return ThemeRGB(gam(4.0767416621*l-3.3077115913*m+0.2309699292*s),gam(-1.2684380046*l+2.6097574011*m-0.3413193965*s),gam(-0.0041960863*l-0.7034186147*m+1.707614701*s))
    }
    /// From a to b in OKLab, t of the way.
    static func okMix(_ a:ThemeRGB,_ b:ThemeRGB,_ t:Double)->ThemeRGB { rgb(lab:lab(a)+(lab(b)-lab(a))*t) }
    /// Lightness, chroma and hue (degrees) in OKLCH.
    static func lch(_ c:ThemeRGB)->(l:Double,c:Double,h:Double) {
        let v=lab(c);return (v.x,(v.y*v.y+v.z*v.z).squareRoot(),(atan2(v.z,v.y)*180 / .pi+360).truncatingRemainder(dividingBy:360))
    }
    /// Whether OKLCH (L, C, hue) is a colour sRGB can show.
    static func inGamut(_ L:Double,_ chroma:Double,_ hue:Double)->Bool {
        let h=hue * .pi/180,a=chroma*cos(h),b=chroma*sin(h)
        let l0=L+0.3963377774*a+0.2158037573*b,m0=L-0.1055613458*a-0.0638541728*b,s0=L-0.0894841775*a-1.291485548*b
        let l=l0*l0*l0,m=m0*m0*m0,s=s0*s0*s0
        let r=4.0767416621*l-3.3077115913*m+0.2309699292*s,g = -1.2684380046*l+2.6097574011*m-0.3413193965*s,q = -0.0041960863*l-0.7034186147*m+1.707614701*s
        return min(r,g,q) >= -0.0005 && max(r,g,q) <= 1.0005
    }
    /// The most chroma a lightness and hue can have in sRGB.
    static func maxChroma(_ L:Double,_ hue:Double)->Double {
        var a=0.0,b=0.4
        for _ in 0..<16 { let m=(a+b)/2;if inGamut(L,m,hue) { a=m } else { b=m } }
        return a
    }
    /// The lightness where a hue is most vivid (between 0.40 and 0.98).
    static func cusp(_ hue:Double)->Double {
        var best=0.40,most = -1.0,L=0.40
        while L <= 0.98+1e-9 { let c=maxChroma(L,hue);if c > most { most=c;best=L };L+=0.005 }
        return best
    }
    /// The BUNNI sticker's colours for a theme colour: its hue only, always vivid (section 1 of the 1.6.7.4 spec): an
    /// outline white reads against, a pastel inner ear and shade, pale letters and an almost white ear.
    static func sticker(_ accent:ThemeRGB)->(tag:ThemeRGB,fill:ThemeRGB,inner:ThemeRGB,shade:ThemeRGB,letter:ThemeRGB) {
        let h=lch(accent).h
        var L=clamp(cusp(h),0.52,0.78),tag=lch(L,min(0.24,0.97*maxChroma(L,h)),h)
        while con(tag,white) < 2.1 && L > 0.40 { L-=0.005;tag=lch(L,min(0.24,0.97*maxChroma(L,h)),h) }
        let innerL=clamp(L+0.14,0.80,0.90)
        return (tag,lch(0.975,0.012,h),lch(innerL,0.115,h),lch(innerL-0.01,0.10,h),lch(0.90,0.055,h))
    }
    /// The same colour in another hue at the same luminance, so it keeps every contrast it had: the Discord panel's and
    /// Customize's base colours in the theme's hue. `strength` scales its saturation (the theme's own, 0 to 1).
    static func rehue(_ c:ThemeRGB,hue:Double,strength:Double)->ThemeRGB {
        let o=hsl(c),s=clamp(o.s*strength,0,100),target=lum(c)
        var a=0.0,b=100.0
        for _ in 0..<18 { let m=(a+b)/2;if lum(rgb(hue,s,m)) < target { a=m } else { b=m } }
        return rgb(hue,s,(a+b)/2)
    }
}

/// Every colour the app takes from the theme, for one mode.
struct ThemePalette: Equatable {
    var bg,bg2,glow2,glow3,card,soft2,line:ThemeRGB
    var accent,accent2,fill,fill2,on,ink,thumb,off,edge,text,muted,danger,soft,soft3:ThemeRGB
    /// The Recall glow's colour and strength over the window, and how far it reaches (LauncherBackground: 240).
    var glow:ThemeRGB,glowAlpha:Double,glowRadius:Double
    /// The wider washes of a high glow, across the top and along the bottom: how far each goes from the ground to the
    /// glow's colour (glow2 and glow3 are where they peak). 0 when there are none.
    var wash2=0.0,wash3=0.0
    /// The defaults blend their glow over the ground as Recall does (sRGB); a derived theme blends in OKLab.
    var okBlend=false
    /// The BUNNI sticker's outline, ear, inner ear, its shade (multiplied) and the letters' lower part (a custom colour).
    var stTag=ThemeMath.white,stFill=ThemeMath.white,stInner=ThemeMath.white,stShade=ThemeMath.white,stLetter=ThemeMath.white
    /// What the window's light picture is made from (BunniSpread): a change to anything else doesn't make it again.
    var spread:SpreadLook { SpreadLook(bg:bg,glow:glow,glowAlpha:glowAlpha,wash2:wash2,wash3:wash3,okBlend:okBlend) }
    mutating func stick(_ accent:ThemeRGB) { (stTag,stFill,stInner,stShade,stLetter)=ThemeMath.sticker(accent) }

    /// The derived palette for a mode, colour and glow (section 3 of the spec).
    static func derived(dark:Bool,_ c:BunniTheme.HSL,glow f:Double)->ThemePalette {
        typealias M=ThemeMath
        let (H,S,L)=(c.h,c.s,c.l),lt = !dark,dir:Double=lt ? -1 : 1,k=M.tame(H),grey=0.12+0.88*M.ramp(f,0,1/3)
        let sf=M.surfaces(dark:dark,H),surface={ (q:(Double,Double,Double)) in M.rgb(q.0,q.1*grey,q.2) }
        let bg=surface(sf.bg),card=surface(sf.card),soft2=surface(sf.soft2),line=surface(sf.line)
        let a=M.rgb(H,S,L),gh=M.okHue(M.rgb(H,90,55))
        // The whole spread (the top glow and the two washes) runs along one line in OKLab, from the ground to the glow's
        // colour: one hue, lightness and chroma moving together, so no part of it passes through brown or olive.
        // One light from the top (1.6.7.4): above 33% it only grows wider and a little stronger, and from 50% a soft band
        // joins it across the very top; nothing along the bottom.
        let up=M.ramp(f,1/3,1)
        let glowColour=M.lch(lt ? 0.76 : 0.7,0.17,gh),glowAlpha=f < 0.005 ? 0 : (lt ? 0.21 : 0.13)*min(1,f*3)+(lt ? 0.06 : 0.04)*up
        let wash2=f < 0.005 ? 0 : (lt ? 0.14 : 0.07)*M.ramp(f,0.5,1),wash3=0.0
        let along={ (t:Double) in t > 0 ? M.okMix(bg,glowColour,t) : bg },bg2=along(glowAlpha),glow2=along(wash2),glow3=along(wash3)
        let r=M.ramp(f,0.4,1),ss=min(S,70)*k*(0.2+1.25*min(f,1/3)+0.2*up)
        // Soft fills (What's different, Undo): Light a pale tint; Dark the accent seen through the card, in OKLab.
        let soft=lt ? M.rgb(H,ss,92-3*r) : M.okMix(card,a,0.13+0.05*r),soft3=lt ? M.rgb(H+8*r,ss,92-5*r) : M.okMix(card,a,0.17+0.06*r)
        let glows=[bg,bg2,glow2,glow3],all=glows+[card,soft,soft3,soft2]
        let text=M.tune(H,(lt ? 35 : 30)*grey,lt ? 17 : 93,all,7,dir)
        let muted=M.tune(H,lt ? 12 : 10,lt ? 44 : 66,glows+[card,soft2],4.6,dir)
        let ink=M.tune(H,S,L,[bg,card,soft,soft3,soft2],4.6,dir)
        let off=M.tune(H,10,lt ? 82 : 32,[card],3.05,dir)
        let edge=M.tune(H,12,lt ? 80 : 34,[card,soft2,bg],3.05,dir)
        // Buttons: a white label if it reads; else the fill a little deeper; else a dark label.
        var fl=L,on=M.white
        if M.con(a,M.white) < 4.55 {
            var x=0.0,y=L
            for _ in 0..<12 { let q=(x+y)/2;if M.con(M.rgb(H,S,q),M.white) >= 4.55 { x=q } else { y=q } }
            if L-x <= 9 { fl=x } else { on=M.con(a,M.inkDark) >= 4.55 ? M.inkDark : ThemeRGB(0,0,0) }
        }
        let fill=M.rgb(H,S,fl)
        // The hero gradient: the same colour leaning a few degrees warmer; flat up to 33%, as the defaults are.
        let g=up,h2=H+10*g,s2=min(100,S+6*g),shape={ (c:ThemeRGB) in M.minCon(c,[card,bg]) >= 3.05 }
        let fill2=g > 0 ? M.seek(h2,s2,min(fl+9*g,74),{ M.con($0,on) >= 4.55 && shape($0) },fill) : fill
        var accent2=g > 0 ? M.seek(h2,s2,L,shape,a) : a
        var thumb=M.minCon(M.white,[a,accent2]) >= 3 ? M.white : M.inkDark
        if M.minCon(thumb,[a,accent2]) < 3 { accent2=a;thumb=M.con(a,M.white) >= 3 ? M.white : M.inkDark }
        let danger=M.tune(358,lt ? 72 : 90,lt ? 52 : 68,glows+[card],4.6,dir)
        var p=ThemePalette(bg:bg,bg2:bg2,glow2:glow2,glow3:glow3,card:card,soft2:soft2,line:line,accent:a,accent2:accent2,fill:fill,fill2:fill2,on:on,
                           ink:ink,thumb:thumb,off:off,edge:edge,text:text,muted:muted,danger:danger,soft:soft,soft3:soft3,
                           glow:glowColour,glowAlpha:glowAlpha,glowRadius:240*(1+0.45*up),wash2:wash2,wash3:wash3,okBlend:true)
        p.stick(a)
        return p
    }
    /// A default's colours at another glow (section 0 of the 1.6.7.4 spec): above its own glow only the light grows
    /// (wider, a little stronger, a soft band across the top from 50%); below it the surfaces fade towards grey at the same
    /// luminance, as a derived theme's do. At exactly the default's glow it is the literal palette.
    static func family(app:ThemePalette,preset:BunniTheme.Preset,dark:Bool,glow f:Double)->ThemePalette {
        typealias M=ThemeMath
        let f0=preset.glow,lt = !dark,up=M.ramp(f,f0,1),down=f < f0 ? f/f0 : 1
        var p=app
        if down < 1 {
            let keep=0.12+0.88*down
            for k:WritableKeyPath<ThemePalette,ThemeRGB> in [\.bg,\.card,\.soft2,\.line,\.text,\.muted,\.soft,\.soft3,\.off,\.edge] {
                p[keyPath:k]=M.rehue(p[keyPath:k],hue:M.hsl(p[keyPath:k]).h,strength:keep)
            }
        }
        p.glowAlpha=app.glowAlpha*down+(lt ? 0.06 : 0.04)*up
        p.glowRadius=240*(1+0.45*up)
        p.wash2=(lt ? 0.14 : 0.07)*M.ramp(f,max(0.5,f0),1)
        p.wash3=0
        p.bg2=M.mix(p.bg,p.glow,p.glowAlpha);p.glow2=M.mix(p.bg,p.glow,p.wash2);p.glow3=p.bg
        return p
    }
    /// The two defaults as the mockup's table has them (the app draws them from its literal colours, BunniLook.swift).
    enum Soft { case hex(UInt32), tint(UInt32,Double) }
    static func app(bg:UInt32,card:UInt32,accent:UInt32,on:UInt32,ink:UInt32,text:UInt32,muted:UInt32,glow:UInt32,glowAlpha:Double,soft:Soft,
                    soft2:(UInt32,Double),off:UInt32,edge:(UInt32,Double),line:(UInt32,Double),danger:UInt32)->ThemePalette {
        typealias M=ThemeMath
        let b=M.hex3(bg),c=M.hex3(card),a=M.hex3(accent)
        let s:ThemeRGB={ switch soft { case .hex(let v): M.hex3(v); case .tint(let v,let t): M.mix(c,M.hex3(v),t) } }()
        var p=ThemePalette(bg:b,bg2:M.mix(b,M.hex3(glow),glowAlpha),glow2:b,glow3:b,card:c,soft2:M.mix(c,M.hex3(soft2.0),soft2.1),line:M.mix(c,M.hex3(line.0),line.1),
                           accent:a,accent2:a,fill:a,fill2:a,on:M.hex3(on),ink:M.hex3(ink),thumb:M.white,off:M.hex3(off),edge:M.mix(c,M.hex3(edge.0),edge.1),
                           text:M.hex3(text),muted:M.hex3(muted),danger:M.hex3(danger),soft:s,soft3:s,glow:M.hex3(glow),glowAlpha:glowAlpha,glowRadius:240)
        p.stick(a)
        return p
    }
}

/// The colour field's plane and the two limits for one hue: `top(S)`, the palest lightness Light can read, and
/// `bottom(S)`, the deepest Dark can read (section 2). Its points are the field's, in points.
struct ThemePlane {
    typealias M=ThemeMath
    enum Reach { case light,dark,both,any }
    static let pad=22.0
    var width=394.0,height=221.625
    private(set) var hue = -1.0
    private(set) var top=[Double](repeating:M.lMax,count:M.samples+1),bottom=[Double](repeating:M.lMin,count:M.samples+1)
    /// The outlines in the field (from S 18 to 100), for drawing and for the nearest point.
    private(set) var xs:[Double]=[],tops:[Double]=[],bottoms:[Double]=[]

    mutating func curves(_ h:Double) {
        if h == hue && !xs.isEmpty { return }
        hue=h
        let sl=M.surfaces(dark:false,h),sd=M.surfaces(dark:true,h)
        func lu(_ c:(Double,Double,Double),_ g:Double)->Double { M.lum(M.rgb(c.0,c.1*g,c.2)) }
        // Surfaces fade towards grey at no glow, so the hardest case of tinted and grey.
        let yl=(min(lu(sl.card,1),lu(sl.bg,1),lu(sl.card,0.12),lu(sl.bg,0.12))+0.05)/M.need-0.05
        let yd=M.need*(max(lu(sd.card,1),lu(sd.bg,1),lu(sd.card,0.12),lu(sd.bg,0.12))+0.05)-0.05
        for i in 0...M.samples {
            let s=Double(i)/Double(M.samples)*100
            var a=0.0,b=100.0,c=0.0,d=100.0
            for _ in 0..<15 {
                let m=(a+b)/2;if M.lum(M.rgb(h,s,m)) <= yl { a=m } else { b=m }
                let n=(c+d)/2;if M.lum(M.rgb(h,s,n)) >= yd { d=n } else { c=n }
            }
            var t=min(M.lMax,a),u=max(M.lMin,d)
            if u > t { t=(t+u)/2;u=t }
            top[i]=t;bottom[i]=u
        }
        layout()
    }
    mutating func resize(_ w:Double,_ h:Double) {
        guard w > 2*Self.pad+10,h > 2*Self.pad+10,w != width || h != height else { return }
        width=w;height=h;layout()
    }
    private mutating func layout() {
        let i0=Int(floor(M.sMin/100*Double(M.samples)))+1,m=M.samples-i0+1
        xs=[Self.pad];tops=[y(lerp(top,M.sMin))];bottoms=[y(lerp(bottom,M.sMin))]
        for j in 1...m {
            let i=i0+j-1
            xs.append(point(Double(i)/Double(M.samples)*100,0).x);tops.append(y(top[i]));bottoms.append(y(bottom[i]))
        }
    }
    func lerp(_ arr:[Double],_ s:Double)->Double {
        let f=M.clamp(s/100*Double(M.samples),0,Double(M.samples)),i=min(M.samples-1,Int(f))
        return arr[i]+(arr[i+1]-arr[i])*(f-Double(i))
    }
    func top(_ s:Double)->Double { lerp(top,s) }
    func bottom(_ s:Double)->Double { lerp(bottom,s) }
    func span(_ s:Double,_ r:Reach)->(Double,Double) {
        (r == .light || r == .any ? M.lMin : lerp(bottom,s),r == .dark || r == .any ? M.lMax : lerp(top,s))
    }
    enum Zone: Equatable { case grey,pale,deep,dark,light,both }
    func zone(_ s:Double,_ l:Double)->Zone {
        if s < M.sMin-0.01 { return .grey }
        if l > M.lMax+0.01 { return .pale }
        if l < M.lMin-0.01 { return .deep }
        if l > lerp(top,s)+0.01 { return .dark }
        if l < lerp(bottom,s)-0.01 { return .light }
        return .both
    }
    func point(_ s:Double,_ l:Double)->CGPoint {
        CGPoint(x:Self.pad+(s-M.sMin)/(100-M.sMin)*(width-2*Self.pad),y:Self.pad+(M.lMax-l)/(M.lMax-M.lMin)*(height-2*Self.pad))
    }
    func y(_ l:Double)->Double { point(0,l).y }
    func sl(_ p:CGPoint)->(Double,Double) {
        (M.sMin+(p.x-Self.pad)/(width-2*Self.pad)*(100-M.sMin),M.lMax-(p.y-Self.pad)/(height-2*Self.pad)*(M.lMax-M.lMin))
    }
    enum Edge { case none,top,bottom,left,right }
    /// The closest point of the reachable area: the point itself, or the nearest spot on its outline.
    func nearest(_ p:CGPoint,_ r:Reach)->(point:CGPoint,distance:Double,edge:Edge) {
        let x0=Self.pad
        if p.x >= x0-1e-4 && p.x <= width-Self.pad+1e-4 {
            let (s,l)=sl(p),(a,b)=span(s,r)
            if l >= a-1e-4 && l <= b+1e-4 { return (p,0,.none) }
        }
        let pale=[Double](repeating:y(M.lMax),count:xs.count),deep=[Double](repeating:y(M.lMin),count:xs.count)
        let hy=r == .dark || r == .any ? pale : tops,ly=r == .light || r == .any ? deep : bottoms
        var best=1e18,bx=0.0,by=0.0,edge=Edge.none
        func seg(_ x1:Double,_ y1:Double,_ x2:Double,_ y2:Double,_ e:Edge) {
            let dx=x2-x1,dy=y2-y1,q=dx*dx+dy*dy
            var u=q > 0 ? ((p.x-x1)*dx+(p.y-y1)*dy)/q : 0
            u=u < 0 ? 0 : u > 1 ? 1 : u
            let X=x1+dx*u,Y=y1+dy*u,D=(p.x-X)*(p.x-X)+(p.y-Y)*(p.y-Y)
            if D < best { best=D;bx=X;by=Y;edge=e }
        }
        for j in 0..<xs.count-1 { seg(xs[j],hy[j],xs[j+1],hy[j+1],.top);seg(xs[j],ly[j],xs[j+1],ly[j+1],.bottom) }
        seg(x0,hy[0],x0,ly[0],.left);seg(width-Self.pad,hy[xs.count-1],width-Self.pad,ly[xs.count-1],.right)
        return (CGPoint(x:bx,y:by),best.squareRoot(),edge)
    }
}

/// The two colours and the link, with the rules that keep each one readable (put, lead, readable): the picker's model,
/// also how the defaults' stored state is worked out.
struct ThemeColours: Equatable {
    var light,dark:BunniTheme.HSL
    var linked=true
    subscript(_ dark:Bool)->BunniTheme.HSL {
        get { dark ? self.dark : light }
        set { if dark { self.dark=newValue } else { light=newValue } }
    }
    var split:Bool { abs(light.s-dark.s)+abs(light.l-dark.l)+abs(light.h-dark.h) > 0.05 }
    /// Sets a mode's colour, inside what it can read.
    mutating func put(_ dark:Bool,_ s:Double,_ l:Double,_ plane:ThemePlane) {
        let s=ThemeMath.clamp(s,ThemeMath.sMin,100),(a,b)=plane.span(s,dark ? .dark : .light)
        self[dark].s=s;self[dark].l=ThemeMath.clamp(l,a,b)
    }
    /// Together: the mode takes the colour if it can read it (else the other mode does), and the other takes the closest
    /// it can. Returns the mode that took it.
    @discardableResult mutating func lead(_ dark:Bool,_ s:Double,_ l:Double,_ plane:ThemePlane)->Bool {
        let s=ThemeMath.clamp(s,ThemeMath.sMin,100),l=ThemeMath.clamp(l,ThemeMath.lMin,ThemeMath.lMax)
        var m=dark
        switch plane.zone(s,l) { case .dark: m=true; case .light: m=false; default: break }
        put(m,s,l,plane);self[!m].h=self[m].h
        let n=plane.nearest(plane.point(self[m].s,self[m].l),m ? .light : .dark),(s2,l2)=plane.sl(n.point)
        put(!m,s2,l2,plane)
        return m
    }
    /// The mode out in its own zone leads, the other waits on its line.
    func leader(_ edit:Bool,_ plane:ThemePlane)->Bool {
        guard linked,split else { return edit }
        if plane.zone(dark.s,dark.l) == .dark { return true }
        if plane.zone(light.s,light.l) == .light { return false }
        return edit
    }
    static func readable(_ dark:Bool,_ c:BunniTheme.HSL,width:Double,height:Double)->Bool {
        var plane=ThemePlane(width:width,height:height);plane.curves(c.h)
        let (a,b)=plane.span(c.s,dark ? .dark : .light)
        return c.s >= ThemeMath.sMin-0.01 && c.l >= a-0.01 && c.l <= b+0.01
    }
}

/// The theme: its two colours, the link, the glow and the motion, saved in UserDefaults; and each mode's palette, which
/// every view reads (so a change redraws what uses it).
@Observable final class BunniTheme: @unchecked Sendable {
    struct HSL: Equatable,Codable { var h,s,l:Double }
    enum Preset: String { case bunni,recall
        var hex:String { self == .bunni ? "#FF5C93" : "#FF9E1A" }
        var glow:Double { self == .bunni ? 1/3 : 0.2 }
    }
    enum Motion: String,CaseIterable { case ripple,breath,sweep,off }
    static let shared=BunniTheme()

    private(set) var colours:ThemeColours
    private(set) var glow:Double
    var motion:Motion { didSet { defaults.set(motion.rawValue,forKey:Keys.motion) } }
    /// Exactly one of the defaults, colour and glow (the card's summary, the B and R rings).
    private(set) var preset:Preset?
    /// The default the app draws with its own literal colours: a default's colour at its glow or more (the glow dial
    /// changes only the light, never the colours). Everything that draws colours asks this, not `preset`.
    private(set) var look:Preset?
    private(set) var lightPalette:ThemePalette
    private(set) var darkPalette:ThemePalette
    /// When a change last landed (the "Breath" motion), and where it played from.
    private(set) var landed:Date?
    @ObservationIgnored private let defaults:UserDefaults

    enum Keys { static let light="bunni.theme.light",dark="bunni.theme.dark",linked="bunni.theme.linked",glow="bunni.theme.glow",motion="bunni.theme.motion" }
    init(defaults:UserDefaults = .standard) {
        self.defaults=defaults
        let start=Self.defaultColours(.bunni)
        func hsl(_ key:String)->HSL? {
            guard let a=defaults.array(forKey:key) as? [Double],a.count == 3,a.allSatisfy(\.isFinite) else { return nil }
            return HSL(h:a[0],s:a[1],l:a[2])
        }
        var c=start
        if let l=hsl(Keys.light),let d=hsl(Keys.dark) { c=ThemeColours(light:l,dark:d,linked:defaults.object(forKey:Keys.linked) as? Bool ?? true) }
        let g=(defaults.object(forKey:Keys.glow) as? Double).flatMap { $0.isFinite && $0 >= 0 && $0 <= 1 ? $0 : nil } ?? 1/3
        colours=c;glow=g
        motion=Motion(rawValue:defaults.string(forKey:Keys.motion) ?? "") ?? .breath
        preset=Self.exact(c,g);look=Self.look(c,g)
        lightPalette=Self.palette(dark:false,c,g);darkPalette=Self.palette(dark:true,c,g)
    }
    /// A default's stored state: Together, Dark the app's accent, Light the closest colour it can read, its glow.
    static func defaultColours(_ preset:Preset)->ThemeColours {
        let c=ThemeMath.hsl(ThemeMath.parse(preset.hex)!)
        var colours=ThemeColours(light:c,dark:c)
        var plane=ThemePlane();plane.curves(c.h)
        colours.lead(true,c.s,c.l,plane)
        return colours
    }
    static func exact(_ c:ThemeColours,_ glow:Double)->Preset? {
        guard c.linked else { return nil }
        let d=ThemeMath.hex(c.dark)
        return [Preset.bunni,.recall].first { $0.hex == d && abs(glow-$0.glow) < 0.005 }
    }
    /// The default whose colours are in use, whatever the glow (Together, Dark's colour the default's).
    static func family(_ c:ThemeColours)->Preset? {
        guard c.linked else { return nil }
        let d=ThemeMath.hex(c.dark)
        return [Preset.bunni,.recall].first { $0.hex == d }
    }
    static func look(_ c:ThemeColours,_ glow:Double)->Preset? { family(c).flatMap { glow >= $0.glow-0.005 ? $0 : nil } }
    static let apps:[Preset:(light:ThemePalette,dark:ThemePalette)]=[
        .recall:(ThemePalette.app(bg:0xF9F7F4,card:0xFFFFFF,accent:0xFF9E1A,on:0x26211A,ink:0xA35700,text:0x262626,muted:0x808080,glow:0xFF9E1A,glowAlpha:0.13,soft:.tint(0xFF9E1A,0.09),
                                  soft2:(0x808080,0.12),off:0xD9D9DB,edge:(0x000000,0.2),line:(0x000000,0.05),danger:0xD92E29),
                 ThemePalette.app(bg:0x17181B,card:0x242529,accent:0xFF9E1A,on:0x26211A,ink:0xFF9E1A,text:0xE4E4E5,muted:0x98989D,glow:0xFF9E1A,glowAlpha:0.10,soft:.tint(0xFF9E1A,0.09),
                                  soft2:(0x808080,0.16),off:0x4A4B50,edge:(0xFFFFFF,0.24),line:(0xFFFFFF,0.05),danger:0xFF6961)),
        .bunni:(ThemePalette.app(bg:0xFFF0F6,card:0xFFFAFD,accent:0xFF5C93,on:0x26211A,ink:0xC2185B,text:0x4B1D38,muted:0x97607E,glow:0xFF78AF,glowAlpha:0.22,soft:.hex(0xFFE0EC),
                                 soft2:(0xFF5C93,0.09),off:0xE3CBD6,edge:(0xFF5C93,0.3),line:(0xD6508C,0.14),danger:0xD92E29),
                ThemePalette.app(bg:0x1B1120,card:0x2A1A2F,accent:0xFF5C93,on:0x26211A,ink:0xFF8FB8,text:0xFFEEF5,muted:0xCDA6BB,glow:0xFF5C93,glowAlpha:0.13,soft:.hex(0x47213A),
                                 soft2:(0xFF5C93,0.09),off:0x57405A,edge:(0xFF5C93,0.3),line:(0xFF96C3,0.13),danger:0xFF6961)),
    ]
    static func palette(dark:Bool,_ c:ThemeColours,_ glow:Double)->ThemePalette {
        if let preset=exact(c,glow),let app=apps[preset] { return dark ? app.dark : app.light }
        if let preset=family(c),let app=apps[preset] { return ThemePalette.family(app:dark ? app.dark : app.light,preset:preset,dark:dark,glow:glow) }
        return ThemePalette.derived(dark:dark,c[dark],glow:glow)
    }
    func palette(_ scheme:ColorScheme)->ThemePalette { scheme == .dark ? darkPalette : lightPalette }

    /// A change while it's being made: every view follows, nothing is saved yet.
    func preview(_ c:ThemeColours,glow g:Double) { BunniPerf.time("preview") { change(c,glow:g) } }
    private func change(_ c:ThemeColours,glow g:Double) {
        let g=ThemeMath.clamp(g,0,1)
        guard c != colours || g != glow else { return }
        colours=c;glow=g
        let p=Self.exact(c,g),k=Self.look(c,g)
        if p != preset { preset=p }
        let bar=(look,lightPalette.bg,lightPalette.card,darkPalette.bg,darkPalette.card),accents=(lightPalette.accent,darkPalette.accent,look)
        if k != look { look=k }
        let l=Self.palette(dark:false,c,g),d=Self.palette(dark:true,c,g)
        if l != lightPalette { lightPalette=l }
        if d != darkPalette { darkPalette=d }
        if accents != (l.accent,d.accent,k) { Bunni.forgetThemed() }
        // The title bar only when what it shows changed (setting it redraws the window's frame).
        if bar != (k,l.bg,l.card,d.bg,d.card) { Bunni.refreshTitleBar() }
    }
    /// The change landed (a gesture ended): saved, and the motion plays once.
    func commit(motion play:Bool=true) {
        defaults.set([colours.light.h,colours.light.s,colours.light.l],forKey:Keys.light)
        defaults.set([colours.dark.h,colours.dark.s,colours.dark.l],forKey:Keys.dark)
        defaults.set(colours.linked,forKey:Keys.linked)
        defaults.set(glow,forKey:Keys.glow)
        if play && motion != .off,landed.map({ Date().timeIntervalSince($0) >= 0.42 }) ?? true { landed=Date() }
    }
    /// The collapsed card's summary.
    var summary:String {
        if preset == .bunni { return L("Bunni default") }
        if preset == .recall { return L("Recall default") }
        return colours.split ? L("Light + Dark") : L("One colour")
    }
}
