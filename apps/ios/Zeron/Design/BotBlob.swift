import UIKit

enum BotBlob {
    // Shapes from Bots for BB (prakashchokalingam/bb-plugin-bots, MIT, (c) 2026 Prakash Chokalingam)
    private static let shapes: [String: String] = [
        "round": "M50 8 C76 7 92 25 92 50 C92 76 76 91 50 92 C24 93 8 75 8 50 C8 25 24 9 50 8Z",
        "flower": "M50 9 C61 -1 70 11 70 20 C82 15 91 24 86 36 C100 42 99 55 87 61 C92 74 82 83 70 79 C66 94 54 98 46 87 C35 98 23 91 25 79 C11 83 4 72 12 61 C0 53 3 41 15 36 C10 23 20 15 31 20 C33 8 42 3 50 9Z",
        "star": "M50 5 Q56 5 60 19 L64 30 L77 22 Q88 16 85 30 L81 42 L94 48 Q102 53 90 60 L79 65 L82 80 Q83 91 72 85 L61 78 L54 92 Q49 101 43 91 L37 78 L23 85 Q13 89 17 77 L21 65 L8 59 Q-1 53 10 47 L21 42 L16 28 Q13 17 25 23 L37 30 L42 16 Q45 5 50 5Z",
        "cloud": "M21 76 C3 75 2 50 19 44 C15 25 34 16 46 26 C56 9 80 16 81 34 C99 37 101 60 87 70 C84 81 70 83 62 79 C49 86 37 83 31 78 Z",
        "heart": "M50 87 C44 83 9 62 9 38 C9 13 36 8 50 28 C64 8 91 13 91 38 C91 62 56 83 50 87Z",
        "shield": "M50 8 Q68 17 85 18 Q89 19 89 26 L88 51 Q87 73 53 91 Q50 93 47 91 Q13 73 12 51 L11 26 Q11 19 15 18 Q32 17 50 8Z",
        "hexagon": "M34 10 Q38 8 42 8 L58 8 Q62 8 66 10 L85 22 Q90 25 90 31 L90 69 Q90 75 85 78 L66 90 Q62 92 58 92 L42 92 Q38 92 34 90 L15 78 Q10 75 10 69 L10 31 Q10 25 15 22Z",
        "sun": "M50 5 Q55 5 58 16 Q62 23 69 16 Q77 10 80 16 Q84 20 80 29 Q79 35 88 36 Q99 38 95 46 Q94 50 87 54 Q82 59 89 66 Q95 74 88 78 Q84 81 76 78 Q69 77 66 86 Q62 97 55 92 Q50 88 46 93 Q38 97 35 86 Q32 78 25 80 Q15 83 13 76 Q11 71 17 64 Q22 58 13 54 Q4 49 7 42 Q9 37 18 36 Q26 35 22 27 Q18 17 25 15 Q30 13 37 20 Q43 24 45 14 Q46 5 50 5Z",
    ]

    static func image(_ bot: BotRow, side: CGFloat) -> UIImage {
        let bounds = CGRect(x: 0, y: 0, width: side, height: side)
        return UIGraphicsImageRenderer(size: bounds.size).image { context in
            if let upload = bot.image, let comma = upload.firstIndex(of: ","),
               let data = Data(base64Encoded: String(upload[upload.index(after: comma)...])),
               let photo = UIImage(data: data) {
                UIBezierPath(ovalIn: bounds).addClip()
                photo.draw(in: bounds)
                return
            }
            context.cgContext.scaleBy(x: side / 100, y: side / 100)
            UIColor(hex: UInt32(bot.color.dropFirst(), radix: 16) ?? 0xA78BFA).setFill()
            path(shapes[bot.shape] ?? shapes["round"]!).fill()
            UIColor(hex: 0x17131F).setFill()
            for x in [40.0, 60.0] {
                UIBezierPath(ovalIn: CGRect(x: x - 4, y: 44, width: 8, height: 12)).fill()
            }
        }.withRenderingMode(.alwaysOriginal)
    }

    private static func path(_ d: String) -> UIBezierPath {
        let path = UIBezierPath()
        let tokens = d.reduce(into: "") { $0 += $1.isLetter ? " \($1) " : String($1) }.split(separator: " ")
        var i = 0
        while i < tokens.count {
            let command = tokens[i]
            let count = ["M": 2, "L": 2, "Q": 4, "C": 6][command] ?? 0
            let n = tokens[(i + 1)..<(i + 1 + count)].map { CGFloat(Double($0) ?? 0) }
            i += 1 + count
            switch command {
            case "M": path.move(to: CGPoint(x: n[0], y: n[1]))
            case "L": path.addLine(to: CGPoint(x: n[0], y: n[1]))
            case "Q": path.addQuadCurve(to: CGPoint(x: n[2], y: n[3]), controlPoint: CGPoint(x: n[0], y: n[1]))
            case "C": path.addCurve(to: CGPoint(x: n[4], y: n[5]), controlPoint1: CGPoint(x: n[0], y: n[1]), controlPoint2: CGPoint(x: n[2], y: n[3]))
            default: path.close()
            }
        }
        return path
    }
}
