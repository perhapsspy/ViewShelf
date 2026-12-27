#!/usr/bin/env python3
"""Regenerate every QA fixture into qa/fixtures/.

Deps: Pillow + py7zr (`pip install pillow py7zr`). Local checkouts may
also keep them in /home/hatch/pylibs-qa or /tmp/qa-pylibs; both are
added to sys.path below if present.
Optional (real AVIF/JXL encode + AES zip): pyzipper, pillow-avif-plugin,
pillow-jxl-plugin. If importable they are used; otherwise embedded
sample bytes are used for AVIF/JXL and the AES fixture is skipped with
a warning (ZipCrypto fixture is always written by the hand-rolled
writer below).
Optional deps:  pip install pyzipper pillow-avif-plugin pillow-jxl-plugin

Known password for every password fixture: qa1234
(existing password.7z predates this script, password unknown; it is
only recreated -- as header-unencrypted qa1234 -- if missing.)
"""
import base64, binascii, io, os, struct, sys, tarfile, zipfile, zlib

for _p in ('/home/hatch/pylibs-qa', '/tmp/qa-pylibs'):
    if os.path.isdir(_p):
        sys.path.insert(0, _p)
from PIL import Image
import py7zr

BASE = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'fixtures')
os.makedirs(BASE, exist_ok=True)
PASSWORD = b'qa1234'


def img(fmt, size=(800, 1200), color=(180, 40, 40)):
    b = io.BytesIO()
    im = Image.new('RGB', size, color)
    if fmt == 'webp':
        im.save(b, 'WEBP', quality=80)
    elif fmt == 'png':
        im.save(b, 'PNG')
    elif fmt in ('avif', 'jxl'):
        try:
            if fmt == 'avif':
                import pillow_avif  # noqa: F401
            else:
                import pillow_jxl  # noqa: F401
            im.save(b, fmt.upper())
            return b.getvalue()
        except Exception:
            return base64.b64decode(_SAMPLE[fmt])  # real encoded sample
    else:
        im.save(b, 'JPEG')
    return b.getvalue()


# Real 400x600 solid-color encodes (pillow-avif-plugin 1.6 / pillow-jxl-plugin
# 1.3.8), embedded so fixtures regenerate without the plugins.
_SAMPLE = {
    'avif': 'AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAADrbWV0YQAAAAAAAAAhaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAAAAAAAOcGl0bQAAAAAAAQAAAB5pbG9jAAAAAEQAAAEAAQAAAAEAAAETAAAAaAAAAChpaW5mAAAAAAABAAAAGmluZmUCAAAAAAEAAGF2MDFDb2xvcgAAAABqaXBycAAAAEtpcGNvAAAAFGlzcGUAAAAAAAABkAAAAlgAAAAQcGl4aQAAAAADCAgIAAAADGF2MUOBAQwAAAAAE2NvbHJuY2x4AAEADQAGgAAAABdpcG1hAAAAAAAAAAEAAQQBAoMEAAAAcG1kYXQSAAoKGGJx8rtEBDQaEDJYETHh4ZlAgggnlAAAAMIRaNaVcqNkqaJJdJVOtl14lvMvdptKUrJvx/sCkBB0uM0TPEeN2ugFcz08vIU1thnc0l9vSMXwCHP6E+ZEE2UF2O/6taaJrBlpoA==',
    'jxl': '/wq6EuDxABOIAgCQAg8MAAAAAAAAAAAAALWfIAAAFRqSBBQMAABgJSuAkcITztBdjPEagwMo4BhjQ4U4AgDBcHQQ+AXD94enxyHIKYUI249pUo++dlgKXkggSlDycQiQJK3Cp9dvGN2pa6ormlTP0PNXhe7n80VjnPE8yPNqSpOC2unpwyrykB+i5nrE/msXglWqWueh0JAkEK4HAABgAKBgxAUxODbGpSkxOBWDwqgwRoS0KgYviDEqxhgCDWApFUBqKxQGCgObAWeFQttgAJwgPKoqrMqxP6wqrIpyJawqra+sKqwqF1msKqxqaDOqqjqqq6yWc9UDoSQB',
}

