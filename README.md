# BTC 清算地图

独立 macOS 客户端，支持 Apple 芯片和 Intel Mac，系统要求 macOS 12 或以上。

[下载最新版](https://github.com/0xDenji-Ai/btc-liquidation-map-updates/releases/latest)

## 安装和更新

打开 DMG，将「BTC 清算地图」拖到「应用程序」，退出旧版后再打开新版本。此发行版未经 Apple Developer ID 公证。请确认下载来源，并核对发布页提供的 SHA-256 校验值。

自 1.0.2 起，应用内置固定更新地址，默认每 6 小时检查一次。可以点窗口底部的「检查更新」，或在「更新设置」更改自动检查。若曾手动配置过地址，清空后保存即可回到默认源。更新包与清单均经 Ed25519 签名，验证失败时不应安装。旧版本需手动覆盖安装一次。

网站登录由本机 WebKit 管理。使用者需自行取得对应网站的访问权限。请注意刷新时间与历史快照提示。清算图为模型估算，同期持仓量变化不能证明一笔成交的开平仓方向。

## 从源码构建

源码仅针对独立版。使用 macOS、Xcode 命令行工具、Rust stable 和 Python 3。安装两个 macOS Rust 目标后执行以下命令。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo test --locked --bin btc-liquidation-map
./scripts/package-liquidation-map-macos.zsh
```

通用包使用固定 SHA-256 的 Sparkle 2.11.0。自行分发时请使用自己的应用标识、签名密钥和更新地址。仓库只包含官方发布公钥。

## 许可证

基于 [Flowsurface](https://github.com/flowsurface-rs/flowsurface) 修改，遵循 GPL-3.0-or-later。此版本包含独立清算视图、公开成交数据、内置站点窗口和在线更新。exchange 子模块保留 MIT 许可证。更新框架及其许可见 [Sparkle](https://github.com/sparkle-project/Sparkle/releases/tag/2.11.0) 和安装包中的 Sparkle-LICENSE。
