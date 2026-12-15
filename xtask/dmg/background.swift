import AppKit

let width = 620
let height = 380

func color(_ hex: Int, alpha: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16) / 255, green: CGFloat(hex >> 8 & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: alpha)
}

func drawSky() {
    let sky = NSGradient(colors: [color(0x070c19), color(0x101d36), color(0x354f7b), color(0xb494ab)],
                         atLocations: [0, 0.52, 0.76, 0.94], colorSpace: .sRGB)!
    sky.draw(in: NSRect(x: 0, y: 0, width: width, height: height), angle: 90)

    var seed: UInt64 = 1977
    func random() -> CGFloat {
        seed = seed &* 6364136223846793005 &+ 1
        return CGFloat(seed >> 32) / CGFloat(UInt32.max)
    }

    for _ in 0..<540 {
        let x = random() * CGFloat(width)
        let y = random() * 320
        let brightness = pow(random(), 5)
        let radius = 0.32 + brightness * 0.78
        if abs(x - 310) < 150 && abs(y - 60) < 23 { continue }
        if abs(x - 310) < 68 && abs(y - 176) < 30 { continue }
        let star = NSRect(x: x - radius, y: y - radius, width: radius * 2, height: radius * 2)
        if brightness > 0.86 {
            NSGradient(starting: color(0x87beff, alpha: 0.28), ending: color(0x87beff, alpha: 0))!
                .draw(fromCenter: NSPoint(x: x, y: y), radius: 0,
                      toCenter: NSPoint(x: x, y: y), radius: 6, options: [])
        }
        color(0xd9edff, alpha: 0.28 + brightness * 0.7).setFill()
        NSBezierPath(ovalIn: star).fill()
    }
}

func ridge(_ elevations: [CGFloat], _ tint: Int) {
    let path = NSBezierPath()
    path.move(to: NSPoint(x: 0, y: height))
    for x in 0..<width {
        let position = CGFloat(x) / CGFloat(width) * CGFloat(elevations.count - 1)
        let index = Int(position)
        let slope = elevations[index + 1] - elevations[index]
        let rock = sin(CGFloat(x) * 0.32) * 1.3 + sin(CGFloat(x) * 1.73) * 0.6
        let y = elevations[index] + slope * (position - CGFloat(index)) + rock
        path.line(to: NSPoint(x: CGFloat(x), y: y))
    }
    path.line(to: NSPoint(x: width, y: height))
    path.close()
    color(tint).setFill()
    path.fill()
}

func drawGuide() {
    let title = NSAttributedString(string: "Drag Stargaze to Applications", attributes: [
        .font: NSFont.systemFont(ofSize: 19, weight: .medium),
        .foregroundColor: color(0xf1f6ff)
    ])
    title.draw(at: NSPoint(x: (CGFloat(width) - title.size().width) / 2, y: 48))

    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 274, y: 176))
    arrow.line(to: NSPoint(x: 346, y: 176))
    arrow.move(to: NSPoint(x: 332, y: 162))
    arrow.line(to: NSPoint(x: 346, y: 176))
    arrow.line(to: NSPoint(x: 332, y: 190))
    arrow.lineWidth = 3
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    color(0xc3e1ff).setStroke()
    arrow.stroke()
}

for scale in 1...2 {
    let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width * scale,
        pixelsHigh: height * scale, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
        isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let context = NSGraphicsContext(bitmapImageRep: image)!
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context.cgContext, flipped: true)
    context.cgContext.translateBy(x: 0, y: CGFloat(height * scale))
    context.cgContext.scaleBy(x: CGFloat(scale), y: -CGFloat(scale))
    drawSky()
    ridge([294, 302, 281, 312, 303, 320, 306, 324, 315, 327, 301, 314, 308, 283, 295, 270, 289], 0x223555)
    ridge([284, 312, 306, 324, 319, 327, 336, 329, 344, 326, 333, 313, 321, 314, 302, 311, 281], 0x12223e)
    ridge([302, 317, 325, 331, 337, 343, 357, 353, 361, 345, 349, 340, 335, 330, 313, 320, 307], 0x080f20)
    drawGuide()
    let suffix = scale == 1 ? "" : "@2x"
    let output = URL(fileURLWithPath: CommandLine.arguments[1] + suffix + ".png")
    try image.representation(using: .png, properties: [:])!.write(to: output)
}
