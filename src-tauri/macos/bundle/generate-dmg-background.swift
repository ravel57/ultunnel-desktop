#!/usr/bin/env swift
// Generates 1x (660x400) and 2x (1320x800) PNG backgrounds for the macOS DMG installer.
// Combine them into a HiDPI TIFF via:
//   tiffutil -cathidpicheck dmg-background.png dmg-background@2x.png -out dmg-background.tiff

import AppKit
import CoreGraphics
import Foundation

let logicalWidth: CGFloat = 660
let logicalHeight: CGFloat = 400

func renderBackground(scale: CGFloat, outputURL: URL) throws {
    let pixelWidth = Int(logicalWidth * scale)
    let pixelHeight = Int(logicalHeight * scale)

    guard let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: pixelWidth,
        pixelsHigh: pixelHeight,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else {
        fatalError("Failed to create bitmap representation")
    }
    rep.size = NSSize(width: logicalWidth, height: logicalHeight)

    guard let nsCtx = NSGraphicsContext(bitmapImageRep: rep) else {
        fatalError("Failed to create graphics context")
    }

    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = nsCtx
    let cg = nsCtx.cgContext
    cg.setAllowsAntialiasing(true)
    cg.setShouldAntialias(true)
    cg.setShouldSmoothFonts(true)

    let rect = CGRect(x: 0, y: 0, width: logicalWidth, height: logicalHeight)
    let colorSpace = CGColorSpaceCreateDeviceRGB()

    // 1. Clean light macOS surface gradient (ensures dark Finder icon labels stay 100% legible)
    let bgColors = [
        CGColor(srgbRed: 0.968, green: 0.973, blue: 0.992, alpha: 1.0), // #F7F8FD top
        CGColor(srgbRed: 0.922, green: 0.933, blue: 0.968, alpha: 1.0), // #EBEFF7 bottom
    ] as CFArray
    if let bgGrad = CGGradient(colorsSpace: colorSpace, colors: bgColors, locations: [0.0, 1.0]) {
        // CoreGraphics origin is bottom-left: start at top, end at bottom
        cg.drawLinearGradient(
            bgGrad,
            start: CGPoint(x: logicalWidth / 2, y: logicalHeight),
            end: CGPoint(x: logicalWidth / 2, y: 0),
            options: []
        )
    }

    // 2. Subtle ambient indigo radial glow behind the center arrow
    let iconCenterY: CGFloat = 198
    let glowColors = [
        CGColor(srgbRed: 0.353, green: 0.259, blue: 1.0, alpha: 0.11), // #5A42FF
        CGColor(srgbRed: 0.353, green: 0.259, blue: 1.0, alpha: 0.0),
    ] as CFArray
    if let glow = CGGradient(colorsSpace: colorSpace, colors: glowColors, locations: [0.0, 1.0]) {
        let center = CGPoint(x: logicalWidth / 2, y: logicalHeight - iconCenterY)
        cg.drawRadialGradient(
            glow,
            startCenter: center,
            startRadius: 8,
            endCenter: center,
            endRadius: 165,
            options: []
        )
    }

    // 3. Subtle dashed drop-zone guide enclosing the Applications icon + its label
    // Finder icon center is {485, 198} (120x120 icon: y=138..258, label: y=264..288)
    let dropZoneWidth: CGFloat = 156
    let dropZoneHeight: CGFloat = 176
    let dropZoneTopY: CGFloat = 124
    let dropZoneRect = CGRect(
        x: 485 - dropZoneWidth / 2,
        y: logicalHeight - (dropZoneTopY + dropZoneHeight),
        width: dropZoneWidth,
        height: dropZoneHeight
    )
    let dropPath = CGPath(roundedRect: dropZoneRect, cornerWidth: 28, cornerHeight: 28, transform: nil)
    cg.saveGState()
    cg.addPath(dropPath)
    cg.setFillColor(CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.45))
    cg.fillPath()
    cg.addPath(dropPath)
    cg.setStrokeColor(CGColor(srgbRed: 0.353, green: 0.259, blue: 1.0, alpha: 0.32))
    cg.setLineWidth(1.75)
    cg.setLineDash(phase: 0, lengths: [6, 5])
    cg.strokePath()
    cg.restoreGState()

    // 4. Sleek modern drag-to-Applications arrow centered between x=175 and x=485
    let arrowY = logicalHeight - iconCenterY
    let pillRect = CGRect(x: 286, y: arrowY - 26, width: 88, height: 52)
    let pillPath = CGPath(roundedRect: pillRect, cornerWidth: 26, cornerHeight: 26, transform: nil)

    // Soft pill card behind the arrow
    cg.saveGState()
    cg.setShadow(
        offset: CGSize(width: 0, height: -4),
        blur: 14,
        color: CGColor(srgbRed: 0.16, green: 0.14, blue: 0.38, alpha: 0.12)
    )
    cg.addPath(pillPath)
    cg.setFillColor(CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.92))
    cg.fillPath()
    cg.restoreGState()

    cg.saveGState()
    cg.addPath(pillPath)
    cg.setStrokeColor(CGColor(srgbRed: 0.353, green: 0.259, blue: 1.0, alpha: 0.16))
    cg.setLineWidth(1.0)
    cg.strokePath()
    cg.restoreGState()

    // Indigo gradient arrow stroke inside the pill
    let arrowPath = CGMutablePath()
    arrowPath.move(to: CGPoint(x: 308, y: arrowY))
    arrowPath.addLine(to: CGPoint(x: 350, y: arrowY))
    arrowPath.move(to: CGPoint(x: 336, y: arrowY + 12))
    arrowPath.addLine(to: CGPoint(x: 351, y: arrowY))
    arrowPath.addLine(to: CGPoint(x: 336, y: arrowY - 12))

    cg.saveGState()
    cg.addPath(arrowPath)
    cg.setLineCap(.round)
    cg.setLineJoin(.round)
    cg.setLineWidth(4.0)
    cg.replacePathWithStrokedPath()
    cg.clip()
    let arrowColors = [
        CGColor(srgbRed: 0.353, green: 0.259, blue: 1.0, alpha: 1.0), // #5A42FF
        CGColor(srgbRed: 0.486, green: 0.365, blue: 1.0, alpha: 1.0), // #7C5DFF
    ] as CFArray
    if let arrowGrad = CGGradient(colorsSpace: colorSpace, colors: arrowColors, locations: [0.0, 1.0]) {
        cg.drawLinearGradient(
            arrowGrad,
            start: CGPoint(x: 305, y: arrowY),
            end: CGPoint(x: 355, y: arrowY),
            options: []
        )
    }
    cg.restoreGState()

    // 5. Header title ("ULtunnel")
    let titleStyle = NSMutableParagraphStyle()
    titleStyle.alignment = .center
    let titleAttrs: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 22, weight: .bold),
        .foregroundColor: NSColor(srgbRed: 0.11, green: 0.12, blue: 0.18, alpha: 0.92),
        .paragraphStyle: titleStyle,
        .kern: -0.3,
    ]
    NSAttributedString(string: "ULtunnel", attributes: titleAttrs)
        .draw(in: CGRect(x: 0, y: logicalHeight - 64, width: logicalWidth, height: 32))

    // 6. Clean footer instruction
    let hintStyle = NSMutableParagraphStyle()
    hintStyle.alignment = .center
    let hintAttrs: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 12.5, weight: .medium),
        .foregroundColor: NSColor(srgbRed: 0.28, green: 0.31, blue: 0.42, alpha: 0.85),
        .paragraphStyle: hintStyle,
    ]
    NSAttributedString(
        string: "Перетащите ULtunnel в папку Applications",
        attributes: hintAttrs
    ).draw(in: CGRect(x: 0, y: 26, width: logicalWidth, height: 22))

    // Subtle top border hairline
    cg.setStrokeColor(CGColor(srgbRed: 0.1, green: 0.12, blue: 0.2, alpha: 0.05))
    cg.setLineWidth(1.0)
    cg.stroke(rect.insetBy(dx: 0.5, dy: 0.5))

    NSGraphicsContext.restoreGraphicsState()

    guard let pngData = rep.representation(using: .png, properties: [:]) else {
        fatalError("Failed to encode PNG")
    }
    try pngData.write(to: outputURL)
}

let outDir = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : ".")
try renderBackground(scale: 1.0, outputURL: outDir.appendingPathComponent("dmg-background.png"))
try renderBackground(scale: 2.0, outputURL: outDir.appendingPathComponent("dmg-background@2x.png"))
print("Generated dmg-background.png and dmg-background@2x.png in \(outDir.path)")