jpg, png, webp = img('jpg'), img('png'), img('webp')
avif, jxl = img('avif'), img('jxl')


def path(name):
    return os.path.join(BASE, name)


def make_zip(name, files):
    with zipfile.ZipFile(path(name), 'w', zipfile.ZIP_DEFLATED) as z:
        for n, data in files:
            z.writestr(n, data)


def zip_bytes(files):
    b = io.BytesIO()
    with zipfile.ZipFile(b, 'w', zipfile.ZIP_DEFLATED) as z:
        for n, data in files:
            z.writestr(n, data)
    return b.getvalue()


def make_7z(name, files, **kw):
    tmp = io.BytesIO()
    with py7zr.SevenZipFile(tmp, 'w', **kw) as z:
        for n, data in files:
            z.writestr(data, n)
    open(path(name), 'wb').write(tmp.getvalue())
    return tmp.getvalue()


def pages(data, ext, n=3, prefix=''):
    return [(f'{prefix}{i:03d}.{ext}', data) for i in range(1, n + 1)]


# ---------------------------------------------------------------- existing
make_zip('plain.zip', pages(jpg, 'jpg', 5))
make_zip('book.cbz', pages(png, 'png'))
make_zip('webp-only.zip', pages(webp, 'webp', 5))
make_zip('mixed.zip', [('001.jpg', jpg), ('002.png', png), ('003.webp', webp),
                       ('004.JPG', jpg), ('005.WEBP', webp)])
make_zip('wrapper.zip', pages(webp, 'webp', prefix='내 책/'))
make_zip('chapters.zip', [(f'{c}화/{i:03d}.jpg', jpg)
                          for c in (1, 2, 10) for i in range(1, 4)])
make_zip('[작가명] 제목 (완결).zip', pages(jpg, 'jpg'))
make_zip('한글 공백 (괄호) [대괄호].zip',
         [(f'페이지 {i}.webp', webp) for i in range(1, 4)])
make_zip('big.zip', [(f'{i:04d}.jpg', jpg) for i in range(1, 401)])
make_zip('no-images.zip', [('readme.txt', b'hello')])
open(path('broken.zip'), 'wb').write(b'PK\x03\x04garbagegarbage')
# animated webp (2 frames)
_frames = [Image.new('RGB', (400, 600), c) for c in ((200, 40, 40), (40, 40, 200))]
_b = io.BytesIO()
_frames[0].save(_b, 'WEBP', save_all=True, append_images=_frames[1:],
                duration=500, loop=0)
make_zip('anim-webp.zip', [(f'{i:03d}.webp', _b.getvalue()) for i in range(1, 4)])
make_7z('book.7z', pages(webp, 'webp', 4))
make_7z('solid.7z', pages(jpg, 'jpg', 20, prefix='책/'),
        filters=[{'id': py7zr.FILTER_LZMA2, 'preset': 6}])
if not os.path.exists(path('password.7z')):
    make_7z('password.7z', pages(jpg, 'jpg', 1), password=PASSWORD.decode())
for d, fmt, data in [('imgfolder', 'jpg', jpg), ('webpfolder', 'webp', webp)]:
    os.makedirs(path(d), exist_ok=True)
    for i in range(1, 5):
        open(path(os.path.join(d, f'{i:03d}.{fmt}')), 'wb').write(data)
for c in ('01화', '02화'):
    os.makedirs(path(os.path.join('series', c)), exist_ok=True)
    for i in range(1, 4):
        open(path(os.path.join('series', c, f'{i:03d}.jpg')), 'wb').write(jpg)

# ------------------------------------------------- 1. extension disguise
make_zip('disguised-zip.cbr', pages(jpg, 'jpg'))          # ZIP bytes, .cbr
make_7z('disguised-7z.zip', pages(jpg, 'jpg'))            # 7z bytes, .zip
make_zip('disguised-noext', pages(jpg, 'jpg'))            # ZIP bytes, no ext
make_zip('disguised-zip.cb7', pages(jpg, 'jpg'))          # ZIP bytes, .cb7

