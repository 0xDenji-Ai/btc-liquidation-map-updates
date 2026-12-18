#!/bin/zsh
# Build locally. This command never publishes, commits or sends credentials.
set -eu
cd "${0:A:h:h:h}"
version=$(<scripts/map-updates/version.txt)
if [[ -z "${MAP_FEED_URL:-}" ]]; then
    export MAP_DOWNLOAD_BASE="${MAP_DOWNLOAD_BASE:-https://github.com/0xDenji-Ai/btc-liquidation-map-updates/releases/download/v$version}"
fi
python3 -B -c 'import sys; sys.path.insert(0,"scripts/map-updates"); import bundle; print("清算地图",bundle.VERSION,"构建号",bundle.build_number(bundle.VERSION))'
swift scripts/map-updates/keys.swift check scripts/map-updates/public-key.txt
out="${1:-"$PWD/../交付/BTC清算地图-在线更新-$version"}"
out="${out:A}"
[[ ! -e "$out" ]] || {print -u2 '版本目录已存在。请使用新版本号或选择空的新目录。';exit 2;}
mkdir -p "${out:h}"
stage=$(mktemp -d "${out:h}/.map-release.XXXXXX")
trap '/bin/rm -r "$stage"' EXIT
mkdir "$stage/public"
archive="BTCMap-$version.dmg"
scripts/package-liquidation-map-macos.zsh "$stage/public/$archive"
scripts/map-updates/sparkle.zsh "$stage/vendor"
python3 -B scripts/map-updates/appcast.py "$stage/public/$archive" "${MAP_DOWNLOAD_BASE:-}" "$stage/vendor"
(cd "$stage/public" && shasum -a 256 "$archive" appcast.xml > SHA256SUMS && shasum -c SHA256SUMS)
mv "$stage/public" "$out"
print -r -- "已生成本地发布文件 $out"
