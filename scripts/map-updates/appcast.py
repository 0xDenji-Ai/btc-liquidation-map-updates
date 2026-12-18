"""Generate one signed Sparkle channel from an already-packaged release."""
from pathlib import Path
from email.utils import formatdate
from urllib.parse import quote
import base64
import subprocess
import sys
import xml.etree.ElementTree as ET

from bundle import IDENTIFIER, ROOT, VERSION, build_number, https

NS = 'http://www.andymatuschak.org/xml-namespaces/sparkle'
ET.register_namespace('sparkle',NS)
def tag(name):
    return f"{{{NS}}}{name}"

def signed_feed(archive, url, signer, key, identifier, version, notes):
    run = [str(signer),'--ed-key-file',str(key)]
    signature = subprocess.check_output(run+['-p',str(archive)], text=True).strip()
    if len(base64.b64decode(signature,validate=True)) != 64:
        raise ValueError('更新签名无效')
    subprocess.run(run+['--verify',str(archive),signature], check=True)
    rss = ET.Element('rss',version='2.0')
    channel = ET.SubElement(rss,'channel')
    ET.SubElement(channel,'title').text = 'BTC 清算地图'
    ET.SubElement(channel,'language').text = 'zh-CN'
    ET.SubElement(channel,tag('bundleIdentifier')).text = identifier
    item = ET.SubElement(channel,'item')
    ET.SubElement(item,'title').text = 'BTC 清算地图 '+version
    ET.SubElement(item,'pubDate').text = formatdate(usegmt=True)
    ET.SubElement(item,tag('version')).text = str(build_number(version))
    ET.SubElement(item,tag('shortVersionString')).text = version
    ET.SubElement(item,tag('minimumSystemVersion')).text = '12.0'
    ET.SubElement(item,'description',{tag('format'):'plain-text'}).text = notes
    ET.SubElement(item,'enclosure',{'url':url, 'length':str(archive.stat().st_size),
            'type':'application/octet-stream',tag('edSignature'):signature})
    ET.indent(rss)
    feed = archive.parent/'appcast.xml'
    ET.ElementTree(rss).write(feed, encoding='UTF-8', xml_declaration=True)
    subprocess.run(run+['--disable-signing-warning',str(feed)],check=True)
    subprocess.run(run+['--verify',str(feed)],check=True)
    return feed

def main():
    archive, prefix, vendor = Path(sys.argv[1]).resolve(), sys.argv[2].strip(), Path(sys.argv[3]).resolve()
    key = Path.home()/'.config/btc-liquidation-map/sparkle-ed25519.key'
    subprocess.run(['swift',str(ROOT/'keys.swift'),'check',str(ROOT/'public-key.txt')],check=True)
    url = (https(prefix).rstrip('/')+'/' if prefix else '')+quote(archive.name)
    feed = signed_feed(archive,url,vendor/'bin/sign_update',
                       key,IDENTIFIER,VERSION,(ROOT/'notes.txt').read_text().strip())
    print('已校验更新签名与清单',feed)

if __name__=='__main__':
    main()
