"""Re-create the real-photo corpus from Wikimedia Commons (reproducible; raw/ and frames/ are local, gitignored).
Runs the fixed query list in fixed order -> raw/commons_candidates.json (id = index), downloads 1600 px
renditions to raw/NNN.jpg and writes frames/NNN.pgm. If ref/NNN.json exists, checks the frame size matches it."""
import json, os, io, time, urllib.request, urllib.parse
from PIL import Image
ROOT = os.path.dirname(os.path.abspath(__file__))
UA = {'User-Agent': 'LockOnEval/0.1 (mohithgajjela@gmail.com) research test corpus'}
queries = {
 'stars': ["Orion constellation night sky photograph","Big Dipper Ursa Major photograph night sky","Cassiopeia constellation photograph","Summer Triangle Vega Deneb Altair photograph","Scorpius constellation photograph","Southern Cross Crux photograph night","Pleiades Hyades Taurus wide field photograph","Cygnus Milky Way wide field","Leo constellation photograph","Gemini constellation photograph","Sagittarius Milky Way wide field camera","Canis Major Sirius photograph constellation","Perseus constellation photograph","Bootes Arcturus photograph","Auriga Capella constellation photograph","night sky smartphone photo stars"],
 'sats': ["International Space Station trail night sky","ISS pass long exposure","Starlink satellite train night sky","satellite trail stars photograph","Iridium flare photograph","Tiangong space station trail","Starlink satellites over"],
}
os.makedirs(f'{ROOT}/raw', exist_ok=True); os.makedirs(f'{ROOT}/frames', exist_ok=True)
out, seen = [], set()
pinned = f'{ROOT}/commons_candidates.json'  # committed list: ids are stable
if os.path.exists(pinned): out = json.load(open(pinned)); queries = {}
for kind, qs in queries.items():
    for q in qs:
        u = 'https://commons.wikimedia.org/w/api.php?' + urllib.parse.urlencode({'action':'query','format':'json','generator':'search','gsrnamespace':6,'gsrsearch':q,'gsrlimit':12,'prop':'imageinfo','iiprop':'url|size|mime|extmetadata','iiurlwidth':1600})
        d = json.load(urllib.request.urlopen(urllib.request.Request(u, headers=UA)))
        for p in (d.get('query', {}).get('pages', {}) or {}).values():
            ii = p.get('imageinfo', [{}])[0]
            if ii.get('mime') not in ('image/jpeg', 'image/png') or p['title'] in seen: continue
            seen.add(p['title']); em = ii.get('extmetadata', {})
            out.append({'kind': kind, 'query': q, 'title': p['title'], 'url': ii.get('url'), 'thumb': ii.get('thumburl'), 'w': ii.get('width'), 'h': ii.get('height'),
                        'license': em.get('LicenseShortName', {}).get('value', ''), 'artist': (em.get('Artist', {}).get('value', '') or '')[:80]})
json.dump(out, open(f'{ROOT}/raw/commons_candidates.json', 'w'), indent=1)
print('candidates', len(out), flush=True)
ok = bad = 0
for i, c in enumerate(out):
    fn = f'{ROOT}/raw/{i:03d}.jpg'
    if not os.path.exists(fn):
        try:
            open(fn, 'wb').write(urllib.request.urlopen(urllib.request.Request(c['thumb'] or c['url'], headers=UA), timeout=60).read()); time.sleep(0.3)
        except Exception as e:
            print(i, 'download failed', e); continue
    img = Image.open(fn).convert('L')
    if max(img.size) > 1600:
        s = 1600 / max(img.size); img = img.resize((int(img.width * s), int(img.height * s)), Image.LANCZOS)
    open(f'{ROOT}/frames/{i:03d}.pgm', 'wb').write(f'P5\n{img.width} {img.height}\n255\n'.encode() + img.tobytes())
    rp = f'{ROOT}/ref/{i:03d}.json'
    if os.path.exists(rp):
        r = json.load(open(rp))
        if (r['width'], r['height']) == img.size: ok += 1
        else: bad += 1; print(i, 'SIZE MISMATCH vs ref', img.size, (r['width'], r['height']))
print('ref size check ok', ok, 'mismatch', bad, 'DONE', flush=True)
