#!/usr/bin/env python3
"""Fake 7z for QA: emulates the slice of `7z l -slt` / `7z x` the backend
uses, over zip / 7z / tar(.gz/.xz/.bz2) containers.

Behavior notes (mirroring real 7-Zip where it matters to the backend):
- Format is detected by signature, never by extension (disguised files,
  split volumes joined from .001 / .part1.rar onwards).
- `-p<password>` / `-p <password>`: header-encrypted 7z fails to list
  without/with wrong password (exit 2); content-encrypted archives list
  fine with `Encrypted = +` and fail extraction on missing/wrong
  password (exit 2, "Wrong password" on stderr). Real 7z would prompt
  interactively for a missing password; the fake fails instead so QA
  can never hang.
- Legacy zip entry names (no UTF-8 flag): with `-sccUTF-8` names are
  decoded from the system codepage (FAKE7Z_CODEPAGE, default cp949 --
  a Korean Windows box) and printed as UTF-8, like real 7z. Without
  `-sccUTF-8` (or with FAKE7Z_RAW_NAMES=1) the raw name bytes are
  written to stdout verbatim. Extraction accepts the name in decoded,
  mojibake, cp949 or shift_jis form.
- Env: FAKE7Z_WINDOWS=1 lists backslash paths; FAKE7Z_SLOW=1 sleeps
  30s before doing anything (cancel/kill tests).
- AES zip extraction needs pyzipper (pylibs-qa or /tmp/qa-pylibs);
  ZipCrypto works with stdlib zipfile alone.
"""
import io, os, re, sys, tarfile, zipfile

for _p in ('/home/hatch/pylibs-qa', '/tmp/qa-pylibs'):
    if os.path.isdir(_p):
        sys.path.insert(0, _p)

WIN = os.environ.get('FAKE7Z_WINDOWS') == '1'
CODEPAGE = os.environ.get('FAKE7Z_CODEPAGE', 'cp949')


class Fake7zError(Exception):
    pass


def wrong_password(detail=''):
    return Fake7zError(
        'ERROR: Data Error in encrypted file. Wrong password?' +
        (f' ({detail})' if detail else ''))


# ------------------------------------------------------------ split volumes
def join_volumes(archive):
    """Return (fileobj, total_size, volume_count). Joins .001/.002... and
    .part1.rar/.part2.rar... sequences; a non-first volume is an error,
    like real 7z."""
    m = re.match(r'^(.*)\.(\d{3})$', archive)
    if m:
        if m.group(2) != '001':
            raise Fake7zError(f'ERROR: {archive} is not the first volume')
        parts, i = [], 1
        while os.path.exists(f'{m.group(1)}.{i:03d}'):
            parts.append(f'{m.group(1)}.{i:03d}')
            i += 1
        return _concat(parts)
    m = re.match(r'^(.*)\.part(\d+)(\.[^.]+)$', archive, re.IGNORECASE)
    if m:
        if int(m.group(2)) != 1:
            raise Fake7zError(f'ERROR: {archive} is not the first volume')
        parts, i = [], 1
        while True:
            cand = f'{m.group(1)}.part{i}{m.group(3)}'
            if not os.path.exists(cand):
                break
            parts.append(cand)
            i += 1
        return _concat(parts)
    return open(archive, 'rb'), os.path.getsize(archive), 1


def _concat(parts):
    data = b''.join(open(p, 'rb').read() for p in parts)
    return io.BytesIO(data), len(data), len(parts)


def detect_type(head):
    if head[:4] in (b'PK\x03\x04', b'PK\x05\x06', b'PK\x07\x08'):
        return 'zip'
    if head[:6] == b'7z\xbc\xaf\x27\x1c':
        return '7z'
    if head[:7] == b'Rar!\x1a\x07\x00' or head[:8] == b'Rar!\x1a\x07\x01\x00':
        return 'rar'
    if head[:2] == b'\x1f\x8b':
        return 'gzip'
    if head[:6] == b'\xfd7zXZ\x00':
        return 'xz'
    if head[:3] == b'BZh':
        return 'bzip2'
    if head[257:262] == b'ustar':
        return 'tar'
    return None


