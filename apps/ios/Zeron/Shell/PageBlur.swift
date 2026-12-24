import Metal
import MetalPerformanceShaders

/// Draws the page behind the sidebar or the pane: blurrier towards the edge that was pulled, its words and glass
/// dissolving into the background as they blur. Where the page is still sharp nothing is drawn, so the live one shows.
final class PageBlur {
    struct Still {
        let page: CGImage
        /// Draws the page's background and wallpaper alone, in points from the top left.
        let ground: (CGContext) -> Void
        let size: CGSize
        let glass: [CGRect]
    }

    final class Levels {
        fileprivate let textures: [MTLTexture]

        fileprivate init(_ textures: [MTLTexture]) { self.textures = textures }
    }

    struct Look {
        /// How far the finger has gone, in points.
        var pull: Float
        /// How much of the newest still shows over the one before it, or over the live page.
        var fresh: Float
        var right: Bool
        var dark: Bool
    }

    static let shared = PageBlur()
    /// Pixels a point: every pixel drawn is blurred, so the screen's own density would show nothing more.
    static let scale: CGFloat = 1.5
    private static let sigmas: [Float] = [1.2, 2.5, 5, 9, 16, 26, 40]
    private static let scales: [CGFloat] = [1.5, 1.5, 0.75, 0.5, 0.25, 0.25, 0.125]

    let device: MTLDevice
    private let queue: MTLCommandQueue
    private let dissolve: MTLRenderPipelineState
    private let veil: MTLRenderPipelineState
    private let blurs: [MPSImageGaussianBlur]
    private let work = DispatchQueue(label: "sh.zeron.page-blur", qos: .userInteractive)

    private init?() {
        guard let device = MTLCreateSystemDefaultDevice(), MPSSupportsMTLDevice(device), let queue = device.makeCommandQueue(),
              let library = try? device.makeLibrary(source: Self.source, options: nil),
              let dissolve = Self.pipeline(device, library, "dissolve", .rgba16Float), let veil = Self.pipeline(device, library, "veil", .bgra8Unorm)
        else { return nil }
        self.device = device
        self.queue = queue
        self.dissolve = dissolve
        self.veil = veil
        blurs = zip(Self.sigmas, Self.scales).map { MPSImageGaussianBlur(device: device, sigma: $0 * Float($1)) }
        blurs.forEach { $0.edgeMode = .clamp }
    }

    /// The first still takes over 100 ms while the GPU programs are built, so a tiny one goes through ahead of time.
    static func warm() {
        DispatchQueue.global(qos: .utility).async {
            let size = CGSize(width: 8, height: 8)
            guard let shared, let page = CGContext(data: nil, width: 8, height: 8, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?.makeImage() else { return }
            shared.levels(of: Still(page: page, ground: { _ in }, size: size, glass: [])) { _ in }
        }
    }

    private static func pipeline(_ device: MTLDevice, _ library: MTLLibrary, _ name: String, _ format: MTLPixelFormat) -> MTLRenderPipelineState? {
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "corner")
        descriptor.fragmentFunction = library.makeFunction(name: name)
        descriptor.colorAttachments[0].pixelFormat = format
        return try? device.makeRenderPipelineState(descriptor: descriptor)
    }

    /// Answers on the main thread, with nothing when the GPU did not take the work.
    func levels(of still: Still, done: @escaping (Levels?) -> Void) {
        work.async { [self] in
            let done = { (levels: Levels?) in DispatchQueue.main.async { done(levels) } }
            guard let page = picture(still.size, { $0.draw(still.page, in: CGRect(origin: .zero, size: still.size)) }),
                  let ground = picture(still.size, { context in
                      context.translateBy(x: 0, y: still.size.height)
                      context.scaleBy(x: 1, y: -1)
                      still.ground(context)
                  }),
                  let buffer = queue.makeCommandBuffer(), let mips = buffer.makeBlitCommandEncoder()
            else { return done(nil) }
            mips.generateMipmaps(for: page)
            mips.generateMipmaps(for: ground)
            mips.endEncoding()
            let glass = still.glass.prefix(16).map { SIMD4<Float>(Float($0.minX), Float($0.minY), Float($0.maxX), Float($0.maxY)) } + [.zero]
            var levels: [MTLTexture] = []
            for (i, (sigma, scale)) in zip(Self.sigmas, Self.scales).enumerated() {
                guard let sharp = texture(still.size, scale, [.renderTarget, .shaderRead]), let soft = texture(still.size, scale, [.shaderRead, .shaderWrite]),
                      let encoder = buffer.makeRenderCommandEncoder(descriptor: Self.pass(sharp)) else { return done(nil) }
                var keep = Keep(size: SIMD2(Float(still.size.width), Float(still.size.height)), words: exp(-pow(sigma / 14, 2)), glass: exp(-pow(sigma / 6, 2)), count: Int32(glass.count - 1))
                encoder.setRenderPipelineState(dissolve)
                encoder.setFragmentTexture(page, index: 0)
                encoder.setFragmentTexture(ground, index: 1)
                encoder.setFragmentBytes(&keep, length: MemoryLayout<Keep>.stride, index: 0)
                encoder.setFragmentBytes(glass, length: MemoryLayout<SIMD4<Float>>.stride * glass.count, index: 1)
                encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
                encoder.endEncoding()
                blurs[i].encode(commandBuffer: buffer, sourceTexture: sharp, destinationTexture: soft)
                levels.append(soft)
            }
            buffer.addCompletedHandler { done($0.status == .completed ? Levels(levels) : nil) }
            buffer.commit()
        }
    }

    func makeBuffer() -> MTLCommandBuffer? { queue.makeCommandBuffer() }

