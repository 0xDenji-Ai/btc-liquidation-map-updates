#!/bin/zsh
# Unpack only a release with the pinned SHA-256 from the Sparkle project.
set -eu
cd "${0:A:h:h:h}"
version=2.11.0
sha=34940e60a4f8a0b1c3bcbb8a6ecc15a0708b55d0b667e9a3bfc732df354bb89e
name="Sparkle-$version.tar.xz"
if [[ -n "${SPARKLE_ARCHIVE:-}" ]]; then
    src="${SPARKLE_ARCHIVE:A}"
else
    cache="$HOME/Library/Caches/BTCMapBuild/sparkle/$version"
    mkdir -p "$cache"
    src="$cache/$name"
    if [[ ! -f "$src" ]];then
        partial=$(mktemp "$cache/fetch.XXXXXX")
        curl --fail --show-error --silent --location --proto '=https' --proto-redir '=https' --max-time 180 --retry 2 \
          "https://github.com/sparkle-project/Sparkle/releases/download/$version/$name" -o "$partial"
        [[ "$(shasum -a 256 "$partial" | cut -d' ' -f1)" = "$sha" ]] || { print -u2 "Sparkle 下载校验失败"; exit 1; }
        mv "$partial" "$src"
    fi
fi
[[ "$(shasum -a 256 "$src" | cut -d' ' -f1)" = "$sha" ]] || { print -u2 "Sparkle 版本或校验值不符"; exit 1; }
# A caller-owned extraction directory avoids trusting a previous build or stale signing tools.
dest="${1:A}"
mkdir -p "$dest"
tar -xf "$src" -C "$dest" Sparkle.framework LICENSE bin/sign_update
codesign --verify --strict --deep --all-architectures "$dest/Sparkle.framework"
archs=$(lipo -archs "$dest/Sparkle.framework/Sparkle")
[[ "$archs" == *arm64* && "$archs" == *x86_64* ]] || exit 1
