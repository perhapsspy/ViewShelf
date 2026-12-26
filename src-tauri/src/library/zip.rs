//! Built-in ZIP central-directory parser + extraction (ZipCrypto).

use super::*;

/* ---------------- built-in ZIP reader ----------------
   Central-directory parsing with raw name bytes, so legacy archives
   whose entry names are CP949 / Shift-JIS / GBK (no UTF-8 flag) list
   and extract under correctly decoded names — the case 7z's own
   listing mojibakes. Store/deflate entries extract directly
   (ZipCrypto included); AES-encrypted or exotic-method entries fall
   back to the 7z path with passwords. ZIP64 is supported. */

#[derive(Debug, Clone)]
pub(crate) struct ZipEntryInfo {
    pub(crate) name: String,
    pub(crate) method: u16,
    pub(crate) flags: u16,
    pub(crate) crc: u32,
    pub(crate) comp_size: u64,
    pub(crate) size: u64,
    pub(crate) local_offset: u64,
    pub(crate) encrypted: bool,
    pub(crate) aes: bool,
    pub(crate) dos_time: u16,
    pub(crate) is_symlink: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ZipArchive {
    pub(crate) entries: Vec<ZipEntryInfo>,
}

pub(crate) fn le_u16(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}
pub(crate) fn le_u32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
pub(crate) fn le_u64(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8)
        .map(|s| u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

pub(crate) struct RawZipEntry {
    pub(crate) name_bytes: Vec<u8>,
    pub(crate) utf8_flag: bool,
    pub(crate) unicode_name: Option<String>,
    pub(crate) method: u16,
    pub(crate) flags: u16,
    pub(crate) crc: u32,
    pub(crate) comp_size: u64,
    pub(crate) size: u64,
    pub(crate) local_offset: u64,
    pub(crate) encrypted: bool,
    pub(crate) aes: bool,
    pub(crate) dos_time: u16,
    pub(crate) is_symlink: bool,
}

/// Decode raw ZIP entry names. UTF-8-flagged and InfoZIP-Unicode-Path
/// names are taken as-is; the rest follow the filename-encoding
/// setting, with "auto" scoring CP949/Shift-JIS/GBK/UTF-8 decodings
/// of the whole name set (per-archive choice beats per-name guesses).
pub(crate) fn decode_zip_names(raw: &[RawZipEntry]) -> Vec<String> {
    let setting = current_encoding();
    let legacy: Vec<&[u8]> = raw
        .iter()
        .filter(|e| !e.utf8_flag && e.unicode_name.is_none())
        .map(|e| e.name_bytes.as_slice())
        .collect();
    let chosen: Option<&'static encoding_rs::Encoding> = match setting.as_str() {
        "cp949" => Some(encoding_rs::EUC_KR),
        "sjis" => Some(encoding_rs::SHIFT_JIS),
        "gbk" => Some(encoding_rs::GBK),
        "utf8" => None,
        _ => {
            // Auto: highest total score wins; CP949 first on ties
            // (the user's locale), then Shift-JIS, GBK, UTF-8.
            let mut best: Option<(i32, Option<&'static encoding_rs::Encoding>)> = None;
            for enc in [encoding_rs::EUC_KR, encoding_rs::SHIFT_JIS, encoding_rs::GBK] {
                let score: i32 = legacy
                    .iter()
                    .map(|bytes| {
                        let (text, _, had_errors) = enc.decode(bytes);
                        score_decoded_name(&text, had_errors)
                    })
                    .sum();
                if best.map(|(s, _)| score > s).unwrap_or(true) {
                    best = Some((score, Some(enc)));
                }
            }
            let utf8_score: i32 = legacy
                .iter()
                .map(|bytes| match std::str::from_utf8(bytes) {
                    Ok(text) => score_decoded_name(text, false),
                    Err(_) => -100,
                })
                .sum();
            if best.map(|(s, _)| utf8_score > s).unwrap_or(true) {
                best = Some((utf8_score, None));
            }
            best.and_then(|(_, enc)| enc)
        }
    };
    raw.iter()
        .map(|e| {
            let name = if let Some(unicode) = &e.unicode_name {
                unicode.clone()
            } else if e.utf8_flag {
                String::from_utf8_lossy(&e.name_bytes).into_owned()
            } else if let Some(enc) = chosen {
                enc.decode(&e.name_bytes).0.into_owned()
            } else {
                String::from_utf8_lossy(&e.name_bytes).into_owned()
            };
            name.replace('\\', "/")
        })
        .collect()
}

pub(crate) fn parse_zip(path: &Path) -> Result<ZipArchive, String> {
    let mut file = fs::File::open(fs_path(path)).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len < 22 {
        return Err("zip too small".to_string());
    }
    // Find the End Of Central Directory record in the file tail.
    let tail_len = len.min(22 + 65_535 + 20);
    let mut tail = vec![0u8; tail_len as usize];
    file.seek(SeekFrom::Start(len - tail_len)).map_err(|e| e.to_string())?;
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let mut eocd_at: Option<usize> = None;
    for i in (0..=tail.len() - 22).rev() {
        if &tail[i..i + 4] == b"PK\x05\x06" {
            let comment_len = le_u16(&tail, i + 20).unwrap_or(0) as usize;
            if i + 22 + comment_len == tail.len() {
                eocd_at = Some(i);
                break;
            }
        }
    }
    let eocd_at = eocd_at.ok_or("zip eocd not found")?;
    let disk = le_u16(&tail, eocd_at + 4).unwrap_or(0);
    let cd_disk = le_u16(&tail, eocd_at + 6).unwrap_or(0);
    if disk != 0 || cd_disk != 0 {
        return Err("multi-disk zip".to_string());
    }
    let mut cd_size = le_u32(&tail, eocd_at + 12).unwrap_or(0) as u64;
    let mut cd_offset = le_u32(&tail, eocd_at + 16).unwrap_or(0) as u64;
    if cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        // ZIP64: locator sits right before the EOCD, record before that.
        if eocd_at < 20 || &tail[eocd_at - 20..eocd_at - 16] != b"PK\x06\x07" {
            return Err("zip64 locator missing".to_string());
        }
        let record_offset = le_u64(&tail, eocd_at - 20 + 8).ok_or("zip64 locator")?;
        let mut record = [0u8; 56];
        file.seek(SeekFrom::Start(record_offset)).map_err(|e| e.to_string())?;
        file.read_exact(&mut record).map_err(|e| e.to_string())?;
        if &record[..4] != b"PK\x06\x06" {
            return Err("zip64 record missing".to_string());
        }
        cd_size = le_u64(&record, 40).ok_or("zip64 cd size")?;
        cd_offset = le_u64(&record, 48).ok_or("zip64 cd offset")?;
    }
    if cd_size > 256 * 1024 * 1024 || cd_offset.checked_add(cd_size).map(|e| e > len).unwrap_or(true) {
        return Err("zip cd out of bounds".to_string());
    }
    let mut cd = vec![0u8; cd_size as usize];
    file.seek(SeekFrom::Start(cd_offset)).map_err(|e| e.to_string())?;
    file.read_exact(&mut cd).map_err(|e| e.to_string())?;

    let mut raw: Vec<RawZipEntry> = Vec::new();
    let mut at = 0usize;
    while at + 46 <= cd.len() && &cd[at..at + 4] == b"PK\x01\x02" {
        let flags = le_u16(&cd, at + 8).unwrap_or(0);
        let method = le_u16(&cd, at + 10).unwrap_or(0);
        let dos_time = le_u16(&cd, at + 12).unwrap_or(0);
        let crc = le_u32(&cd, at + 16).unwrap_or(0);
        let mut comp_size = le_u32(&cd, at + 20).unwrap_or(0) as u64;
        let mut size = le_u32(&cd, at + 24).unwrap_or(0) as u64;
        let name_len = le_u16(&cd, at + 28).unwrap_or(0) as usize;
        let extra_len = le_u16(&cd, at + 30).unwrap_or(0) as usize;
        let comment_len = le_u16(&cd, at + 32).unwrap_or(0) as usize;
        let mut local_offset = le_u32(&cd, at + 42).unwrap_or(0) as u64;
        // Unix-created entries carry the mode in the high half of
        // external attributes; type 0o120000 = symlink, body is the
        // target path text (a trap, never a page). Only trust the
        // mode when the creator is Unix (version-made-by high
        // byte 3).
        let version_made_by = le_u16(&cd, at + 4).unwrap_or(0);
        let external_attrs = le_u32(&cd, at + 38).unwrap_or(0);
        let is_symlink = version_made_by >> 8 == 3
            && (external_attrs >> 16) & 0o170000 == 0o120000;
        let name_start = at + 46;
        let extra_start = name_start + name_len;
        let entry_end = extra_start + extra_len + comment_len;
        if entry_end > cd.len() {
            break;
        }
        let name_bytes = cd[name_start..extra_start].to_vec();
        let extra = &cd[extra_start..extra_start + extra_len];
        let mut aes = false;
        let mut unicode_name: Option<String> = None;
        let mut x = 0usize;
        while x + 4 <= extra.len() {
            let tag = le_u16(extra, x).unwrap_or(0);
            let field_len = le_u16(extra, x + 2).unwrap_or(0) as usize;
            let field = extra.get(x + 4..x + 4 + field_len).unwrap_or(&[]);
            match tag {
                0x0001 => {
                    // ZIP64: values appear only for fields set to 0xFFFFFFFF,
                    // in size, comp_size, local_offset order.
                    let mut y = 0usize;
                    if size == 0xFFFF_FFFF {
                        size = le_u64(field, y).unwrap_or(size);
                        y += 8;
                    }
                    if comp_size == 0xFFFF_FFFF {
                        comp_size = le_u64(field, y).unwrap_or(comp_size);
                        y += 8;
                    }
                    if local_offset == 0xFFFF_FFFF {
                        local_offset = le_u64(field, y).unwrap_or(local_offset);
                    }
                }
                0x9901 => aes = true,
                0x7075 => {
                    // InfoZIP Unicode Path: version(1) + name CRC32(4) + UTF-8 name.
                    if field.len() > 5 && field[0] == 1 {
                        let stored_crc = le_u32(field, 1).unwrap_or(0);
                        if stored_crc == crc32_of(&name_bytes) {
                            unicode_name =
                                Some(String::from_utf8_lossy(&field[5..]).into_owned());
                        }
                    }
                }
                _ => {}
            }
            x += 4 + field_len;
        }
        raw.push(RawZipEntry {
            name_bytes,
            utf8_flag: flags & 0x0800 != 0,
            unicode_name,
            method,
            flags,
            crc,
            comp_size,
            size,
            local_offset,
            encrypted: flags & 0x0001 != 0,
            aes,
            dos_time,
            is_symlink,
        });
        at = entry_end;
        if raw.len() > MAX_ARCHIVE_ENTRIES {
            return Err("zip has too many entries".to_string());
        }
    }
    if raw.is_empty() && cd_size > 0 {
        return Err("zip cd unparsable".to_string());
    }
    let names = decode_zip_names(&raw);
    let entries = raw
        .into_iter()
        .zip(names)
        .map(|(e, name)| ZipEntryInfo {
            name,
            method: e.method,
            flags: e.flags,
            crc: e.crc,
            comp_size: e.comp_size,
            size: e.size,
            local_offset: e.local_offset,
            encrypted: e.encrypted,
            aes: e.aes,
            dos_time: e.dos_time,
            is_symlink: e.is_symlink,
        })
        .collect();
    Ok(ZipArchive { entries })
}

pub(crate) const fn make_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}
pub(crate) const CRC_TABLE: [u32; 256] = make_crc_table();