    /// Clears the target when there is no still yet.
    func draw(_ look: Look, _ levels: Levels?, over before: Levels?, into target: MTLTexture, with buffer: MTLCommandBuffer) {
        guard let encoder = buffer.makeRenderCommandEncoder(descriptor: Self.pass(target)) else { return }
        defer { encoder.endEncoding() }
        guard let levels else { return }
        var values = SIMD8<Float>(look.pull, look.fresh, look.right ? 1 : 0, look.dark ? 1 : 0, before == nil ? 1 : 0, 0, 0, 0)
        encoder.setRenderPipelineState(veil)
        encoder.setFragmentTextures(levels.textures, range: 0..<levels.textures.count)
        encoder.setFragmentTextures((before ?? levels).textures, range: levels.textures.count..<levels.textures.count * 2)
        encoder.setFragmentBytes(&values, length: MemoryLayout<SIMD8<Float>>.stride, index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
    }

    private struct Keep {
        var size: SIMD2<Float>
        var words: Float
        var glass: Float
        var count: Int32
    }

    private static func pass(_ target: MTLTexture) -> MTLRenderPassDescriptor {
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = target
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)
        pass.colorAttachments[0].storeAction = .store
        return pass
    }

    private func texture(_ size: CGSize, _ scale: CGFloat, _ usage: MTLTextureUsage) -> MTLTexture? {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: max(1, Int((size.width * scale).rounded())), height: max(1, Int((size.height * scale).rounded())), mipmapped: false)
        descriptor.usage = usage
        descriptor.storageMode = .private
        return device.makeTexture(descriptor: descriptor)
    }

    /// `draw` works in points, the y axis up.
    private func picture(_ size: CGSize, _ draw: (CGContext) -> Void) -> MTLTexture? {
        let width = Int((size.width * Self.scale).rounded()), height = Int((size.height * Self.scale).rounded())
        guard width > 0, height > 0, let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        else { return nil }
        context.scaleBy(x: CGFloat(width) / size.width, y: CGFloat(height) / size.height)
        draw(context)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: true)
        // (Its smaller sizes are drawn by the GPU.)
        descriptor.usage = [.shaderRead, .renderTarget]
        guard let bytes = context.data, let texture = device.makeTexture(descriptor: descriptor) else { return nil }
        texture.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0, withBytes: bytes, bytesPerRow: context.bytesPerRow)
        return texture
    }

    /// (A .metal file needs Xcode's separate Metal toolchain on every machine that builds the app.)
    private static let source = """
    #include <metal_stdlib>
    using namespace metal;

    constexpr sampler soft(filter::linear, mip_filter::linear, address::clamp_to_edge);

    struct Spot { float4 at [[position]]; float2 uv; };

    vertex Spot corner(uint i [[vertex_id]]) {
        float2 uv = float2((i << 1) & 2, i & 2);
        return { float4(uv * float2(2, -2) + float2(-1, 1), 0, 1), uv };
    }

    struct Keep { float2 size; float words; float glass; int count; };

    fragment float4 dissolve(Spot in [[stage_in]], texture2d<float> page [[texture(0)]], texture2d<float> ground [[texture(1)]],
                             constant Keep &keep [[buffer(0)]], constant float4 *glass [[buffer(1)]]) {
        float2 at = in.uv * keep.size;
        float kept = keep.words;
        for (int i = 0; i < keep.count; i++) if (all(at >= glass[i].xy) && all(at < glass[i].zw)) kept = keep.glass;
        return float4(mix(ground.sample(soft, in.uv).rgb, page.sample(soft, in.uv).rgb, kept), 1);
    }

    static float4 blurred(array<texture2d<float>, 7> levels, float2 uv, float sigma) {
        const float steps[8] = { 0, 1.2, 2.5, 5, 9, 16, 26, 40 };
        int k = 0;
        while (k < 6 && sigma > steps[k + 1]) k++;
        float t = saturate((sigma - steps[k]) / (steps[k + 1] - steps[k]));
        float4 under = k == 0 ? float4(0) : float4(levels[k - 1].sample(soft, uv).rgb, 1);
        return mix(under, float4(levels[k].sample(soft, uv).rgb, 1), t);
    }

    struct Look { float pull, fresh, right, dark, first, a, b, c; };

    fragment float4 veil(Spot in [[stage_in]], array<texture2d<float>, 7> levels [[texture(0)]], array<texture2d<float>, 7> before [[texture(7)]],
                         constant Look &look [[buffer(0)]]) {
        float x = look.right > 0 ? 1 - in.uv.x : in.uv.x;
        float sigma = 0.258 * look.pull * (1 - 0.65 * x);
        float4 color = blurred(levels, in.uv, sigma);
        color = look.first > 0 ? color * look.fresh : look.fresh < 1 ? mix(blurred(before, in.uv, sigma), color, look.fresh) : color;
        float shade = look.dark > 0 ? (x < 0.7 ? mix(0.5, 0.24, x / 0.7) : mix(0.24, 0.16, (x - 0.7) / 0.3)) : 0.12 * saturate(1 - x / 0.62);
        shade *= saturate(look.pull / 174) * (look.first > 0 ? look.fresh : 1);
        float3 ink = look.dark > 0 ? float3(8, 8, 10) / 255 : float3(0);
        color = float4(ink, 1) * shade + color * (1 - shade);
        // Half a step of noise: without it a blur this wide shows bands.
        color.rgb += (fract(52.9829189 * fract(dot(in.at.xy, float2(0.06711056, 0.00583715)))) - 0.5) / 255 * color.a;
        return color;
    }
    """
}
