#!/usr/bin/env python3
"""Synthetic RAW/PDF/EXIF sample builder (v2.8.0).

Builds TIFF-family RAW files with an embedded preview JPEG, EXIF,
and an uncompressed Bayer raw IFD (so the RAW plugin develop path
has something real to demosaic), EXIF JPEGs, and a minimal PDF.
Used by qa/make_fixtures.py and scripts/make_test_set.py.
Deps: Pillow.
"""
import io, struct

from PIL import Image, ImageDraw


def preview_jpeg(size=(1200, 800), seed=0, label=""):
    """Gradient scene with shapes; seed shifts hues/positions so
    similar shots differ slightly (compare-view fodder)."""
    w, h = size
    im = Image.new("RGB", size)
    px = im.load()
    for y in range(h):
        for x in range(0, w, 4):
            r = int(40 + 160 * x / w + seed * 18) % 256
            g = int(60 + 140 * y / h) % 256
            b = int(200 - 120 * x / w + seed * 10) % 256
            for dx in range(4):
                if x + dx < w:
                    px[x + dx, y] = (r, g, b)
    d = ImageDraw.Draw(im)
    cx = w // 2 + seed * 24
    d.ellipse([cx - 180, h // 2 - 180, cx + 180, h // 2 + 180],
              fill=(240, 220, 120), outline=(255, 255, 255), width=6)
    d.rectangle([80, h - 160, w - 80, h - 80], fill=(30, 60, 40))
    if label:
        d.text((40, 40), label, fill=(255, 255, 255))
    buf = io.BytesIO()
    im.save(buf, "JPEG", quality=88)
    return buf.getvalue()


def _pack_values(ty, values):
    if ty == 1 or ty == 7:  # BYTE / UNDEFINED
        return bytes(values)
    if ty == 2:  # ASCII
        return values if isinstance(values, bytes) else values.encode() + b"\0"
    if ty == 3:  # SHORT
        return struct.pack("<%dH" % len(values), *values)
    if ty == 4:  # LONG
        return struct.pack("<%dI" % len(values), *values)
    if ty == 5:  # RATIONAL pairs
        out = b""
        for num, den in values:
            out += struct.pack("<II", num, den)
        return out
    raise ValueError(ty)


def _count(ty, values, raw):
    if ty == 2:
        return len(raw)
    if ty in (1, 7):
        return len(values)
    return len(values)


def build_tiff(ifds):
    """ifds: list of dicts tag -> (type, values) or ('OFFSET', ifd_index)
    or ('BLOB', bytes) for JPEGInterchangeFormat-style data.
    Returns bytes with IFD0 first; SubIFDs/ExifIFD offsets resolved."""
    # Layout: header(8) | IFD0 | IFD1... | external values | blobs
    sizes = []
    for ifd in ifds:
        sizes.append(2 + 12 * len(ifd) + 4)
    offsets = []
    at = 8
    for size in sizes:
        offsets.append(at)
        at += size
    ext_at = at
    ext = bytearray()
    blobs = []
    blob_offsets = {}
    resolved = []
    for ifd in ifds:
        entries = []
        for tag in sorted(ifd):
            spec = ifd[tag]
            if spec[0] == "OFFSET":
                entries.append((tag, 4, 1, struct.pack("<I", offsets[spec[1]])))
            elif spec[0] == "BLOB":
                data = spec[1]
                blob_offsets[id(data)] = None
                blobs.append(data)
                entries.append((tag, "BLOB", data))
            elif spec[0] == "BLOBLEN":
                entries.append((tag, "BLOBLEN", spec[1]))
            else:
                ty, values = spec
                raw = _pack_values(ty, values)
                entries.append((tag, ty, _count(ty, values, raw), raw))
        resolved.append(entries)
    # External values first (after IFDs), then blobs.
    ext_offsets = {}
    for entries in resolved:
        for entry in entries:
            if len(entry) == 4 and len(entry[3]) > 4:
                ext_offsets[id(entry[3])] = ext_at + len(ext)
                ext += entry[3]
                if len(ext) % 2:
                    ext += b"\0"
    blob_at = ext_at + len(ext)
    blob_pos = {}
    for data in blobs:
        blob_pos[id(data)] = blob_at
        blob_at += len(data)
        if blob_at % 2:
            blob_at += 1
    out = bytearray()
    out += b"II*\0" + struct.pack("<I", offsets[0])
    for idx, entries in enumerate(resolved):
        out += struct.pack("<H", len(entries))
        for entry in entries:
            tag = entry[0]
            if entry[1] == "BLOB":
                data = entry[2]
                out += struct.pack("<HHI", tag, 4, 1)
                out += struct.pack("<I", blob_pos[id(data)])
            elif entry[1] == "BLOBLEN":
                data = entry[2]
                out += struct.pack("<HHI", tag, 4, 1)
                out += struct.pack("<I", len(data))
            else:
                _, ty, count, raw = entry
                out += struct.pack("<HHI", tag, ty, count)
                if len(raw) <= 4:
                    out += raw.ljust(4, b"\0")
                else:
                    out += struct.pack("<I", ext_offsets[id(raw)])
        out += struct.pack("<I", 0)  # next IFD
    out += ext
    for data in blobs:
        while len(out) < blob_pos[id(data)]:
            out += b"\0"
        out += data
    return bytes(out)


def bayer_strip(w=640, h=480, seed=0):
    """16-bit RGGB Bayer samples of a gradient + bright disc."""
    out = bytearray()
    cx, cy = w // 2 + seed * 12, h // 2
    for y in range(h):
        for x in range(w):
            r = 8000 + int(40000 * x / w)
            g = 8000 + int(36000 * y / h)
            b = 42000 - int(30000 * x / w)
            if (x - cx) ** 2 + (y - cy) ** 2 < 120 ** 2:
                r, g, b = 60000, 55000, 20000
            color = (r, g, g, b)[(y % 2) * 2 + (x % 2)]
            out += struct.pack("<H", max(0, min(65535, color + 512)))
    return bytes(out)


def synthetic_raw(seed=0, label="", with_bayer=True):
    preview = preview_jpeg(seed=seed, label=label)
    strip = bayer_strip(seed=seed) if with_bayer else b""
    ifd0 = {
        256: (4, [1200]), 257: (4, [800]),
        271: (2, "ViewShelfTest"), 272: (2, "Synthetic X100"),
        330: ("OFFSET", 1),           # SubIFDs -> raw IFD
        34665: ("OFFSET", 2),         # ExifIFD
        513: ("BLOB", preview),       # JPEGInterchangeFormat
        514: ("BLOBLEN", preview),    # JPEGInterchangeFormatLength
    }
    raw_ifd = {
        256: (4, [640]), 257: (4, [480]),
        258: (3, [16]), 259: (3, [1]), 262: (3, [32803]),
        273: ("BLOB", strip), 277: (3, [1]), 278: (4, [480]),
        279: ("BLOBLEN", strip),
        33422: (7, [0, 1, 1, 2]),     # CFA RGGB
        50714: (3, [512]),            # BlackLevel
        50717: (4, [65535]),          # WhiteLevel
        50728: (5, [(1, 2), (1, 1), (3, 5)]),  # AsShotNeutral
    }
    exif_ifd = {
        33434: (5, [(1, 250)]),       # ExposureTime
        33437: (5, [(28, 10)]),       # FNumber f/2.8
        34855: (3, [400]),            # ISO
        36867: (2, "2026:12:27 13:00:00"),
        37386: (5, [(50, 1)]),        # FocalLength
        42036: (2, "Synthetic 50mm f/1.4"),
    }
    return build_tiff([ifd0, raw_ifd, exif_ifd])


def exif_jpeg(seed=0, label=""):
    """JPEG with EXIF APP1 (make/model/lens/ISO/f-number/etc.)."""
    base = preview_jpeg(seed=seed, label=label)
    ifd0 = {
        271: (2, "ViewShelfTest"), 272: (2, "Synthetic X100"),
        34665: ("OFFSET", 1),
    }
    exif_ifd = {
        33434: (5, [(1, 125)]), 33437: (5, [(18, 10)]),
        34855: (3, [200]), 36867: (2, "2026:12:27 13:05:00"),
        37386: (5, [(35, 1)]), 42036: (2, "Synthetic 35mm f/1.8"),
        40962: (4, [1200]), 40963: (4, [800]),
    }
    tiff = build_tiff([ifd0, exif_ifd])
    app1 = b"Exif\0\0" + tiff
    segment = b"\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1
    return base[:2] + segment + base[2:]


def minimal_pdf(pages=2):
    """Small valid PDF with text pages (pdfium render target)."""
    objects = []
    kids = " ".join("%d 0 R" % (3 + i * 2) for i in range(pages))
    objects.append(b"<< /Type /Catalog /Pages 2 0 R >>")
    objects.append(("<< /Type /Pages /Kids [%s] /Count %d >>"
                    % (kids, pages)).encode())
    for i in range(pages):
        content = ("BT /F1 36 Tf 72 720 Td (ViewShelf PDF page %d) Tj ET"
                   % (i + 1)).encode()
        objects.append(
            ("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
             "/Contents %d 0 R /Resources << /Font << /F1 << /Type /Font "
             "/Subtype /Type1 /BaseFont /Helvetica >> >> >> >>"
             % (4 + i * 2)).encode())
        objects.append(b"<< /Length %d >>\nstream\n%s\nendstream"
                       % (len(content), content))
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, body in enumerate(objects):
        offsets.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (i + 1, body)
    xref = len(out)
    out += b"xref\n0 %d\n" % (len(objects) + 1)
    out += b"0000000000 65535 f \n"
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += (b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"
            % (len(objects) + 1, xref))
    return bytes(out)


if __name__ == "__main__":
    raw = synthetic_raw()
    print("raw bytes", len(raw), raw[:4])
    print("jpeg bytes", len(exif_jpeg()))
    print("pdf bytes", len(minimal_pdf()))
