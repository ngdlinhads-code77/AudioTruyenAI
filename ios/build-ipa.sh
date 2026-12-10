#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IOS_DIR="$ROOT_DIR/ios"
OUT_DIR="$ROOT_DIR/build/ios"

rustup target add aarch64-apple-ios

cd "$ROOT_DIR"
cargo build --release --lib --target aarch64-apple-ios

mkdir -p "$IOS_DIR/Vendor" "$OUT_DIR"
cp "$ROOT_DIR/target/aarch64-apple-ios/release/libaudio_truyen_ai.a" "$IOS_DIR/Vendor/libaudio_truyen_ai.a"

cd "$IOS_DIR"
xcodegen generate

xcodebuild \
  -project AudioTruyenAI.xcodeproj \
  -scheme AudioTruyenAI \
  -configuration Release \
  -sdk iphoneos \
  -archivePath "$OUT_DIR/AudioTruyenAI.xcarchive" \
  archive \
  CODE_SIGNING_ALLOWED=NO \
  CODE_SIGNING_REQUIRED=NO \
  CODE_SIGN_IDENTITY=""

rm -rf "$OUT_DIR/Payload"
mkdir -p "$OUT_DIR/Payload"
cp -R "$OUT_DIR/AudioTruyenAI.xcarchive/Products/Applications/AudioTruyenAI.app" "$OUT_DIR/Payload/"

cd "$OUT_DIR"
zip -qr "$OUT_DIR/AudioTruyenAI-unsigned.ipa" Payload
echo "Built: $OUT_DIR/AudioTruyenAI-unsigned.ipa"
