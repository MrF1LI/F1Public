"""Build bundled permission reference from decoded AOSP XML files.
Usage: python3 build_permission_catalog.py AndroidManifest.xml strings.xml output.json
Source: frameworks/base, android-16.0.0_r1, core/res/{AndroidManifest.xml,res/values/strings.xml}.
Inputs downloaded via Gitiles ?format=TEXT must first be base64 decoded.
"""
import json, sys, xml.etree.ElementTree as ET
ns = '{http://schemas.android.com/apk/res/android}'
manifest, strings, output = sys.argv[1:]
resources = {n.attrib.get('name'): ' '.join(''.join(n.itertext()).split()).replace("\\'", "'").strip('"') for n in ET.parse(strings).getroot() if n.tag == 'string'}
def resolve(value):
    return resources.get(value.removeprefix('@string/'), '') if value.startswith('@string/') else value
catalog = {}
for n in ET.parse(manifest).getroot().findall('permission'):
    name = n.attrib[ns+'name']
    protection = n.attrib.get(ns+'protectionLevel', 'normal')
    catalog[name] = dict(permission=name, status=protection.split('|')[0], protectionLevel=protection,
        info=resolve(n.attrib.get(ns+'label', '')) or name.rsplit('.',1)[-1].replace('_', ' ').lower(),
        description=resolve(n.attrib.get(ns+'description', '')) or 'Android platform permission; no description is published in the bundled reference.')
with open(output, 'w') as f: json.dump(catalog, f, indent=2, ensure_ascii=False); f.write('\n')
print(f'Bundled {len(catalog)} Android platform permission definitions')
