#!/usr/bin/env python3
"""Reads the SK-18 key controller's flash through its USB bootloader (1eaf:0003). Root, standard library only.
Requests sent: VIA 0x01 (version) and 0x0B (jump to bootloader); then DFU GETSTATUS, CLRSTATUS, ABORT and UPLOAD (read).
There is deliberately no DNLOAD (write/erase) and no DETACH in this file."""
import ctypes, fcntl, glob, hashlib, os, select, struct, sys, time
OUT = sys.argv[1]; os.makedirs(OUT, exist_ok=True)

def rd(p):
    with open(p) as f: return f.read().strip()
def find(vid, pid):
    for d in glob.glob('/sys/bus/usb/devices/*/idVendor'):
        d = os.path.dirname(d)
        try:
            if rd(d+'/idVendor') == vid and rd(d+'/idProduct') == pid: return d
        except OSError: pass

def via(fd, cmd):
    os.write(fd, bytes([0, cmd]) + bytes(31))
    return os.read(fd, 64) if select.select([fd], [], [], 2)[0] else None

if '--wait' in sys.argv:   # sends nothing until the bootloader is there
    print('WAITING for the bootloader (14 minutes)', flush=True)
    num = lambda d: d and rd(d+'/devnum')
    end, last = time.time() + 840, num(find('4250', '426f'))
    while time.time() < end and not find('1eaf', '0003'):
        try: now = num(find('4250', '426f'))
        except OSError: now = None
        if now != last:
            print('the SK-18 was unplugged' if not now else 'it came back as the normal keyboard, no bootloader (still waiting)', flush=True); last = now
        time.sleep(0.05)
elif not find('1eaf', '0003'):
    node = None
    for h in glob.glob('/sys/class/hidraw/hidraw*'):
        if '00004250:0000426F' in rd(h+'/device/uevent'):
            with open(h+'/device/report_descriptor', 'rb') as f:
                if f.read(3) == b'\x06\x60\xff': node = '/dev/' + os.path.basename(h)
    if not node: sys.exit('no Raw HID interface found')
    fd = os.open(node, os.O_RDWR)
    r = via(fd, 0x01); print(node, 'VIA version reply', r[:4].hex() if r else None)
    if not r or r[0] != 1: sys.exit('unexpected answer: stopping')
    try: r = via(fd, 0x0B); print('bootloader jump reply', r[:4].hex() if r else None)
    except OSError as e: print('device left while answering:', e)
    os.close(fd)
    end = time.time() + 12
    while time.time() < end and not find('1eaf', '0003'): time.sleep(0.05)
dev = find('1eaf', '0003')
if not dev:
    print('no bootloader appeared; keyboard present:', bool(find('4250', '426f'))); sys.exit(2)
time.sleep(0.3)
print('bootloader:', *(rd(f'{dev}/{n}') for n in ('manufacturer', 'product', 'serial', 'bcdDevice') if os.path.exists(f'{dev}/{n}')), sep=' | ')
with open(dev+'/descriptors', 'rb') as f: desc = f.read()
print('descriptors', desc.hex())
fd = os.open('/dev/bus/usb/%03d/%03d' % (int(rd(dev+'/busnum')), int(rd(dev+'/devnum'))), os.O_RDWR)

def ctrl_in(rt, req, val, idx, n, tmo=3000):
    buf = ctypes.create_string_buffer(max(n, 1))
    a = bytearray(struct.pack('@BBHHHIP', rt, req, val, idx, n, tmo, ctypes.addressof(buf)))
    got = fcntl.ioctl(fd, 0xC0185500, a)   # first the transfer, then the copy of the buffer
    return buf.raw[:got]
def string(i):
    try: return ctrl_in(0x80, 6, 0x300 | i, 0x409, 255)[2:].decode('utf-16le', 'replace') if i else ''
    except OSError as e: return f'<{e}>'

alts, attrs, xfer, i = [], None, 1024, 18
while i + 1 < len(desc) and desc[i]:
    d = desc[i:i+desc[i]]
    if d[1] == 4: alts.append((d[2], d[3], string(d[8]), d[5], d[6]))
    if d[1] == 0x21: attrs, xfer = d[2], struct.unpack_from('<H', d, 5)[0]
    i += desc[i]
print('interfaces', alts, 'attributes', attrs, 'transfer size', xfer)
if attrs is None or not attrs & 2: sys.exit('the bootloader does not offer reading (upload): stopping')
iface = alts[0][0]
fcntl.ioctl(fd, 0x8004550F, struct.pack('I', iface))
status = lambda: ctrl_in(0xA1, 3, 0, iface, 6)
def idle():
    for _ in range(8):
        state = status()[4]
        if state == 2: return
        try: ctrl_in(0x21, 4 if state == 10 else 6, 0, iface, 0)   # CLRSTATUS leaves the error state, ABORT any other
        except OSError: pass
    raise OSError('not idle, state %d' % status()[4])
def read_all():
    idle(); data = b''; end = 'size limit'
    for block in range(1024):
        try: part = ctrl_in(0xA1, 2, block, iface, xfer)
        except OSError as e: end = f'request refused at block {block} ({e})'; break
        data += part
        if len(part) < xfer: end = f'short block {block} ({len(part)} bytes)'; break
    return data, end
images = {}
for alt in (2, 1):                      # 0x8002000, 0x8005000; alt 0 (RAM) cannot be read
    name = next(a[2] for a in alts if a[1] == alt)
    fcntl.ioctl(fd, 0x80085504, struct.pack('II', iface, alt))
    a, end_a = read_all(); b, end_b = read_all()
    print(f'alt {alt} [{name}]: {len(a)} bytes, end: {end_a}; second read: {len(b)} bytes, identical: {a == b}')
    if a:
        with open(f'{OUT}/gd32-alt{alt}.bin', 'wb') as f: f.write(a)
        print('  sha256', hashlib.sha256(a).hexdigest(), 'starts', a[:16].hex())
        images[alt] = a
if len(images) == 2:
    m = min(len(images[2]) - 0x3000, len(images[1]))
    print('the two areas agree where they overlap:', m > 0 and images[2][0x3000:0x3000+m] == images[1][:m], m, 'bytes')
