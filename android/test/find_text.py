"""Reads an Android screen dump on stdin; prints the middle of the first item containing the text."""
import re, sys, xml.etree.ElementTree as ET
raw = sys.stdin.read()
try:
    nodes = list(ET.fromstring(raw[raw.index("<"):]).iter("node"))
except (ValueError, ET.ParseError):
    sys.exit(1)
hits = [n for n in nodes if sys.argv[1] in n.get("text", "") or sys.argv[1] in n.get("content-desc", "")]
if not hits:
    sys.exit(1)
x0, y0, x1, y1 = map(int, re.findall(r"-?\d+", hits[-1].get("bounds")))
print((x0 + x1) // 2, (y0 + y1) // 2)
