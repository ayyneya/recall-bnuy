import SwiftUI
import AppKit
import QuartzCore

// The theme's light over a window (the top glow and, at a high glow, the washes across the top and along the bottom),
// drawn as one picture rather than stacked gradients (owner, November 29: the spread showed steps of colour and went
// yellow, brown, orange from top to bottom):
// - every point is the ground moved some way towards the glow's colour along one line (OKLab for a derived theme, so
//   one hue throughout, lightness and chroma moving together; sRGB for the two defaults, as Recall blends);
// - each layer fades with a smooth curve that ends flat, and nothing is cut off by a frame, so there are no edges;
// - the colours are dithered, so a slow gradient doesn't break into bands.
// The picture is made again only when what it shows changes (SpreadLook, the layout, the size). While the theme is being
// changed it is drawn at a quarter of the pixels at once, and the full one is made off the main thread 120 ms after the
// last change and swapped in (1.6.7.4: rebuilding the full picture on every pointer event held the picker at 5 fps).
// Nothing in it moves.

/// BUNNI_PERF=1: how long each picture and each theme change takes, and the time between the colour field's frames,
/// to the log (for measuring the picker's speed; nothing is logged otherwise).
enum BunniPerf {
    static let on=ProcessInfo.processInfo.environment["BUNNI_PERF"] == "1"
    nonisolated(unsafe) private static var lastFrame=0.0
    static func time<T>(_ what:String,_ run:()->T)->T {
        guard on else { return run() }
        let t=CACurrentMediaTime(),r=run()
        log(what,CACurrentMediaTime()-t)
        return r
    }
    static func log(_ what:String,_ seconds:Double) { print("BUNNI_PERF",what,String(format:"%.2f",seconds*1000),"ms") }
    /// The colour field drew a frame.
    static func frame() {
        guard on else { return }
        let t=CACurrentMediaTime()
        if lastFrame > 0 && t-lastFrame < 1 { log("field-frame",t-lastFrame) }
        lastFrame=t
    }
}

/// What a window's light picture is made from: the ground, the glow's colour and how strong each layer is.
struct SpreadLook: Hashable,Sendable {
    var bg,glow:ThemeRGB
    var glowAlpha,wash2,wash3:Double
    var okBlend:Bool
}

/// Where a window's light sits, in points.
struct SpreadLayout: Hashable,Sendable {
    var centre:CGPoint
    var inner:Double,outer:Double
    /// The washes (a high glow).
    var washes=true

    /// Recall's glow: centred, 120 points down, behind the logo (every theme, 1.6.7.4).
    static func launcher(_ size:CGSize,radius:Double)->SpreadLayout {
        SpreadLayout(centre:CGPoint(x:size.width/2,y:120),inner:10,outer:radius)
    }
    /// Discord's pages: the glow round the title, half of it above the sheet.
    static func discord(_ size:CGSize,radius:Double)->SpreadLayout {
        SpreadLayout(centre:CGPoint(x:size.width/2,y:0),inner:0,outer:radius*0.95,washes:false)
    }
}

