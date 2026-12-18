#!/bin/zsh
# Build a self-contained disk image without copying local profiles or WebKit data.
set -eu
cd "${0:A:h:h}"
binary=btc-liquidation-map
name="BTC 清算地图"
version=$(<scripts/map-updates/version.txt)
export MAP_FEED_URL="${MAP_FEED_URL:-https://github.com/0xDenji-Ai/btc-liquidation-map-updates/releases/latest/download/appcast.xml}"
dest=${1:-"$PWD/../交付/BTC清算地图-$version-macOS-通用版.dmg"}
dest=${dest:A}
mkdir -p "${dest:h}" target/map-package
stage=$(mktemp -d "$PWD/target/map-package/stage.XXXXXX")
trap '/bin/rm -r "$stage"' EXIT
scripts/map-updates/sparkle.zsh "$stage/vendor"
host=$(rustc -vV | sed -n 's/^host: //p')
# Do not embed the publisher's macOS username or local source paths in
# assertion messages. Keep these flags out of the main application's cache.
export CARGO_TARGET_DIR="$PWD/target/map-package/universal"
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build/home"$'\x1f'"--remap-path-prefix=$PWD=/build/src"
typeset -a slices
for triple in aarch64-apple-darwin x86_64-apple-darwin; do
  if [[ "$triple" == "$host" ]]; then
    cargo build --locked --release --bin "$binary"
    slices+=("$CARGO_TARGET_DIR/release/$binary")
  else
    cargo build --locked --release --target "$triple" --bin "$binary"
    slices+=("$CARGO_TARGET_DIR/$triple/release/$binary")
  fi
done
image_root="$stage/image"
app="$image_root/$name.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create "${slices[@]}" -output "$app/Contents/MacOS/$binary"
chmod 755 "$app/Contents/MacOS/$binary"
cp assets/app-icon/orderflow.icns "$app/Contents/Resources/map.icns"
cp LICENSE "$app/Contents/Resources/LICENSE"
cp scripts/packaging/macos/Info.plist "$app/Contents/Info.plist"
python3 scripts/map-updates/bundle.py "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Frameworks"
ditto "$stage/vendor/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
cp "$stage/vendor/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE"
codesign --force --sign - "$app"
codesign --verify --deep --all-architectures --strict "$app"
ln -s /Applications "$image_root/Applications"
cp scripts/packaging/macos/清算地图使用说明.txt "$image_root/使用说明.txt"
hdiutil create -quiet -volname "$name" -srcfolder "$image_root" -format UDZO "$stage/package.dmg"
hdiutil verify "$stage/package.dmg" >/dev/null
mv -f "$stage/package.dmg" "$dest"
print -r -- "$dest"