pub(crate) fn crc32_update(crc: u32, byte: u8) -> u32 {
    CRC_TABLE[((crc ^ byte as u32) & 0xff) as usize] ^ (crc >> 8)
}

pub(crate) fn crc32_of(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = crc32_update(crc, b);
    }
    crc ^ 0xFFFF_FFFF
}

/// Traditional PKWARE stream cipher (ZipCrypto).
pub(crate) struct ZipCrypto {
    pub(crate) keys: [u32; 3],
}

impl ZipCrypto {
    pub(crate) fn new(password: &[u8]) -> Self {
        let mut crypto = ZipCrypto { keys: [0x1234_5678, 0x2345_6789, 0x3456_7890] };
        for &b in password {
            crypto.update_keys(b);
        }
        crypto
    }
    pub(crate) fn update_keys(&mut self, byte: u8) {
        self.keys[0] = crc32_update(self.keys[0], byte);
        self.keys[1] = self.keys[1].wrapping_add(self.keys[0] & 0xff);
        self.keys[1] = self.keys[1].wrapping_mul(134_775_813).wrapping_add(1);
        self.keys[2] = crc32_update(self.keys[2], (self.keys[1] >> 24) as u8);
    }
    pub(crate) fn decrypt_byte(&self) -> u8 {
        let temp = self.keys[2] | 2;
        ((temp.wrapping_mul(temp ^ 1)) >> 8) as u8
    }
    pub(crate) fn decrypt(&mut self, cipher: u8) -> u8 {
        let plain = cipher ^ self.decrypt_byte();
        self.update_keys(plain);
        plain
    }
}

