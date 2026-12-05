"""dumpdiff.py A B : per sweep, how many results differ between two math dumps (any of the formats)."""
import re, sys


def load(path):
    out = {}
    for line in open(path):
        parts = line.split('avm_trace: ')[-1].split()
        if len(parts) >= 2 and re.fullmatch(r'[0-9a-f]{32,}', parts[-1]):
            out[parts[0]] = parts[-1]
    return out


a, b = load(sys.argv[1]), load(sys.argv[2])
total = 0
for k in a:
    x, y = a[k], b.get(k, '')
    n = sum(1 for i in range(0, len(x), 16) if x[i:i + 16] != y[i:i + 16])
    total += n
    print('%-9s %d of %d differ' % (k, n, len(x) // 16))
print('total', total)
