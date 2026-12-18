"""Build the real-image evaluation corpus.
1. Download 1600-px renditions of Wikimedia Commons night-sky photos (eval/raw/commons_candidates.json).
2. Convert to 8-bit grayscale PGM (eval/frames/NNN.pgm).
3. Solve each with ESA tetra3 (independent reference solver; wide 20-90 deg BSC5 database, then default 10-30 deg)
   and store the reference pointing + matched stars in eval/manifest.json.
"""
import json, math, time, urllib.request, io, sys
import numpy as np
np.math = math
from PIL import Image
import tetra3

ROOT = '/Users/mohithgajjela/lockon/eval'
UA = {'User-Agent': 'LockOnEval/0.1 (mohithgajjela@gmail.com) research test corpus'}
cands = json.load(open(f'{ROOT}/raw/commons_candidates.json'))
wide = tetra3.Tetra3(load_database=f'{ROOT}/tetra3_wide')
narrow = tetra3.Tetra3()
manifest = []
for i, c in enumerate(cands):
    if '-ann' in c['title'] or 'annotated' in c['title'].lower():
        continue
    url = c['thumb'] or c['url']
    fn = f'{ROOT}/raw/{i:03d}.jpg'
    try:
        try:
            data = open(fn, 'rb').read()
        except FileNotFoundError:
            data = urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60).read()
            open(fn, 'wb').write(data)
            time.sleep(0.3)
        img = Image.open(io.BytesIO(data)).convert('L')
    except Exception as e:
        print(i, 'download failed', e); continue
    if max(img.size) > 1600:
        s = 1600 / max(img.size)
        img = img.resize((int(img.width * s), int(img.height * s)), Image.LANCZOS)
    w, h = img.size
    a = np.asarray(img)
    open(f'{ROOT}/frames/{i:03d}.pgm', 'wb').write(f'P5\n{w} {h}\n255\n'.encode() + a.tobytes())
    sol, which = None, None
    for name, t3 in (('wide', wide), ('narrow', narrow)):
        t0 = time.time()
        try:
            s = t3.solve_from_image(img, distortion=[-0.3, 0.1], return_matches=True, solve_timeout=8000)
        except Exception as e:
            s = {'RA': None}
        if s.get('RA') is not None:
            sol, which = s, name
            sol['t_solve'] = time.time() - t0
            break
    entry = {'id': f'{i:03d}', 'kind': c['kind'], 'title': c['title'], 'license': c['license'], 'artist': c['artist'],
             'source_url': c['url'], 'pgm': f'frames/{i:03d}.pgm', 'width': w, 'height': h, 'ref': None}
    if sol:
        ms = sol['matched_stars']; mc = sol['matched_centroids']
        entry['ref'] = {'solver': 'tetra3-' + which, 'ra': float(sol['RA']), 'dec': float(sol['Dec']), 'roll': float(sol['Roll']),
                        'fov_x_deg': float(sol['FOV']), 'distortion': float(sol.get('distortion') or 0), 'matches': int(sol['Matches']),
                        'rmse_arcsec': float(sol['RMSE']),
                        'stars': [{'x': float(m[1]), 'y': float(m[0]), 'ra': float(s_[0]), 'dec': float(s_[1]), 'mag': float(s_[2])} for m, s_ in zip(mc, ms)]}
    manifest.append(entry)
    r = entry['ref']
    print(i, c['kind'], w, h, (f"{r['solver']} FOV {r['fov_x_deg']:.1f} matches {r['matches']}" if r else 'UNSOLVED'), c['title'][:60], flush=True)
json.dump(manifest, open(f'{ROOT}/manifest.json', 'w'), indent=1)
print('solved', sum(1 for m in manifest if m['ref']), 'of', len(manifest))