enum BunniSpreadMath {
    /// 1 at the middle to 0 at the edge, leaving it flat (no ring where a layer ends).
    @inline(__always) static func fall(_ t:Double)->Double { t >= 1 ? 0 : t <= 0 ? 1 : 1-t*t*(3-2*t) }
    /// How far towards the glow's colour a point goes (0 the ground), for a layout over a window of `size`.
    static func amount(_ p:SpreadLook,_ layout:SpreadLayout,_ size:CGSize,x:Double,y:Double)->Double {
        let w=Double(size.width),h=Double(size.height)
        let d=hypot(x-layout.centre.x,y-layout.centre.y)
        var s=p.glowAlpha*fall((d-layout.inner)/max(1,layout.outer-layout.inner))
        if layout.washes {
            if p.wash2 > 0 { s+=p.wash2*fall(hypot((x-w/2)/(1.8*w),y/(0.576*h))) }
            if p.wash3 > 0 { s+=p.wash3*fall(hypot((x-w/2)/(1.584*w),(y-h)/(0.374*h))) }
        }
        return min(1,s)
    }
    /// The colour at an amount, unrounded 0 to 255.
    static func colour(_ p:SpreadLook,_ s:Double)->ThemeRGB {
        s <= 0 ? p.bg : p.okBlend ? ThemeMath.okMix(p.bg,p.glow,s) : ThemeMath.mix(p.bg,p.glow,s)
    }
    /// The picture, `scale` pixels a point: rows in bands on every core, the distances' parts worked out once a row and
    /// once a column, a layer skipped when it is off. The same pixels as `amount` gives, dithered.
    static func image(_ p:SpreadLook,_ layout:SpreadLayout,_ size:CGSize,scale:Double)->CGImage? {
        let W=max(1,Int((size.width*scale).rounded())),H=max(1,Int((size.height*scale).rounded()))
        // The colours along the line, 1024 steps up to the most any point reaches.
        let w2=layout.washes && p.wash2 > 0,w3=layout.washes && p.wash3 > 0
        let top=min(1,p.glowAlpha+(w2 ? p.wash2 : 0)+(w3 ? p.wash3 : 0)),steps=1024
        var lut=[Float](repeating:0,count:(steps+1)*3)
        for i in 0...steps {
            let c=colour(p,top*Double(i)/Double(steps))
            lut[i*3]=Float(c.x);lut[i*3+1]=Float(c.y);lut[i*3+2]=Float(c.z)
        }
        let w=Double(size.width),h=Double(size.height),cx=Double(layout.centre.x),cy=Double(layout.centre.y)
        let inner=layout.inner,span=max(1,layout.outer-layout.inner),scaleTop=top > 0 ? Double(steps)/top : 0
        var dx=[Double](repeating:0,count:W),ax=[Double](repeating:0,count:W),bx=[Double](repeating:0,count:W)
        for i in 0..<W {
            let x=(Double(i)+0.5)/scale
            dx[i]=(x-cx)*(x-cx);ax[i]=((x-w/2)/(1.8*w))*((x-w/2)/(1.8*w));bx[i]=((x-w/2)/(1.584*w))*((x-w/2)/(1.584*w))
        }
        let count=W*H*4,out=UnsafeMutablePointer<UInt8>.allocate(capacity:count)
        let bands=min(H,ProcessInfo.processInfo.activeProcessorCount*4),per=(H+bands-1)/bands
        let (ga,wa,wb)=(p.glowAlpha,p.wash2,p.wash3)
        lut.withUnsafeBufferPointer { lut in
            dx.withUnsafeBufferPointer { dx in ax.withUnsafeBufferPointer { ax in bx.withUnsafeBufferPointer { bx in
                DispatchQueue.concurrentPerform(iterations:bands) { band in
                    for j in min(H,band*per)..<min(H,(band+1)*per) {
                        let y=(Double(j)+0.5)/scale,dy=(y-cy)*(y-cy),ay=(y/(0.576*h))*(y/(0.576*h)),by=((y-h)/(0.374*h))*((y-h)/(0.374*h))
                        for i in 0..<W {
                            var s=ga*fall(((dx[i]+dy).squareRoot()-inner)/span)
                            if w2 { s+=wa*fall((ax[i]+ay).squareRoot()) }
                            if w3 { s+=wb*fall((bx[i]+by).squareRoot()) }
                            let f=Float(min(1,s)*scaleTop)
                            let k=min(steps-1,Int(f)),u=f-Float(k)
                            // Triangular dither, one step either way, the same for a pixel every time.
                            var hash=UInt32(truncatingIfNeeded:i &* 73856093 ^ j &* 19349663)
                            hash ^= hash >> 13;hash &*= 0x5bd1e995;hash ^= hash >> 15
                            let n=Float(hash & 0xFFFF)/65535+Float(hash >> 16)/65535-1
                            let o=(j*W+i)*4
                            for ch in 0..<3 {
                                let v=lut[k*3+ch]+(lut[(k+1)*3+ch]-lut[k*3+ch])*u+n
                                out[o+ch]=UInt8(max(0,min(255,v.rounded())))
                            }
                            out[o+3]=255
                        }
                    }
                }
            } } }
        }
        guard let provider=CGDataProvider(dataInfo:nil,data:out,size:count,releaseData:{ _,data,_ in UnsafeMutableRawPointer(mutating:data).deallocate() }) else {
            out.deallocate();return nil
        }
        return CGImage(width:W,height:H,bitsPerComponent:8,bitsPerPixel:32,bytesPerRow:W*4,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                       bitmapInfo:CGBitmapInfo(rawValue:CGImageAlphaInfo.noneSkipLast.rawValue),provider:provider,decode:nil,shouldInterpolate:false,intent:.defaultIntent)
    }
}

