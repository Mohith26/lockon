"""Reference truth for one real sky photo (independent of Lock-On's own code).

Solver A: astrometry.net (the `astrometry` package, 4100-series index, SIP order 3 distortion fit)
Solver B: ESA tetra3 (wide BSC5 database), used as a cross-check only.
Star centroids come from tetra3's extractor, not from Lock-On's detector.

A reference is ACCEPTED only if it validates itself: catalog stars projected through the fitted WCS
land on extracted centroids (>= 8 stars within 3 px, median residual <= 2.0 px).

usage: ref_build.py NNN   -> writes eval/ref/NNN.json
"""
import json, math, sys, time
import numpy as np
np.math = math
from PIL import Image
import tetra3, astrometry
from astropy.wcs import WCS

import os
ROOT = os.environ.get('LOCKON_EVAL', '/Users/mohithgajjela/lockon/eval')
i = sys.argv[1]
img = Image.open(f'{ROOT}/raw/{i}.jpg').convert('L')
if max(img.size) > 1600:
    s = 1600 / max(img.size)
    img = img.resize((int(img.width * s), int(img.height * s)), Image.LANCZOS)
W, H = img.size
a = np.asarray(img)
open(f'{ROOT}/frames/{i}.pgm', 'wb').write(f'P5\n{W} {H}\n255\n'.encode() + a.tobytes())

import os as _os
_C = json.load(open(f'{ROOT}/commons_candidates.json')) if _os.path.exists(f'{ROOT}/commons_candidates.json') else []
out = {'id': i, 'title': _C[int(i)]['title'] if int(i) < len(_C) else None, 'width': W, 'height': H, 'accepted': False}
cents = tetra3.get_centroids_from_image(a, sigma=3, max_area=300, filtsize=15)
cents = np.array([[c[1], c[0]] for c in cents]) if len(cents) else np.zeros((0, 2))  # (x, y)
out['n_centroids'] = int(len(cents))

def unit(ra, dec):
    ra, dec = np.radians(ra), np.radians(dec)
    return np.array([np.cos(dec) * np.cos(ra), np.cos(dec) * np.sin(ra), np.sin(dec)])

def angdeg(a1, d1, a2, d2):
    return math.degrees(math.acos(max(-1, min(1, float(unit(a1, d1) @ unit(a2, d2))))))

# tetra3 first (fast): its answer becomes a position/scale hint for astrometry.net
t3 = tetra3.Tetra3(load_database=f'{ROOT}/tetra3_wide')
try:
    s3 = t3.solve_from_image(img, distortion=[-0.3, 0.1], solve_timeout=5000, pattern_checking_stars=12, sigma=3, max_area=300, filtsize=15)
except Exception:
    s3 = {'RA': None}
hint_pos = hint_size = None
if s3.get('RA') is not None:
    hint_pos = astrometry.PositionHint(ra_deg=float(s3['RA']), dec_deg=float(s3['Dec']), radius_deg=5.0)
    sc = float(s3['FOV']) * 3600 / W
    hint_size = astrometry.SizeHint(lower_arcsec_per_pixel=sc * 0.8, upper_arcsec_per_pixel=sc * 1.25)
solver = astrometry.Solver(astrometry.series_4100.index_files(cache_directory=f'{ROOT}/astrometry_cache', scales={12, 13, 14, 15, 16, 17, 18, 19}))
best = None
for n in (30, 50, 80):
    if len(cents) < 6:
        break
    t = time.time()
    sol = solver.solve(stars=cents[:n].tolist(),
                       size_hint=hint_size or astrometry.SizeHint(lower_arcsec_per_pixel=8, upper_arcsec_per_pixel=400),
                       position_hint=hint_pos,
                       solution_parameters=astrometry.SolutionParameters(sip_order=3, logodds_callback=lambda l: astrometry.Action.STOP))
    if sol.has_match():
        best = sol.best_match(); out['astrometry_s'] = time.time() - t; break

if best is not None:
    w = WCS(best.wcs_fields)
    cx, cy = (W - 1) / 2, (H - 1) / 2
    ra_c, dec_c = [float(v) for v in w.all_pix2world([[cx, cy]], 0)[0]]
    l = w.all_pix2world([[0, cy], [W - 1, cy], [cx, cy + 1], [cx + 1, cy]], 0)
    fov_x = angdeg(*l[0], *l[1])
    scale_c = angdeg(ra_c, dec_c, *l[3])  # deg per px at centre
    # validate: project the index stars, match to centroids
    stars = []
    for st in best.stars:
        try:
            x, y = w.all_world2pix([[st.ra_deg, st.dec_deg]], 0, quiet=True)[0]
        except Exception:
            continue
        if not (0 <= x < W and 0 <= y < H):
            continue
        d = np.hypot(cents[:, 0] - x, cents[:, 1] - y) if len(cents) else np.array([1e9])
        k = int(np.argmin(d))
        stars.append({'x': float(x), 'y': float(y), 'ra': st.ra_deg, 'dec': st.dec_deg, 'mag': float(st.metadata.get('MAG', 99)),
                      'centroid_px': float(d[k]) if d[k] < 3 else None})
    res = [s['centroid_px'] for s in stars if s['centroid_px'] is not None]
    out.update({'solver': 'astrometry.net', 'ra': ra_c, 'dec': dec_c, 'fov_x_deg': fov_x, 'scale_deg_px': scale_c,
                'logodds': float(best.logodds), 'index': best.index_path.name, 'stars': stars,
                'n_validated': len(res), 'median_resid_px': float(np.median(res)) if res else None,
                'wcs_header': {k: (v if not isinstance(v, np.generic) else v.item()) for k, v in best.wcs_fields.items()} if isinstance(best.wcs_fields, dict) else None})
    out['accepted'] = bool(len(res) >= 8 and np.median(res) <= 2.0)

# cross-check with tetra3 (independent algorithm + catalog)
if s3.get('RA') is not None:
    out['tetra3'] = {'ra': float(s3['RA']), 'dec': float(s3['Dec']), 'fov': float(s3['FOV']), 'matches': int(s3['Matches'])}
    if best is not None:
        out['tetra3']['sep_from_astrometry_deg'] = angdeg(out['ra'], out['dec'], s3['RA'], s3['Dec'])
json.dump(out, open(f'{ROOT}/ref/{i}.json', 'w'), indent=1, default=float)
print(i, 'ACCEPT' if out['accepted'] else 'reject', out.get('fov_x_deg'), out.get('n_validated'), out.get('median_resid_px'), out.get('tetra3'))
