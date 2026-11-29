import SwiftUI
import AppKit

// The theme's light over a window (the top glow and, at a high glow, the washes across the top and along the bottom),
// drawn as one picture rather than stacked gradients (owner, November 29: the spread showed steps of colour and went
// yellow, brown, orange from top to bottom):
// - every point is the ground moved some way towards the glow's colour along one line (OKLab for a derived theme, so
//   one hue throughout, lightness and chroma moving together; sRGB for the two defaults, as Recall blends);
// - each layer fades with a smooth curve that ends flat, and nothing is cut off by a frame, so there are no edges;
// - the colours are dithered, so a slow gradient doesn't break into bands.
// The picture is made again only when the theme, the mode or the size changes. Nothing in it moves.

/// Where a window's light sits, in points.
struct SpreadLayout: Hashable {
    var centre:CGPoint
    var inner:Double,outer:Double
    /// The washes (derived themes at a high glow).
    var washes=true

    /// Recall's glow: centred 120 points down (the home screen's lower and a little left, behind Play).
    static func launcher(_ size:CGSize,radius:Double,home:Bool)->SpreadLayout {
        SpreadLayout(centre:CGPoint(x:size.width/2+(home ? -22 : 0),y:home ? 359 : 120),inner:10,outer:radius)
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
    static func amount(_ p:ThemePalette,_ layout:SpreadLayout,_ size:CGSize,x:Double,y:Double)->Double {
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
    static func colour(_ p:ThemePalette,_ s:Double)->ThemeRGB {
        s <= 0 ? p.bg : p.okBlend ? ThemeMath.okMix(p.bg,p.glow,s) : ThemeMath.mix(p.bg,p.glow,s)
    }
    /// The picture, `scale` pixels a point.
    static func image(_ p:ThemePalette,_ layout:SpreadLayout,_ size:CGSize,scale:Double)->CGImage? {
        let W=max(1,Int((size.width*scale).rounded())),H=max(1,Int((size.height*scale).rounded()))
        // The colours along the line, 1024 steps up to the most any point reaches.
        let top=min(1,p.glowAlpha+(layout.washes ? p.wash2+p.wash3 : 0)),steps=1024
        var lut=[Float](repeating:0,count:(steps+1)*3)
        for i in 0...steps {
            let c=colour(p,top*Double(i)/Double(steps))
            lut[i*3]=Float(c.x);lut[i*3+1]=Float(c.y);lut[i*3+2]=Float(c.z)
        }
        var pixels=[UInt8](repeating:255,count:W*H*4)
        let scaleTop=top > 0 ? Double(steps)/top : 0
        pixels.withUnsafeMutableBufferPointer { out in
            lut.withUnsafeBufferPointer { lut in
                for j in 0..<H {
                    let y=(Double(j)+0.5)/scale
                    for i in 0..<W {
                        let x=(Double(i)+0.5)/scale
                        let f=Float(amount(p,layout,size,x:x,y:y)*scaleTop)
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
                    }
                }
            }
        }
        guard let provider=CGDataProvider(data:Data(pixels) as CFData) else { return nil }
        return CGImage(width:W,height:H,bitsPerComponent:8,bitsPerPixel:32,bytesPerRow:W*4,space:CGColorSpace(name:CGColorSpace.sRGB)!,
                       bitmapInfo:CGBitmapInfo(rawValue:CGImageAlphaInfo.noneSkipLast.rawValue),provider:provider,decode:nil,shouldInterpolate:false,intent:.defaultIntent)
    }
}

/// The ground and its light for one window, from the theme.
struct BunniSpread: View {
    var layout:(CGSize,ThemePalette)->SpreadLayout
    @Environment(\.colorScheme) private var scheme
    @Environment(\.displayScale) private var displayScale
    @State private var cache=Cache()
    var body:some View {
        GeometryReader { box in
            let p=BunniTheme.shared.palette(scheme)
            if let image=cache.image(p,layout(box.size,p),box.size,scale:min(2,displayScale)) {
                Image(decorative:image,scale:min(2,displayScale)).resizable().interpolation(.none).frame(width:box.size.width,height:box.size.height)
            }
        }
    }
    private final class Cache {
        private var key:Key?
        private var made:CGImage?
        struct Key: Equatable { let palette:ThemePalette,layout:SpreadLayout,size:CGSize,scale:Double }
        func image(_ p:ThemePalette,_ layout:SpreadLayout,_ size:CGSize,scale:Double)->CGImage? {
            guard size.width > 1,size.height > 1 else { return nil }
            let k=Key(palette:p,layout:layout,size:size,scale:scale)
            if k != key { key=k;made=BunniSpreadMath.image(p,layout,size,scale:scale) }
            return made
        }
    }
}