# ------------------------------------------- 2. legacy-codepage filenames
# zipfile always writes non-ASCII names as UTF-8 + flag 0x800, so write
# the container by hand: raw legacy-codepage name bytes, flag clear --
# exactly what old Korean/Japanese tools produced.
def make_legacy_zip(name, files, codec):
    out, central = io.BytesIO(), []
    for fname, data in files:
        raw_name = fname.encode(codec)
        crc = binascii.crc32(data) & 0xFFFFFFFF
        comp = zlib.compressobj(9, zlib.DEFLATED, -15)
        cdata = comp.compress(data) + comp.flush()
        offset = out.tell()
        out.write(struct.pack('<IHHHHHIIIHH', 0x04034B50, 20, 0, 8,
                              0, 0x21, crc, len(cdata), len(data),
                              len(raw_name), 0))
        out.write(raw_name); out.write(cdata)
        central.append((raw_name, crc, len(cdata), len(data), offset))
    cd_start = out.tell()
    for raw_name, crc, csize, usize, offset in central:
        out.write(struct.pack('<IHHHHHHIIIHHHHHII', 0x02014B50, 20, 20,
                              0, 8, 0, 0x21, crc, csize, usize,
                              len(raw_name), 0, 0, 0, 0, 0, offset))
        out.write(raw_name)
    out.write(struct.pack('<IHHHHIIH', 0x06054B50, 0, 0, len(central),
                          len(central), out.tell() - cd_start, cd_start, 0))
    open(path(name), 'wb').write(out.getvalue())

make_legacy_zip('cp949-names.zip',
                [('1화/001.jpg', jpg), ('1화/002.jpg', jpg),
                 ('페이지 003.jpg', jpg)], 'cp949')
make_legacy_zip('shiftjis-names.zip',
                [('第1話/001.jpg', jpg), ('第1話/002.jpg', jpg),
                 ('ページ003.jpg', jpg)], 'shift_jis')

# ---------------------------------------------------------- 3. passwords
make_7z('password-plain.7z', pages(jpg, 'jpg'), password=PASSWORD.decode(),
        header_encryption=False)   # listable, Encrypted=+, extract needs pw
make_7z('password-header.7z', pages(jpg, 'jpg'), password=PASSWORD.decode(),
        header_encryption=True)    # not even listable without pw
try:
    import pyzipper
    with pyzipper.AESZipFile(path('password-aes.zip'), 'w',
                             compression=pyzipper.ZIP_DEFLATED,
                             encryption=pyzipper.WZ_AES) as z:
        z.setpassword(PASSWORD)
        for n, data in pages(jpg, 'jpg'):
            z.writestr(n, data)
except ImportError:
    print('WARN: pyzipper unavailable, password-aes.zip not regenerated')

# Traditional ZipCrypto, hand-rolled (pyzipper only does AES; stdlib
# zipfile can decrypt ZipCrypto, so fake7z needs no extra dep for it).
_CRC_TABLE = []
for _i in range(256):
    _c = _i
    for _ in range(8):
        _c = (_c >> 1) ^ (0xEDB88320 if _c & 1 else 0)
    _CRC_TABLE.append(_c)

def _crc32_update(crc, byte):
    return ((crc >> 8) ^ _CRC_TABLE[(crc ^ byte) & 0xFF]) & 0xFFFFFFFF

class _ZipCrypto:
    def __init__(self, password):
        self.keys = [305419896, 591751049, 878082192]
        for b in password:
            self._update(b)
    def _update(self, b):
        self.keys[0] = _crc32_update(self.keys[0], b)
        self.keys[1] = (self.keys[1] + (self.keys[0] & 0xFF)) & 0xFFFFFFFF
        self.keys[1] = (self.keys[1] * 134775813 + 1) & 0xFFFFFFFF
        self.keys[2] = _crc32_update(self.keys[2], (self.keys[1] >> 24) & 0xFF)
    def encrypt(self, data):
        out = bytearray()
        for b in data:
            k = self.keys[2] | 2
            out.append(b ^ (((k * (k ^ 1)) >> 8) & 0xFF))
            self._update(b)
        return bytes(out)