pub(crate) struct ZipCryptoReader<R: Read> {
    pub(crate) inner: R,
    pub(crate) crypto: ZipCrypto,
}

impl<R: Read> Read for ZipCryptoReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        for byte in &mut buf[..n] {
            *byte = self.crypto.decrypt(*byte);
        }
        Ok(n)
    }
}

/// Extract one ZIP entry to a writer, verifying size and CRC.
/// Password failures, cancellations, and "use 7z instead" fallbacks
/// are distinguished so the caller can retry appropriately.
pub(crate) fn zip_extract_entry<W: Write>(
    archive: &Path,
    entry: &ZipEntryInfo,
    password: Option<&str>,
    out: &mut W,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), SevenFail> {
    if entry.aes || !matches!(entry.method, 0 | 8) {
        return Err(SevenFail { fallback: true, ..SevenFail::other("zip method".into()) });
    }
    let mut file = fs::File::open(fs_path(archive))
        .map_err(|e| SevenFail::other(e.to_string()))?;
    file.seek(SeekFrom::Start(entry.local_offset))
        .map_err(|e| SevenFail::other(e.to_string()))?;
    let mut header = [0u8; 30];
    file.read_exact(&mut header)
        .map_err(|e| SevenFail::other(e.to_string()))?;
    if &header[..4] != b"PK\x03\x04" {
        return Err(SevenFail { fallback: true, ..SevenFail::other("zip local header".into()) });
    }
    let name_len = le_u16(&header, 26).unwrap_or(0) as u64;
    let extra_len = le_u16(&header, 28).unwrap_or(0) as u64;
    let data_offset = entry
        .local_offset
        .checked_add(30)
        .and_then(|v| v.checked_add(name_len))
        .and_then(|v| v.checked_add(extra_len))
        .ok_or_else(|| SevenFail::other("zip local offset overflow".into()))?;
    file.seek(SeekFrom::Start(data_offset))
        .map_err(|e| SevenFail::other(e.to_string()))?;

    let mut comp_len = entry.comp_size;
    let boxed: Box<dyn Read> = if entry.encrypted {
        let Some(pw) = password else {
            return Err(SevenFail::password());
        };
        if comp_len < 12 {
            return Err(SevenFail::other("zip encrypted entry too small".into()));
        }
        let mut crypto = ZipCrypto::new(pw.as_bytes());
        let mut check = [0u8; 12];
        file.read_exact(&mut check)
            .map_err(|e| SevenFail::other(e.to_string()))?;
        let mut last = 0u8;
        for byte in check {
            last = crypto.decrypt(byte);
        }
        // Check byte: high byte of the CRC, or of the DOS time when a
        // data descriptor follows the entry data (flag bit 3).
        let expected = if entry.flags & 0x0008 != 0 {
            (entry.dos_time >> 8) as u8
        } else {
            (entry.crc >> 24) as u8
        };
        if last != expected {
            return Err(SevenFail::password());
        }
        comp_len -= 12;
        Box::new(ZipCryptoReader { inner: file.take(comp_len), crypto })
    } else {
        Box::new(file.take(comp_len))
    };
    let mut reader: Box<dyn Read> = match entry.method {
        0 => boxed,
        8 => Box::new(flate2::read::DeflateDecoder::new(boxed)),
        _ => unreachable!(),
    };
    let mut crc = 0xFFFF_FFFFu32;
    let mut written: u64 = 0;
    let mut buf = [0u8; 256 * 1024];
    loop {
        if cancelled() {
            return Err(SevenFail::cancelled());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|_| SevenFail::other("압축 해제에 실패했어. 파일이 손상됐을 수 있어.".to_string()))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > entry.size {
            return Err(SevenFail::other("zip entry size mismatch".into()));
        }
        for &b in &buf[..n] {
            crc = crc32_update(crc, b);
        }
        out.write_all(&buf[..n])
            .map_err(|e| SevenFail::other(e.to_string()))?;
    }
    if written != entry.size || (crc ^ 0xFFFF_FFFF) != entry.crc {
        // A wrong password can slip past the 1-byte check (1/256);
        // the CRC is the real verdict.
        if entry.encrypted {
            return Err(SevenFail::password());
        }
        return Err(SevenFail::other("zip CRC mismatch".into()));
    }
    Ok(())
}
