"""Render eval/REPORT_stars.md and overlays from lockon-eval results.
Overlay legend: green circle = reference star (astrometry.net WCS projection; solid if the independent extractor saw it),
yellow dot = our detections (brightest 60), cyan square = our matched star (ID verified against reference),
red square = our match contradicted by the reference, magenta = match with no reference star nearby (unknown).
usage: report_stars.py [EVAL_DIR]
"""
import json, sys, os, glob
from PIL import Image, ImageDraw

E = sys.argv[1] if len(sys.argv) > 1 else os.path.expanduser('~/lockon/eval')
os.makedirs(f'{E}/overlays', exist_ok=True)

def overlay(o, suffix=''):
    im = Image.open(f"{E}/frames/{o['id']}.pgm").convert('RGB')
    if (im.width, im.height) != (o['w'], o['h']):
        return None
    d = ImageDraw.Draw(im)
    for x, y, m, seen in o['ref_stars']:
        r = 9
        d.ellipse([x - r, y - r, x + r, y + r], outline=(0, 255, 0) if seen else (0, 120, 0), width=2 if seen else 1)
    for b in o['blobs'][:60]:
        x, y = b[0], b[1]
        d.ellipse([x - 2, y - 2, x + 2, y + 2], fill=(255, 220, 0))
    col = {'ok': (0, 255, 255), 'bad': (255, 0, 0), 'unk': (255, 0, 255)}
    for x, y, ra, dec, v in o['matches']:
        r = 6
        d.rectangle([x - r, y - r, x + r, y + r], outline=col[v], width=2)
    fn = f"{E}/overlays/{o['id']}{suffix}.jpg"
    im.save(fn, quality=85)
    return fn