def make_zipcrypto(name, files, password):
    out, central = io.BytesIO(), []
    for fname, data in files:
        raw_name = fname.encode('utf-8')
        crc = binascii.crc32(data) & 0xFFFFFFFF
        comp = zlib.compressobj(9, zlib.DEFLATED, -15)
        cdata = comp.compress(data) + comp.flush()
        header = bytes(range(1, 12)) + bytes([(crc >> 24) & 0xFF])
        enc = _ZipCrypto(password).encrypt(header + cdata)
        offset = out.tell()
        out.write(struct.pack('<IHHHHHIIIHH', 0x04034B50, 20, 0x0801, 8,
                              0, 0x21, crc, len(enc), len(data),
                              len(raw_name), 0))
        out.write(raw_name); out.write(enc)
        central.append((raw_name, crc, len(enc), len(data), offset))
    cd_start = out.tell()
    for raw_name, crc, csize, usize, offset in central:
        out.write(struct.pack('<IHHHHHHIIIHHHHHII', 0x02014B50, 20, 20,
                              0x0801, 8, 0, 0x21, crc, csize, usize,
                              len(raw_name), 0, 0, 0, 0, 0, offset))
        out.write(raw_name)
    out.write(struct.pack('<IHHHHIIH', 0x06054B50, 0, 0, len(central),
                          len(central), out.tell() - cd_start, cd_start, 0))
    open(path(name), 'wb').write(out.getvalue())

make_zipcrypto('password-zipcrypto.zip', pages(jpg, 'jpg'), PASSWORD)

# ------------------------------------------------------- 4. split volumes
def split_bytes(name_fmt, data, parts=2):
    cut = len(data) // parts
    chunks = [data[i * cut:(i + 1) * cut] for i in range(parts - 1)]
    chunks.append(data[(parts - 1) * cut:])
    for i, chunk in enumerate(chunks, 1):
        open(path(name_fmt.format(i=i)), 'wb').write(chunk)

split_bytes('split.7z.{i:03d}', make_7z('.split-src.7z', pages(jpg, 'jpg', 5)))
os.remove(path('.split-src.7z'))
# NOTE: no RAR encoder exists here (proprietary). This is ZIP bytes split
# across .partN.rar names -- it tests volume discovery/joining and
# signature-vs-extension handling, NOT real RAR decoding.
split_bytes('split-rar.part{i}.rar', zip_bytes(pages(jpg, 'jpg', 5)))

# ----------------------------------------------------- 5. nested archives
make_zip('nested-chapters.zip',
         [('01화.zip', zip_bytes(pages(jpg, 'jpg'))),
          ('02화.zip', zip_bytes(pages(jpg, 'jpg')))])
# Exact user report: outer/inner share the Korean name, root info.txt.
# Inner also carries its own root info.txt beside flat images:
# that must be absorbed as info, not turn the book into chapters.
make_zip('이미지콜렉션.zip',
         [('info.txt', b'a' * 210),
          ('이미지콜렉션.zip',
           zip_bytes(pages(jpg, 'jpg') + [('info.txt', b'a' * 210)]))])
make_zip('nested-mixed.zip',
         pages(jpg, 'jpg', 2) + [('부록.zip', zip_bytes(pages(png, 'png')))])

# ------------------------------------------------------------ 6. TAR family
def make_tar(name, mode):
    with tarfile.open(path(name), mode) as t:
        for n, data in pages(jpg, 'jpg'):
            info = tarfile.TarInfo(n)
            info.size = len(data)
            t.addfile(info, io.BytesIO(data))

make_tar('book.tar', 'w')
make_tar('book.tar.gz', 'w:gz')
make_tar('book.tar.xz', 'w:xz')
make_tar('book.cbt', 'w')          # tar bytes, comic-book extension

# ------------------------------------------------------------- 7. AVIF/JXL
make_zip('avif.zip', pages(avif, 'avif'))
make_zip('jxl.zip', pages(jxl, 'jxl'))
make_zip('avif-jxl-mixed.zip',
         [('001.avif', avif), ('002.jxl', jxl), ('003.jpg', jpg)])