# ------------------------------------------------------------------- entries
class Entry:
    def __init__(self, name, raw_name, is_dir, size, packed, encrypted, read,
                 linkname=None):
        self.name = name            # decoded display name ('/' separators)
        self.raw_name = raw_name    # original name bytes (zip) or utf-8
        self.is_dir = is_dir
        self.size = size
        self.packed = packed
        self.encrypted = encrypted
        self.read = read
        self.linkname = linkname            # callable() -> bytes (may raise)

    def match_keys(self):
        keys = {self.name}
        for codec in ('cp949', 'shift_jis', 'cp437'):
            try:
                keys.add(self.raw_name.decode(codec))
            except (UnicodeDecodeError, LookupError):
                pass
        return {k.replace('\\', '/') for k in keys}


def decode_zip_name(info):
    """(display_name, raw_bytes) for a zip entry."""
    if info.flag_bits & 0x800:
        return info.filename, info.filename.encode('utf-8')
    raw = info.filename.encode('cp437')  # zipfile decoded cp437; undo it
    try:
        return raw.decode(CODEPAGE), raw
    except (UnicodeDecodeError, LookupError):
        return info.filename, raw


def zip_entries(fobj, password):
    fobj.seek(0)
    try:
        import pyzipper
        zf = pyzipper.AESZipFile(fobj)
    except ImportError:
        zf = zipfile.ZipFile(fobj)
    if password:
        zf.setpassword(password.encode())
    entries = []
    for info in zf.infolist():
        name, raw = decode_zip_name(info)
        encrypted = bool(info.flag_bits & 0x1)
        def read(info=info):
            try:
                return zf.read(info.filename,
                               pwd=password.encode() if password else None)
            except RuntimeError as e:
                if 'password' in str(e).lower() or 'encrypted' in str(e).lower():
                    raise wrong_password(str(e))
                raise
            except Exception as e:
                if encrypted:
                    raise wrong_password(str(e))
                # Declared-size lie / CRC mismatch: real 7z still
                # writes the actual expanded bytes. Emulate by raw
                # inflating the local entry data.
                import struct as _struct
                import zlib as _zlib
                fobj.seek(info.header_offset)
                head = fobj.read(30)
                nlen, elen = _struct.unpack('<HH', head[26:30])
                fobj.seek(info.header_offset + 30 + nlen + elen)
                comp = fobj.read(info.compress_size)
                if info.compress_type == 8:
                    return _zlib.decompress(comp, -15)
                return comp
        entries.append(Entry(name, raw, info.is_dir(), info.file_size,
                             info.compress_size, encrypted, read))
    return entries


def seven_entries(fobj, password):
    import py7zr
    fobj.seek(0)
    try:
        zf = py7zr.SevenZipFile(fobj, 'r', password=password)
        infos = zf.list()
    except Exception as e:
        # Header-encrypted: PasswordRequired (no pw) or garbage-parse
        # error (wrong pw). Real 7z: "Cannot open encrypted archive".
        raise Fake7zError(
            'ERROR: Cannot open encrypted archive. Wrong password? '
            f'({type(e).__name__}: {e})')
    encrypted = zf.needs_password()
    # py7zr extracts whole-archive only; read via a temp dir on demand.
    cache = {}
    def read_all():
        if 'data' not in cache:
            import tempfile
            fobj.seek(0)
            try:
                with tempfile.TemporaryDirectory() as td:
                    with py7zr.SevenZipFile(fobj, 'r',
                                            password=password) as z2:
                        z2.extractall(td)
                    data = {}
                    for root, _dirs, files in os.walk(td):
                        for fn in files:
                            full = os.path.join(root, fn)
                            rel = os.path.relpath(full, td).replace(os.sep, '/')
                            data[rel] = open(full, 'rb').read()
                    cache['data'] = data
            except Exception as e:
                if encrypted:
                    raise wrong_password(f'{type(e).__name__}: {e}')
                raise Fake7zError(f'ERROR: {e}')
        return cache['data']
    entries = []
    for info in infos:
        def read(name=info.filename):
            data = read_all()
            if name not in data:
                raise Fake7zError(f'ERROR: No such file: {name}')
            return data[name]
        entries.append(Entry(info.filename, info.filename.encode('utf-8'),
                             info.is_directory, info.uncompressed or 0,
                             info.compressed or 0, encrypted, read))
    return entries


