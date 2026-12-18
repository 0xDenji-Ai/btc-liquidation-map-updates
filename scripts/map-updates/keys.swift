// Utility for the publisher only. The application only receives the public key.
// Sparkle accepts a base64-encoded 32-byte Ed25519 seed via --ed-key-file.
import CryptoKit
import Foundation
import Darwin

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}
let args = CommandLine.arguments
guard args.count == 3, ["init", "check"].contains(args[1]) else {
    fail("用法  swift keys.swift init|check <公开校验文件>")
}
let keyDir = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config/btc-liquidation-map", isDirectory: true)
let privateURL = keyDir.appendingPathComponent("sparkle-ed25519.key")
let publicURL = URL(fileURLWithPath: args[2])
let fm = FileManager.default
let initializing = args[1] == "init"
if initializing && !fm.fileExists(atPath: privateURL.path) {
    if fm.fileExists(atPath: publicURL.path) { fail("仓库已有更新公钥。请恢复匹配的私钥，不可自动更换。") }
    try fm.createDirectory(at: keyDir, withIntermediateDirectories:true, attributes:[.posixPermissions: 0o700])
    umask(0o077)
    let seed = Curve25519.Signing.PrivateKey().rawRepresentation.base64EncodedData()
    try seed.write(to:privateURL,options:.withoutOverwriting)
}
guard let attrs = try? fm.attributesOfItem(atPath:privateURL.path),
      attrs[.type] as? FileAttributeType == .typeRegular,
      (attrs[.ownerAccountID] as? NSNumber)?.uint32Value == geteuid(),
      let mode=attrs[.posixPermissions] as? NSNumber, mode.intValue & 0o077 == 0,
      let file=try? Data(contentsOf:privateURL), let seed=Data(base64Encoded:file),
      let pair=try? Curve25519.Signing.PrivateKey(rawRepresentation:seed)
else { fail("未找到发布专用私钥或文件权限不安全。请在原发布机签名。") }
let expected=pair.publicKey.rawRepresentation.base64EncodedString()
if initializing && !fm.fileExists(atPath:publicURL.path) {
    try Data((expected+"\n").utf8).write(to:publicURL, options:.withoutOverwriting)
}
guard (try? String(contentsOf:publicURL,encoding:.utf8).trimmingCharacters(in:.whitespacesAndNewlines))==expected
else {fail("发布私钥与项目更新公钥不匹配。")}
print("Ed25519 公私钥匹配")
