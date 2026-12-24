import UIKit

/// The desktop's drawing of an account (apps/zgx/ui/ds/avatar.luau): the same id gives the same colours there and here.
final class AccountOrb: UIImageView {
    init(seed: String, size: CGFloat) {
        super.init(image: Self.drawing(seed, size))
        isAccessibilityElement = false
        NSLayoutConstraint.activate([widthAnchor.constraint(equalToConstant: size), heightAnchor.constraint(equalToConstant: size)])
    }

    required init?(coder: NSCoder) { fatalError() }

    private static let drawn = NSCache<NSString, UIImage>()

    /// Each hue's 300, 500 and 600.
    private static let wheel: [(UInt32, UInt32, UInt32)] = [
        (0xFFADA6, 0xE4605B, 0xC54744), (0xFFB58F, 0xE07434, 0xC25A14), (0xF5C283, 0xD68D0A, 0xB47501),
        (0xE6D288, 0xC6A81C, 0xA88C04), (0xBBDB95, 0x86B241, 0x6D9624), (0x9EDAA5, 0x4DAE60, 0x329248),
        (0x91DAB5, 0x27AC7A, 0x039062), (0x8ED8CB, 0x18AA99, 0x068D7E), (0x8AD5E1, 0x09A6B7, 0x058A98),
        (0x8BD0F4, 0x149DD2, 0x0482AF), (0xA3C8FE, 0x4B8FF3, 0x3375D4), (0xB5C2FF, 0x7584F4, 0x5E6AD5),
        (0xC6BBFE, 0x9579EE, 0x7C5FD0), (0xD6B4FE, 0xA971E3, 0x8F58C5), (0xEBACEE, 0xC367C9, 0xA64EAC),
        (0xFAA9CF, 0xD6629E, 0xB84984), (0xFFABB5, 0xE25E76, 0xC3445E),
    ]

    private static func drawing(_ seed: String, _ size: CGFloat) -> UIImage? {
        let key = "\(seed) \(size)" as NSString
        if let hit = drawn.object(forKey: key) { return hit }
        var state = seed.utf8.reduce(UInt32(2_166_136_261)) { ($0 ^ UInt32($1)) &* 16_777_619 }
        func next() -> Double {
            state = state &* 1_664_525 &+ 1_013_904_223
            return Double(state) / 4_294_967_296
        }
        func rgb(_ hex: UInt32) -> SIMD3<Double> {
            SIMD3(Double(hex >> 16 & 0xFF), Double(hex >> 8 & 0xFF), Double(hex & 0xFF)) / 255
        }
        func smooth(_ low: Double, _ high: Double, _ x: Double) -> Double {
            let t = min(1, max(0, (x - low) / (high - low)))
            return t * t * (3 - 2 * t)
        }
        let base = Int(next() * Double(wheel.count))
        let first = rgb(wheel[base].0)
        let second = rgb(wheel[(base + 1) % wheel.count].1)
        let third = rgb(wheel[(base + wheel.count - 1) % wheel.count].2)
        let (turn, scale, shiftX, shiftY) = (next() * 2 * .pi, 2.2 + next() * 2.4, next() * 2 * .pi, next() * 2 * .pi)

        let side = Int(size * 3)
        var pixels = [UInt8](repeating: 0, count: side * side * 4)
        for y in 0..<side {
            for x in 0..<side {
                let u = (Double(x) + 0.5) / Double(side) - 0.5
                let v = (Double(y) + 0.5) / Double(side) - 0.5
                // The circle is in the picture: a clipped view shows its corners while cards cross-fade.
                let inside = min(1, max(0, (0.5 - (u * u + v * v).squareRoot()) * Double(side) + 0.5))
                let rx = cos(turn) * u - sin(turn) * v
                let ry = sin(turn) * u + cos(turn) * v
                let t1 = 0.5 + 0.5 * sin(rx * scale + shiftX + 1.6 * sin(ry * scale * 1.3 + shiftY))
                let t2 = 0.5 + 0.5 * sin(ry * scale * 0.9 - shiftY + 1.3 * sin(rx * scale * 1.1 + shiftX))
                var color = first + (second - first) * smooth(0.15, 0.85, t1)
                color += (third - color) * (0.65 * smooth(0.3, 0.95, t2))
                for channel in 0..<3 { pixels[(y * side + x) * 4 + channel] = UInt8(min(1, max(0, color[channel])) * inside * 255) }
                pixels[(y * side + x) * 4 + 3] = UInt8(inside * 255)
            }
        }
        guard let data = CGDataProvider(data: Data(pixels) as CFData),
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let cg = CGImage(width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4, space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: data, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return nil }
        let image = UIImage(cgImage: cg, scale: 3, orientation: .up)
        drawn.setObject(image, forKey: key)
        return image
    }
}