def tar_entries(fobj):
    fobj.seek(0)
    tf = tarfile.open(fileobj=fobj, mode='r:*')
    entries = []
    for m in tf.getmembers():
        def read(m=m):
            src = tf.extractfile(m)
            return src.read() if src else b''
        entries.append(Entry(m.name, m.name.encode('utf-8'), m.isdir(),
                             m.size, m.size, False, read,
                             linkname=m.linkname if (m.issym() or m.islnk()) else None))
    return entries


def open_archive(archive, password):
    """(type_name, physical_size, volumes, entries)"""
    if not os.path.exists(archive):
        raise Fake7zError(f'ERROR: No such file: {archive}')
    fobj, size, volumes = join_volumes(archive)
    head = fobj.read(512)
    fobj.seek(0)
    kind = detect_type(head)
    try:
        if kind == 'zip':
            return 'zip', size, volumes, zip_entries(fobj, password)
        if kind == '7z':
            return '7z', size, volumes, seven_entries(fobj, password)
        if kind == 'tar':
            return kind, size, volumes, tar_entries(fobj)
        if kind in ('gzip', 'xz', 'bzip2'):
            # Real 7z unpacks one layer at a time: a .tar.gz lists a
            # single inner .tar entry, never the images directly.
            import gzip as _gzip, lzma as _lzma, bz2 as _bz2
            raw = fobj.read()
            data = {'gzip': _gzip.decompress, 'xz': _lzma.decompress,
                    'bzip2': _bz2.decompress}[kind](raw)
            base = os.path.basename(archive)
            for suf in ('.tar.gz', '.tgz', '.tar.xz', '.txz', '.tar.bz2',
                        '.tbz2', '.gz', '.xz', '.bz2'):
                if base.lower().endswith(suf):
                    base = base[:-len(suf)] + '.tar'
                    break
            else:
                base = base + '.tar'
            entry = Entry(base, base.encode('utf-8'), False,
                          len(data), size, False, lambda data=data: data)
            return kind, size, volumes, [entry]
        if kind == 'rar':
            raise Fake7zError('ERROR: fake7z cannot decode real RAR '
                              '(no RAR decoder in QA env)')
        raise Fake7zError('ERROR: Cannot open the file as archive')
    except Fake7zError:
        raise
    except Exception as e:
        raise Fake7zError(f'ERROR: {type(e).__name__}: {e}')


# -------------------------------------------------------------------- output
def listing_bytes(archive, kind, size, volumes, entries, utf8_console):
    raw_mode = (not utf8_console) or os.environ.get('FAKE7Z_RAW_NAMES') == '1'
    out = io.BytesIO()
    def line(text=b''):
        if isinstance(text, str):
            text = text.encode('utf-8')
        out.write(text + b'\n')
    line('7-Zip (fake) [64] : Copyright (c) Igor Pavlov')
    line()
    line(f'Listing archive: {archive}')
    line()
    line('--')
    line(f'Path = {archive}')
    line(f'Type = {kind}')
    line(f'Physical Size = {size}')
    if volumes > 1:
        line(f'Volumes = {volumes}')
    line('----------')
    for e in entries:
        if raw_mode:
            name_b = e.raw_name
        else:
            name_b = e.name.encode('utf-8')
        if WIN:
            name_b = name_b.replace(b'/', b'\\')
        line(b'Path = ' + name_b)
        if kind == '7z':
            # Real 7z-format -slt has no Folder field.
            line(f"Attributes = {'D....' if e.is_dir else '....A'}")
        else:
            line(f"Folder = {'+' if e.is_dir else '-'}")
        line(f'Size = {e.size}')
        line(f'Packed Size = {e.packed}')
        line(f"Encrypted = {'+' if e.encrypted else '-'}")
        if e.linkname:
            # Real 7z -slt for tar links: unix mode + link target.
            line('Attributes = lrwxrwxrwx')
            line(f'Symbolic Link = {e.linkname}')
        line()
    return out.getvalue()


