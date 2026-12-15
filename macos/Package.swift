// swift-tools-version: 6.0
import PackageDescription

// The native macOS UI. CI builds it; `scripts/build-app.sh` puts the products in
// Fastab.app. See docs/migration-plan-v2.md.
let package = Package(
    name: "FastabMac",
    platforms: [.macOS(.v13)],
    products: [
        .executable(name: "FastabSettings", targets: ["FastabSettings"]),
    ],
    targets: [
        // Everything about Settings that needs no window, so it can be tested.
        .target(name: "SettingsCore"),
        .executableTarget(name: "FastabSettings", dependencies: ["SettingsCore"]),
        .testTarget(name: "SettingsCoreTests", dependencies: ["SettingsCore"]),
        .testTarget(name: "FastabSettingsTests", dependencies: ["FastabSettings"]),
    ]
)
