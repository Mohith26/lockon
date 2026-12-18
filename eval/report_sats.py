"""Render eval/REPORT_sats.md from results_sats.json (output of `eval_sats`), plus trail overlays.
usage: python report_sats.py <results_sats.json> <out_dir>"""
import json, sys, os, collections, statistics as st
res = json.load(open(sys.argv[1])); out = sys.argv[2]
imgs = res.get('images', [])
L = ['# Satellite finder: results on real sky photos', '',
     f'Backgrounds: {len(imgs)} real photos with an accepted astrometry.net reference and an agreeing Lock-On star solution.', '']
# injection
tab = collections.OrderedDict()
for im in imgs:
    for t in im.get('inject', []):
        if not t['in_radius']: continue
        k = (t['level'], t['len_px'], t['perr_max'])
        tab.setdefault(k, collections.Counter())[t['outcome']] += 1
L += ['## Injection-recovery, single frame (nearest-candidate finder)', '', '| level | streak px | pred err <= deg | n | recovered | wrong pick | detected, not picked | not detected |', '|-|-|-|-|-|-|-|-|']
for k in sorted(tab):
    c = tab[k]; n = sum(c.values())
    L.append(f'| {k[0]} | {k[1]:.0f} | {k[2]} | {n} | {100*c["recovered"]/n:.0f}% | {100*c["wrong_pick"]/n:.0f}% | {c["detected_not_picked"]} | {c["not_detected"]} |')
# null
nulls = [n for im in imgs for n in im.get('null', [])]
if nulls:
    L += ['', '## False-lock test (no satellite, prediction slides past stars / unmatched blobs)', '', '| decoy | n | lock, old 2-hit rule | lock, motion gate |', '|-|-|-|-|']
    for kind in ['random', 'near_unmatched_blob', 'near_star']:
        s = [n for n in nulls if n['kind'] == kind]
        L.append(f'| {kind} | {len(s)} | {sum(n["false_lock_ungated"] for n in s)} | {sum(n["false_lock_gated"] for n in s)} |')
    L.append(f'| all | {len(nulls)} | {sum(n["false_lock_ungated"] for n in nulls)} | {sum(n["false_lock_gated"] for n in nulls)} |')
seqs = [s for im in imgs for s in im.get('seq', [])]
if seqs:
    lk = [s for s in seqs if s['lock_t'] is not None]
    fa = sum(s['frames_after_lock'] for s in lk); tr = sum(s['tracked'] for s in lk)
    me = [s['median_err_deg'] for s in lk if s['median_err_deg'] is not None and s['median_err_deg'] == s['median_err_deg']]
    L += ['', '## True-satellite sequences (4/8/15 fps, 0.3-1.5 deg/s, constant prediction error up to 1.4 deg, fresh noise + 0.02 deg attitude jitter each frame)', '',
          f'- sequences: {len(seqs)}, locked: {len(lk)} ({100*len(lk)/len(seqs):.1f}%)',
          f'- time to lock: median {st.median([s["lock_t"] for s in lk]):.2f} s' if lk else '- no locks',
          f'- frames tracked after lock: {tr}/{fa} ({100*tr/max(fa,1):.1f}%)',
          f'- median position error while tracked: {st.median(me):.4f} deg' if me else '',
          f'- frames on the wrong blob (lock or track): {sum(s["wrong_frames"] for s in seqs)}', '', '| level | n | locked | tracked after lock | wrong frames |', '|-|-|-|-|-|']
    for lv in ['faint_p10', 'median', 'bright_p90']:
        s_ = [s for s in seqs if s.get('level') == lv]
        if not s_: continue
        l_ = [s for s in s_ if s['lock_t'] is not None]
        L.append(f'| {lv} | {len(s_)} | {len(l_)} | {sum(s["tracked"] for s in l_)}/{sum(s["frames_after_lock"] for s in l_)} | {sum(s["wrong_frames"] for s in s_)} |')
ph = res.get('photos') or []
if ph:
    L += ['', '## Real satellite-trail photos (hand-labelled, eval/labels_sats.json)', '', 'Prediction within 1 deg of the labelled trail midpoint, pixel-space camera (60 deg FOV guess), no star solution needed.', '',
          '| id | title | has star ref | trail px | detections on trail | finder hits /10 |', '|-|-|-|-|-|-|']
    for p in ph:
        for t in p['trails']:
            L.append(f'| {p["id"]} | {p["title"][5:60]} | {p["has_star_ref"]} | {t["len_px"]:.0f} | {t["detections_on_trail"]} | {t["finder_hits_of_10"]} |')
open(os.path.join(out, 'REPORT_sats.md'), 'w').write('\n'.join(L) + '\n')
print('\n'.join(L))
