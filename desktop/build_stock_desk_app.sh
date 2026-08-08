#!/bin/zsh
# STOCK DESK.app 네이티브 셸 빌드 (swiftc + iconutil — 의존성 설치 0, Pillow 는 venv 기존)
# 산출: desktop/StockDesk.app (더블클릭 실행 가능한 macOS 응용 프로그램, arm64)
# CryptoTrader 빌드 방식 참고 — 아이콘 생성까지 이 스크립트가 한 번에.
set -euo pipefail

ROOT="/Users/ljm/STOCKBOT_V3"
DESK="$ROOT/desktop"
SRC="$DESK/StockDeskShell.swift"
APP="$DESK/StockDesk.app"
OUT="$APP/Contents/MacOS/StockDesk"
RES="$APP/Contents/Resources"
PLIST="$APP/Contents/Info.plist"
PY="$ROOT/.venv/bin/python"

echo "[1/5] 아이콘 생성 (Pillow → iconset → icns)"
"$PY" "$DESK/icon_build/make_icon.py"
/usr/bin/iconutil -c icns "$DESK/icon_build/AppIcon.iconset" -o "$DESK/icon_build/AppIcon.icns"

echo "[2/5] 번들 디렉토리"
mkdir -p "$APP/Contents/MacOS" "$RES"

echo "[3/5] swiftc 컴파일 (Cocoa + WebKit, arm64)"
/usr/bin/swiftc -O -target arm64-apple-macosx12.0 \
  -framework Cocoa -framework WebKit \
  -o "$OUT" "$SRC"

echo "[4/5] 아이콘 + Info.plist"
cp -f "$DESK/icon_build/AppIcon.icns" "$RES/AppIcon.icns"
cat > "$PLIST" <<'PLIST_EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDisplayName</key><string>STOCK DESK</string>
	<key>CFBundleName</key><string>StockDesk</string>
	<key>CFBundleExecutable</key><string>StockDesk</string>
	<key>CFBundleIdentifier</key><string>local.stockbot.stockdesk</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundleIconName</key><string>AppIcon</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleVersion</key><string>1.0</string>
	<key>CFBundleShortVersionString</key><string>1.0</string>
	<key>LSArchitecturePriority</key><array><string>arm64</string></array>
	<key>LSMinimumSystemVersion</key><string>12.0</string>
	<key>LSRequiresNativeExecution</key><true/>
	<key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST_EOF

echo "[5/5] ad-hoc 서명 (로컬 실행용 — 배포 아님)"
/usr/bin/codesign --force --deep --sign - "$APP" 2>/dev/null || true

echo ""
echo "built: $APP"
echo "  bin:  $OUT ($(file -b "$OUT" | cut -d, -f1))"
echo "  icon: $RES/AppIcon.icns"
echo "실행: open '$APP'  (또는 Finder 에서 더블클릭)"