def parse_args(args):
    """-> (cmd, opts dict, archive, wanted list)"""
    if not args:
        raise Fake7zError('ERROR: no command')
    cmd, rest = args[0], args[1:]
    opts = {'password': None, 'dest': None, 'utf8_console': False}
    positional, i = [], 0
    while i < len(rest):
        a = rest[i]
        if a == '--':
            positional.extend(rest[i + 1:])
            break
        elif a.startswith('-p'):
            if a == '-p':
                # Real 7z: bare -p prompts interactively; backend stdin
                # is null, so this must fail, not consume the next arg.
                raise Fake7zError('ERROR: password prompt (bare -p)')
            opts['password'] = a[2:]
        elif a.startswith('-o'):
            if a == '-o':
                raise Fake7zError('ERROR: -o requires attached path')
            opts['dest'] = a[2:]
        elif a.startswith('-scc'):
            opts['utf8_console'] = 'UTF-8' in a.upper()
        elif a in ('-slt', '-y', '-bsp1', '-spd') or a.startswith('-scs'):
            pass  # known switches the backend uses
        elif a.startswith('-'):
            # Real 7z exits 7 on an unknown switch; being lenient here
            # hid argument-construction regressions from QA.
            raise Fake7zError(f'ERROR: unknown switch: {a}')
        else:
            positional.append(a)
        i += 1
    if not positional:
        raise Fake7zError('ERROR: no archive given')
    return cmd, opts, positional[0], positional[1:]


def main():
    if os.environ.get('FAKE7Z_SLOW'):
        import time
        time.sleep(30)
    try:
        cmd, opts, archive, wanted = parse_args(sys.argv[1:])
        kind, size, volumes, entries = open_archive(archive, opts['password'])
        if cmd == 'l' and os.environ.get('FAKE7Z_FLOOD'):
            # Hostile listing: far beyond the backend's 64MB cap.
            chunk = b'Path = flood/000000.jpg\nSize = 1\n\n' * 4096
            for _ in range(600):
                sys.stdout.buffer.write(chunk)
                sys.stdout.buffer.flush()
            return 0
        if cmd == 'l':
            sys.stdout.buffer.write(listing_bytes(
                archive, kind, size, volumes, entries, opts['utf8_console']))
            return 0
        if cmd == 'x':
            dest = opts['dest'] or '.'
            by_key = {}
            for e in entries:
                for k in e.match_keys():
                    by_key.setdefault(k, e)
            if wanted:
                selected = []
                for w in wanted:
                    e = by_key.get(w.replace('\\', '/'))
                    if e is None:
                        raise Fake7zError(f'ERROR: No such file: {w}')
                    selected.append(e)
            else:
                selected = [e for e in entries if not e.is_dir]
            # Fail before writing anything if encrypted without password,
            # like real 7z refusing at the prompt.
            if any(e.encrypted for e in selected) and not opts['password']:
                raise wrong_password('password required')
            for e in selected:
                if e.is_dir:
                    continue
                rel = e.name.replace('\\', '/').lstrip('/')
                if '..' in rel.split('/'):
                    raise Fake7zError(f'ERROR: unsafe path: {e.name}')
                target = os.path.join(dest, *rel.split('/'))
                os.makedirs(os.path.dirname(target) or dest, exist_ok=True)
                if e.linkname:
                    # Real 7z materializes tar symlink entries as links.
                    if os.path.lexists(target):
                        os.remove(target)
                    os.symlink(e.linkname, target)
                    continue
                data = e.read()  # raises Fake7zError on wrong password
                with open(target, 'wb') as fh:
                    fh.write(data)
            print('100%')
            return 0
        raise Fake7zError(f'ERROR: unknown command: {cmd}')
    except Fake7zError as e:
        print(str(e), file=sys.stderr)
        return 7 if 'unknown switch' in str(e) else 2


if __name__ == '__main__':
    sys.exit(main())
