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
    if '.' in path:
        obj, member = path.split('.', 1)
        return push(obj) + act(0x1C) + push(member) + act(0x4E)
    return push(path) + act(0x1C)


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


# edittext_variable_initial_text as a SWF 6 movie, where an HTML paragraph's text ends in a
# newline and an undefined variable concatenates as an empty string.
CASES = [  # variable, html, initial text (None: the tag has no initial text)
    ('a', True, '<p align="left"></p>'),
    ('b', True, '<p align="left">abc</p>'),
    ('c', True, ''),
    ('d', True, None),
    ('e', False, 'abc'),
    ('f', False, ''),
    ('g', False, '<b>x</b>'),
    ('h', True, 'abc'),
    ('i', True, '<b>x</b>'),
    ('j', True, '<p>q</p>'),  # the variable exists before the field
    ('k', False, 'q'),  # the variable exists before the field
]
tags = do_action(set_var('j', 'pre') + set_var('k', 5))
for n, (v, html, text) in enumerate(CASES):
    tags += edit_text(10 + n, v, text, html) + place(1 + n, 10 + n, 'tf_' + v)
code = b''.join(report(v, v, 'tf_' + v) for v, _, _ in CASES)
code += set_member('tf_b', 'variable', 'z1') + report('z1', 'z1', 'tf_b')
code += set_member('tf_e', 'text', 'changed') + set_member('tf_e', 'variable', 'z2') + report('z2', 'z2', 'tf_e')
code += set_member('tf_c', 'variable', 'z3') + report('z3', 'z3', 'tf_c')
code += set_member('tf_d', 'variable', 'z4') + report('z4', 'z4', 'tf_d')
code += call_method('_root', 'createTextField', 'ct', 50, 0, 0, 100, 20)
code += set_member('ct', 'text', 'hi') + set_member('ct', 'variable', 'z5') + report('z5', 'z5', 'ct')
code += act(0x07)
tags += do_action(code) + SHOW_FRAME
open("test.swf", "wb").write(swf(6, 1, tags))