def summarize(R):
    rows = []
    for split in ('dev', 'heldout'):
        o = [x for x in R if x['split'] == split and x.get('single_cam', True)]
        lis = [t for x in o for t in x['lis'] if t['kind'] == 'compass']
        f70 = [t for x in o for t in x['lis'] if t['kind'] == 'wrong_fov70']
        c = lambda L, v: sum(1 for t in L if t['result'] == v)
        elig = [t for x in o if x['detect']['found'] >= 8 for t in x['lis'] if t['kind'] == 'compass']
        bm = [[0, 0] for _ in range(4)]
        for x in o:
            for k, (n, f) in enumerate(x['detect']['by_mag']):
                bm[k][0] += n; bm[k][1] += f
        tr = [t for x in o for t in x['track']]
        fm = sorted(x['field']['median_px'] for x in o if x['field'])
        fc = sorted(x['field'].get('median_px_centroid') for x in o if x['field'] and x['field'].get('median_px_centroid') is not None)
        fp = sorted(x['field']['p90_px'] for x in o if x['field'])
        dms = sorted(x['detect_ms'] for x in o)
        med = lambda v: v[len(v) // 2] if v else float('nan')
        rows.append({'split': split, 'images': len(o), 'lis_n': len(lis), 'correct': c(lis, 'correct'), 'imprecise': c(lis, 'imprecise'),
                     'wrong': c(lis, 'WRONG'), 'unsolved': c(lis, 'unsolved'),
                     'elig_n': len(elig), 'elig_correct': c(elig, 'correct') + c(elig, 'imprecise'),
                     'fov70_n': len(f70), 'fov70_ok': c(f70, 'correct') + c(f70, 'imprecise'), 'fov70_wrong': c(f70, 'WRONG'),
                     'recall': bm, 'track_n': len(tr), 'track_ok': c(tr, 'correct'), 'track_ms_max': max([t['ms'] for t in tr], default=float('nan')),
                     'field_med': med(fm), 'field_med_centroid': med(fc), 'field_p90': med(fp), 'detect_ms_med': med(dms), 'detect_ms_max': dms[-1] if dms else float('nan')})
    return rows

def table(rows, title):
    L = [f'### {title}', '', '| metric | DEV | HELD-OUT |', '|---|---|---|']
    g = lambda r, k: r[k]
    def pc(a, b): return f'{a}/{b} ({100*a/b:.0f}%)' if b else 'n/a'
    d, h = rows
    L.append(f"| images | {d['images']} | {h['images']} |")
    for k, name in enumerate(['mag < 2', 'mag 2-3.5', 'mag 3.5-5', 'mag > 5']):
        L.append(f"| detect recall {name} | {pc(d['recall'][k][1], d['recall'][k][0])} | {pc(h['recall'][k][1], h['recall'][k][0])} |")
    L.append(f"| LIS correct (all trials) | {pc(d['correct'], d['lis_n'])} | {pc(h['correct'], h['lis_n'])} |")
    L.append(f"| LIS ID-correct, images with >= 8 detected ref stars | {pc(d['elig_correct'], d['elig_n'])} | {pc(h['elig_correct'], h['elig_n'])} |")
    L.append(f"| LIS imprecise (ID right, boresight > 3 px) | {d['imprecise']} | {h['imprecise']} |")
    L.append(f"| LIS WRONG | {d['wrong']} | {h['wrong']} |")
    L.append(f"| LIS unsolved | {d['unsolved']} | {h['unsolved']} |")
    L.append(f"| wrong FOV guess (70 deg) solved / WRONG | {d['fov70_ok']}/{d['fov70_n']} / {d['fov70_wrong']} | {h['fov70_ok']}/{h['fov70_n']} / {h['fov70_wrong']} |")
    L.append(f"| field residual vs ref WCS, median of image medians (px) | {d['field_med']:.2f} | {h['field_med']:.2f} |")
    L.append(f"| field residual vs detected centroids, median (px) | {d['field_med_centroid']:.2f} | {h['field_med_centroid']:.2f} |")
    L.append(f"| field residual p90, median over images (px) | {d['field_p90']:.2f} | {h['field_p90']:.2f} |")
    L.append(f"| track re-solve from 0.5 deg | {pc(d['track_ok'], d['track_n'])} | {pc(h['track_ok'], h['track_n'])} |")
    L.append(f"| track max ms | {d['track_ms_max']:.2f} | {h['track_ms_max']:.2f} |")
    L.append(f"| detect ms median / max | {d['detect_ms_med']:.1f} / {d['detect_ms_max']:.1f} | {h['detect_ms_med']:.1f} / {h['detect_ms_max']:.1f} |")
    return L

out = ['# Star pipeline on real photos', '', 'Generated by eval/report_stars.py from lockon-eval output. Reference = astrometry.net (SIP-3) on the same frame, self-validated; tetra3 cross-check where it solved.', '']
for fn in sorted(glob.glob(f'{E}/results_stars*.json')):
    R = json.load(open(fn))
    variant = R[0]['variant'] if R else ''
    out += table(summarize(R), f"variant: {variant or 'original'} ({os.path.basename(fn)})") + ['', 'Excluded (reference not explainable by one pinhole+radial camera: mosaics/composites): ' + ', '.join(x['id'] for x in R if not x.get('single_cam', True)), '']
    if not variant:
        out += ['### Per image (original)', '', '| id | split | FOV | ref seen | recall | LIS ok/imp/WRONG/uns | track | field med/p90 px |', '|---|---|---|---|---|---|---|---|']
        for o in R:
            L = [t for t in o['lis'] if t['kind'] == 'compass']
            c = lambda v: sum(1 for t in L if t['result'] == v)
            f = o['field'] or {}
            out.append(f"| {o['id']} | {o['split']} | {o['fov']:.1f} | {o['detect']['ref_stars']} | {o['detect']['found']} | {c('correct')}/{c('imprecise')}/{c('WRONG')}/{c('unsolved')} | {sum(1 for t in o['track'] if t['result']=='correct')}/{len(o['track'])} | {f.get('median_px', float('nan')):.2f}/{f.get('p90_px', float('nan')):.2f} |")
            overlay(o)
        out.append('')
open(f'{E}/REPORT_stars.md', 'w').write('\n'.join(out))
print('\n'.join(out[:60]))
