#!/usr/bin/env python3
# Writes test.swf. Run from this directory: python3 test.py
# A tiny SWF writer and AVM1 assembler for building test SWFs by hand.
import struct


def bits(vals, nb):
    s = ''.join(format(v & ((1 << nb) - 1), '0%db' % nb) for v in vals)
    s = format(nb, '05b') + s
    s += '0' * (-len(s) % 8)
    return bytes(int(s[i:i + 8], 2) for i in range(0, len(s), 8))


def tag(code, body):
    return struct.pack('<HI', (code << 6) | 63, len(body)) + body


SHOW_FRAME = struct.pack('<H', 1 << 6)
END = b'\0\0'


def swf(version, frames, tags):
    body = bits([0, 11000, 0, 8000], 15) + struct.pack('<HH', 30 << 8, frames)
    tags = tag(9, b'\x33\x33\x33') + tags + END
    return b'FWS' + bytes([version]) + struct.pack('<I', 8 + len(body) + len(tags)) + body + tags


def edit_text(cid, variable, text, html):
    """DefineEditText with no font; `text` None leaves out the initial text."""
    flags1 = 0x80 if text is not None else 0
    flags2 = 0x02 if html else 0
    body = struct.pack('<H', cid) + bits([0, 2000, 0, 380], 15) + bytes([flags1, flags2])
    body += variable.encode() + b'\0'
    if text is not None:
        body += text.encode() + b'\0'
    return tag(37, body)


def empty_sprite(cid):
    return tag(39, struct.pack('<HH', cid, 1) + SHOW_FRAME + END)


def place(depth, cid, name=None):
    if name is None:
        return tag(26, bytes([0x02]) + struct.pack('<HH', depth, cid))
    return tag(26, bytes([0x22]) + struct.pack('<HH', depth, cid) + name.encode() + b'\0')


def remove(depth):
    return tag(28, struct.pack('<H', depth))


# AVM1 actions.
def act(op, data=b''):
    return bytes([op]) + (struct.pack('<H', len(data)) + data if op >= 0x80 else b'')


def push(*vals):
    data = b''
    for v in vals:
        if v is None:
            data += b'\x03'
        elif isinstance(v, bool):
            data += b'\x05' + bytes([v])
        elif isinstance(v, int):
            data += b'\x07' + struct.pack('<i', v)
        else:
            data += b'\x00' + v.encode() + b'\0'
    return act(0x96, data)


def value(path):
    """Pushes a variable, or a member when written `obj.member`."""
    names = path.split('.')
    out = push(names[0]) + act(0x1C)
    for member in names[1:]:
        out += push(member) + act(0x4E)
    return out


def concat(*parts):
    """Pushes the concatenation of parts: 'str:...' is a literal, 'typeof:x' the type of x,
    anything else a variable or member."""
    out = b''
    for i, p in enumerate(parts):
        if p.startswith('str:'):
            out += push(p[4:])
        elif p.startswith('typeof:'):
            out += value(p[7:]) + act(0x44)
        else:
            out += value(p)
        if i:
            out += act(0x47)
    return out


def trace(*parts):
    return concat(*parts) + act(0x26)


def report(label, var, field=None):
    """trace("label typeof(var) [var] text [field.text]")"""
    parts = ['str:%s ' % label, 'typeof:' + var, 'str: [', var, 'str:]']
    if field:
        parts += ['str: text [', field + '.text', 'str:]']
    return trace(*parts)


def set_var(name, v):
    return push(name, v) + act(0x1D)


def set_member(obj, member, v):
    return push(obj) + act(0x1C) + push(member, v) + act(0x4F)


def delete(name):
    return push(name) + act(0x3B) + act(0x17)


def goto_and_stop(frame):
    return act(0x81, struct.pack('<H', frame - 1)) + act(0x07)


def call_method(obj, method, *args):
    out = b''
    for a in reversed(args):
        out += push(a)
    return out + push(len(args)) + push(obj) + act(0x1C) + push(method) + act(0x52) + act(0x17)


def if_var(name, body):
    """if (name) { body }"""
    return value(name) + act(0x12) + act(0x9D, struct.pack('<h', len(body))) + body


def do_action(code):
    return tag(12, code + b'\0')


def function(body):
    """Pushes an anonymous function with no parameters."""
    return act(0x9B, b'\0' + struct.pack('<HH', 0, len(body))) + body


def add_property(obj, name, getter, setter):
    """obj.addProperty(name, getter, setter), each accessor written as function code."""
    return function(setter) + function(getter) + push(name, 3, obj) + act(0x1C) + push('addProperty') + act(0x52) + act(0x17)


def on_next_frame(body):
    """Runs body once, from _root.onEnterFrame on the next frame."""
    once = push('_root') + act(0x1C) + push('onEnterFrame') + act(0x3A) + act(0x17)
    return push('_root') + act(0x1C) + push('onEnterFrame') + function(once + body) + act(0x4F)


# Bound text fields and gotos. A forward goto from frame 1 to frame 5 skips frames 2 to 4,
# whose fields Flash still binds, even those removed before frame 5. Binding a field to a
# property with a getter calls the getter. On the next frame, frame 5 deletes or changes the
# variables and rewinds to frame 4; the fields the rewind keeps are not bound again.
tags = b''
for n, v in enumerate('pqrs'):
    tags += edit_text(10 + n, v, '<p>%s</p>' % v.upper(), True)
tags += edit_text(14, 'g', 'G', False)
getter = trace('str:get g') + push('from getter') + act(0x3E)
setter = trace('str:set g')
code = add_property('_root', 'g', getter, setter)
tags += do_action(code + trace('str:frame 1') + goto_and_stop(5)) + SHOW_FRAME
# frame 2: p, q and the getter field placed
tags += place(1, 10) + place(2, 11, 'tf_q') + place(4, 14) + SHOW_FRAME
# frame 3: p and the getter field removed; r placed
tags += remove(1) + remove(4) + place(3, 12) + SHOW_FRAME
# frame 4: r removed; s placed at its depth
rewound = trace('str:rewound to frame 4')
rewound += b''.join(report(v, v) for v in 'pqrs')
rewound += trace('str:markers ', 'tf_q.marker', 'str: ', 'tf_s.marker')
rewound += trace('str:text [', 'tf_q.text', 'str:]')
tags += remove(3) + place(3, 13, 'tf_s') + do_action(if_var('rewind', rewound + act(0x07))) + SHOW_FRAME
# frame 5
code = trace('str:frame 5 after the goto') + b''.join(report(v, v) for v in 'pqrs')
code += set_member('tf_q', 'marker', 7) + set_member('tf_s', 'marker', 8)
later = delete('p') + set_var('q', 'zz') + delete('r') + delete('s')
later += set_var('rewind', True) + goto_and_stop(4)
code += on_next_frame(later)
tags += do_action(code) + SHOW_FRAME
open('test.swf', 'wb').write(swf(8, 5, tags))
