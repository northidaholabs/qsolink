// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "echolink-mac",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "EchoLinkKit", targets: ["EchoLinkKit"]),
        .executable(name: "QSOLink", targets: ["QSOLink"]),
        .executable(name: "eltool", targets: ["eltool"]),
    ],
    targets: [
        .target(name: "EchoLinkKit"),
        .executableTarget(name: "QSOLink", dependencies: ["EchoLinkKit"]),
        .executableTarget(name: "eltool", dependencies: ["EchoLinkKit"]),
        .testTarget(name: "EchoLinkKitTests", dependencies: ["EchoLinkKit"]),
    ]
)
