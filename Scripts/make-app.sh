#!/bin/bash
# Build QSOLink and wrap it as a Mac app in ./build/QSOLink.app
set -euo pipefail
cd "$(dirname "$0")/.."
swift build -c release --product QSOLink
APP=build/QSOLink.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp Resources/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cp .build/release/QSOLink "$APP/Contents/MacOS/QSOLink"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>QSOLink</string>
    <key>CFBundleDisplayName</key><string>QSOLink</string>
    <key>CFBundleIdentifier</key><string>com.northidaholabs.qsolink</string>
    <key>CFBundleExecutable</key><string>QSOLink</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>LSMinimumSystemVersion</key><string>14.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSMicrophoneUsageDescription</key><string>QSOLink sends your voice to the station you are connected to while you hold Talk.</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$APP"
echo "Built $APP"
