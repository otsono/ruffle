"""mathref.py DUMP [DUMP2] : for each line of a math dump (see webtest/mathdump), how many results differ
from the correctly rounded value (computed with mpmath at 300 bits) and by how many units in the last
place at most. with a second dump, also how many results differ between the two."""
import math, os, struct, sys
# needs mpmath: pip install mpmath
import mpmath
mpmath.mp.prec = 300

F = {
    'sin': mpmath.sin, 'cos': mpmath.cos, 'tan': mpmath.tan, 'asin': mpmath.asin, 'acos': mpmath.acos,
    'atan': mpmath.atan, 'atan2a': lambda x: mpmath.atan2(x, mpmath.mpf(0.37)),
    'atan2b': lambda x: mpmath.atan2(mpmath.mpf(1.3), x), 'exp': mpmath.exp, 'log': mpmath.log,
    'powa': lambda x: mpmath.power(x, mpmath.mpf(0.5)), 'powb': lambda x: mpmath.power(x, mpmath.mpf(2.7)),
    'powc': lambda x: mpmath.power(mpmath.mpf(1.01), x),
    'sinbig': mpmath.sin, 'cosbig': mpmath.cos, 'sinsmall': mpmath.sin,
}


def load(path):
    out = {}
    for line in open(path):
        parts = line.split()
        if len(parts) == 5 and parts[0] in F:
            raw = bytes.fromhex(parts[4])
            out[parts[0]] = (float(parts[1]), float(parts[2]), int(parts[3]),
                             [raw[i:i + 8] for i in range(0, len(raw), 8)])
    return out


def bits(b):
    return struct.unpack('>q', b)[0]


a = load(sys.argv[1])
b = load(sys.argv[2]) if len(sys.argv) > 2 else None
print('%-9s %8s %8s %s' % ('function', 'not c.r.', 'max ulp', 'differ from 2nd' if b else ''))
for name, (lo, hi, count, values) in a.items():
    wrong = 0
    worst = 0
    for i, got in enumerate(values):
        x = lo + (hi - lo) * i / (count - 1)
        want = struct.pack('>d', float(F[name](mpmath.mpf(x))))
        if got != want:
            wrong += 1
            worst = max(worst, abs(bits(got) - bits(want)))
    extra = ''
    if b and name in b:
        extra = sum(1 for p, q in zip(values, b[name][3]) if p != q)
    print('%-9s %8d %8d %s' % (name, wrong, worst, extra))