/// One picture's inputs.
struct SpreadKey: Hashable,Sendable { let look:SpreadLook,layout:SpreadLayout,size:CGSize,scale:Double }

/// The full pictures made lately (every window's, both modes), so reopening a sheet or Undo shows one at once.
@MainActor final class SpreadStore {
    static let shared=SpreadStore()
    private var made:[(key:SpreadKey,image:CGImage)]=[]
    /// About 48 MB of pictures.
    private let limit=48_000_000
    subscript(_ key:SpreadKey)->CGImage? {
        get {
            guard let i=made.firstIndex(where:{ $0.key == key }) else { return nil }
            let hit=made.remove(at:i);made.append(hit);return hit.image
        }
        set {
            made.removeAll { $0.key == key }
            guard let newValue else { return }
            made.append((key,newValue))
            while made.count > 1,made.reduce(0,{ $0+$1.image.bytesPerRow*$1.image.height }) > limit { made.removeFirst() }
        }
    }
}

/// The ground and its light for one window, from the theme.
struct BunniSpread: View {
    var layout:(CGSize,ThemePalette)->SpreadLayout
    @Environment(\.colorScheme) private var scheme
    @Environment(\.displayScale) private var displayScale
    @State private var cache=Cache()
    /// The full picture made in the background for the key it was made for.
    @State private var full:(key:SpreadKey,image:CGImage)?
    var body:some View {
        GeometryReader { box in
            let p=BunniTheme.shared.palette(scheme),scale=min(2,displayScale)
            let key=SpreadKey(look:p.spread,layout:layout(box.size,p),size:box.size,scale:scale)
            Group {
                if let image=full?.key == key ? full?.image : cache.first(key) {
                    Image(decorative:image,scale:scale).resizable().interpolation(.none)
                } else if let quick=cache.quick(key) {
                    // A quarter of the pixels, smoothed: the light has no detail a pixel would show, only the dither.
                    Image(decorative:quick,scale:Cache.quickScale).resizable().interpolation(.high)
                }
            }
            .frame(width:box.size.width,height:box.size.height)
            .task(id:key) {
                guard box.size.width > 1,box.size.height > 1 else { return }
                if let hit=SpreadStore.shared[key] { if full?.key != key { full=(key,hit) };return }
                // So a drag never builds a full picture: only 120 ms after the last change.
                try? await Task.sleep(for:.milliseconds(120))
                guard !Task.isCancelled else { return }
                let made=await Task.detached(priority:.userInitiated) {
                    BunniPerf.time("spread-full-\(Int(key.size.width))x\(Int(key.size.height))@\(key.scale)") { BunniSpreadMath.image(key.look,key.layout,key.size,scale:key.scale) }
                }.value
                guard !Task.isCancelled,let made else { return }
                SpreadStore.shared[key]=made;full=(key,made)
            }
        }
    }
    @MainActor private final class Cache {
        static let quickScale=0.5
        private var quickKey:SpreadKey?
        private var quickImage:CGImage?
        private var shown=false
        /// The very first picture a window shows is the full one, made at once (as before 1.6.7.4), so it never opens soft;
        /// so is one already in the store.
        func first(_ key:SpreadKey)->CGImage? {
            if let hit=SpreadStore.shared[key] { shown=true;return hit }
            guard !shown,key.size.width > 1,key.size.height > 1 else { return nil }
            shown=true
            let made=BunniPerf.time("spread-first-\(Int(key.size.width))x\(Int(key.size.height))@\(key.scale)") { BunniSpreadMath.image(key.look,key.layout,key.size,scale:key.scale) }
            if let made { SpreadStore.shared[key]=made }
            return made
        }
        func quick(_ key:SpreadKey)->CGImage? {
            guard key.size.width > 1,key.size.height > 1 else { return nil }
            if key != quickKey {
                quickKey=key
                quickImage=BunniPerf.time("spread-quick-\(Int(key.size.width))x\(Int(key.size.height))") { BunniSpreadMath.image(key.look,key.layout,key.size,scale:Self.quickScale) }
            }
            return quickImage
        }
    }
}