# ---------------------------------------------------------- 8. ComicInfo
COMICINFO = '''<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>테스트 만화</Title>
  <Series>테스트 시리즈</Series>
  <Number>1</Number>
  <Count>3</Count>
  <Writer>작가명</Writer>
  <Summary>QA 픽스처용 ComicInfo.xml</Summary>
  <PageCount>3</PageCount>
  <Manga>YesAndRightToLeft</Manga>
  <Pages>
    <Page Image="0" Type="FrontCover"/>
    <Page Image="1"/>
    <Page Image="2"/>
  </Pages>
</ComicInfo>
'''
make_zip('comicinfo.cbz',
         [('ComicInfo.xml', COMICINFO.encode('utf-8'))] + pages(jpg, 'jpg'))

# ---------------------------------------------- 9. long names / deep nest
deep = '/'.join(f'{i:02d}-' + '긴폴더이름' * 4 for i in range(1, 9))
make_zip('long-names.zip', [
    (f'{deep}/001.jpg', jpg),
    ('아주긴파일이름' * 15 + '.jpg', jpg),          # ~105-char file name
    ('a' * 200 + '.jpg', jpg),                      # 204-char file name
    ('002.jpg', jpg),
])

# --------------------------------- 10. v1.1.0 regression corpus
# Korean titles ending in digits panicked split detection (byte slice
# inside a Hangul syllable); "./"-prefixed and dot-folder entries were
# skipped wholesale as junk.
make_zip('벙어리123.zip', pages(jpg, 'jpg'))
make_zip('제목1.zip', pages(jpg, 'jpg'))
os.makedirs(path('koreandigit'), exist_ok=True)
for _n in ('벙어리123.zip', '제목10.zip', '[작가] 제목2.zip', '😀제목3.zip'):
    make_zip(os.path.join('koreandigit', _n), pages(jpg, 'jpg'))
make_zip('dotprefix.zip', pages(jpg, 'jpg', prefix='./'))
make_zip('dotfolder.zip', pages(jpg, 'jpg', prefix='.book/'))

print(sorted(os.listdir(BASE)))

# ------------------------------------------------- security fixtures
# Path traversal entries + one normal page (built-in ZIP path must
# contain them; nothing may land outside the staging/cache tree).
make_zip('evil-traversal.zip', [('../evil.jpg', jpg),
                                ('sub/../../evil2.jpg', jpg),
                                ('001.jpg', jpg)])
# '@'-prefixed entry name in a tar (7z listfile syntax): backend must
# route through bounded extract-all, never pass it as an argument.
with tarfile.open(path('evil-at.tar'), 'w') as tf:
    for name, data in [('@001.jpg', jpg), ('002.jpg', jpg)]:
        info = tarfile.TarInfo(name)
        info.size = len(data)
        tf.addfile(info, io.BytesIO(data))
# Symlink entry pointing outside + one normal page.
with tarfile.open(path('evil-symlink.tar'), 'w') as tf:
    link = tarfile.TarInfo('001.jpg')
    link.type = tarfile.SYMTYPE
    link.linkname = '/etc/passwd'
    tf.addfile(link)
    info = tarfile.TarInfo('002.jpg')
    info.size = len(jpg)
    tf.addfile(info, io.BytesIO(jpg))

# ------------------------------------------------- 11. v2.8.0 photo/PDF
from raw_fixture import synthetic_raw, exif_jpeg, minimal_pdf
os.makedirs(path('photos'), exist_ok=True)
with open(path('photos/한강 노을.dng'), 'wb') as f:
    f.write(synthetic_raw(seed=1, label='hangang'))
with open(path('photos/한강 노을.jpg'), 'wb') as f:
    f.write(exif_jpeg(seed=1, label='hangang pair'))
with open(path('photos/IMG_0002.CR2'), 'wb') as f:
    f.write(synthetic_raw(seed=2, label='cr2'))
with open(path('photos/IMG_0003.NEF'), 'wb') as f:
    f.write(synthetic_raw(seed=3, label='nef'))
with open(path('photos/exif-sample.jpg'), 'wb') as f:
    f.write(exif_jpeg(seed=4, label='exif'))
with open(path('sample.pdf'), 'wb') as f:
    f.write(minimal_pdf(2))
