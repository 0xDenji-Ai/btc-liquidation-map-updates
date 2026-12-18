"""Set the standalone version, updater identity and signing policy."""
import base64
import os
from pathlib import Path
import plistlib
import re
import sys
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent
VERSION = (ROOT / "version.txt").read_text().strip()
IDENTIFIER = "local.btc-eth.liquidation-map"

def build_number(version):
    if not re.fullmatch(r"(?:0|[1-9][0-9]{0,2})(?:\.(?:0|[1-9][0-9]?)){2}", version):
        raise ValueError("独立版版本号须为 主版本.次版本.修订号，后两段均小于 100")
    major, minor, patch = map(int, version.split("."))
    return major * 10000 + minor * 100 + patch

def https(url):
    parts = urlsplit(url)
    if (parts.scheme != "https" or not parts.hostname or parts.username is not None
            or parts.password is not None or parts.fragment or parts.query
            or any(c.isspace() for c in url)):
        raise ValueError("更新地址须为不含账号、密码、参数的 HTTPS 地址")
    return url

def configure(dest, feed):
    if feed and not urlsplit(https(feed)).path.endswith(".xml"):
        raise ValueError("请指定 appcast.xml 完整地址")
    public = (ROOT / "public-key.txt").read_text().strip()
    if len(base64.b64decode(public,validate=True)) != 32:
        raise ValueError("无效的 Ed25519 公钥")
    info = plistlib.loads(dest.read_bytes())
    info.update(CFBundleIdentifier=IDENTIFIER,CFBundleName="BTC 清算地图",
                CFBundleDisplayName="BTC 清算地图",CFBundleExecutable="btc-liquidation-map",
                CFBundleIconFile="map.icns",CFBundleDevelopmentRegion="zh_CN",
                CFBundleShortVersionString=VERSION, CFBundleVersion=str(build_number(VERSION)),
                LSMinimumSystemVersion="12.0", SUPublicEDKey=public,
                SURequireSignedFeed=True, SURequireFeedBundleIdentifier=True,
                SUVerifyUpdateBeforeExtraction=True, SUSendsSystemProfile=False,
                SUEnableAutomaticChecks=True, SUScheduledCheckInterval=21600,
                SUAutomaticallyUpdate=False, SUAllowsAutomaticUpdates=False)
    if feed:
        info["SUFeedURL"] = feed
    dest.write_bytes(plistlib.dumps(info))

if __name__ == "__main__":
    configure(Path(sys.argv[1]),os.environ.get("MAP_FEED_URL","").strip())
