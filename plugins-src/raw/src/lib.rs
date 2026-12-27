//! ViewShelf RAW develop plugin (v2.9.0, API v1).
//!
//! Full sensor develop through LibRaw (0.22.3, LGPL-2.1), loaded
//! dynamically from libraw.dll beside this DLL in plugins/ —
//! never linked, same pattern as pdfium.dll in the PDF plugin.
//! Maker formats (CR2/CR3/NEF/ARW/ORF/RW2/PEF/RAF/SRW/DNG ...)
//! develop with LibRaw's per-camera color matrices and the
//! camera white balance recorded in the file.
//!
//! Fallbacks when libraw.dll is absent or LibRaw refuses a file:
//! the built-in uncompressed TIFF/DNG develop below, then the
//! largest embedded preview JPEG. Manual placement of just this
//! DLL therefore still works, degraded.

use std::ffi::c_char;
use std::io::Cursor;

const KIND: &[u8] = b"raw\0";

#[no_mangle]
pub extern "C" fn viewshelf_plugin_api_version() -> u32 {
    1
}

#[no_mangle]
pub extern "C" fn viewshelf_plugin_kind() -> *const c_char {
    KIND.as_ptr() as *const c_char
}

fn path_from(ptr: *const u8, len: usize) -> Option<String> {
    if ptr.is_null() || len == 0 || len > 32_768 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).ok()
}

#[no_mangle]
pub extern "C" fn viewshelf_plugin_page_count(ptr: *const u8, len: usize) -> i32 {
    match path_from(ptr, len) {
        Some(path) if std::fs::metadata(&path).is_ok() => 1,
        _ => -1,
    }
}

#[no_mangle]
pub extern "C" fn viewshelf_plugin_render(
    ptr: *const u8,
    len: usize,
    _page: u32,
    out: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if out.is_null() || out_len.is_null() {
        return 1;
    }
    let Some(path) = path_from(ptr, len) else { return 1 };
    if std::fs::metadata(&path).is_err() {
        return 2;
    }
    let jpeg = libraw::develop_file(&path).or_else(|| {
        let bytes = std::fs::read(&path).ok()?;
        develop(&bytes).or_else(|| largest_embedded_jpeg(&bytes))
    });
    match jpeg {
        Some(mut data) => {
            data.shrink_to_fit();
            let (p, l) = (data.as_mut_ptr(), data.len());
            std::mem::forget(data);
            unsafe {
                *out = p;
                *out_len = l;
            }
            0
        }
        None => 3,
    }
}

#[no_mangle]
pub extern "C" fn viewshelf_plugin_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        unsafe {
            drop(Vec::from_raw_parts(ptr, len, len));
        }
    }
}

/* ---------------- TIFF parsing (bounded) ---------------- */

struct Tiff<'a> {
    data: &'a [u8],
    le: bool,
}

#[derive(Clone, Default)]
struct Ifd {
    entries: Vec<(u16, u16, u32, usize)>, // tag, type, count, value offset
}

impl<'a> Tiff<'a> {
    fn parse(data: &'a [u8]) -> Option<Tiff<'a>> {
        if data.len() < 8 {
            return None;
        }
        let le = match &data[0..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let t = Tiff { data, le };
        if t.u16(2)? != 42 {
            return None;
        }
        Some(t)
    }
    fn u16(&self, off: usize) -> Option<u16> {
        let b = self.data.get(off..off + 2)?;
        Some(if self.le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    }
    fn u32(&self, off: usize) -> Option<u32> {
        let b = self.data.get(off..off + 4)?;
        Some(if self.le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        })
    }
    fn type_size(ty: u16) -> usize {
        match ty {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        }
    }
    fn ifds(&self) -> Vec<Ifd> {
        let mut out = Vec::new();
        let mut queue = vec![self.u32(4).unwrap_or(0) as usize];
        let mut seen = 0usize;
        while let Some(off) = queue.pop() {
            seen += 1;
            if seen > 32 || off == 0 || off + 2 > self.data.len() {
                continue;
            }
            let Some(count) = self.u16(off).map(|c| c as usize) else { continue };
            if count > 512 {
                continue;
            }
            let mut ifd = Ifd::default();
            for i in 0..count {
                let e = off + 2 + i * 12;
                let (Some(tag), Some(ty), Some(n)) =
                    (self.u16(e), self.u16(e + 2), self.u32(e + 4))
                else {
                    continue;
                };
                let total = Self::type_size(ty) * n as usize;
                let value_off = if total <= 4 {
                    e + 8
                } else {
                    match self.u32(e + 8) {
                        Some(v) => v as usize,
                        None => continue,
                    }
                };
                if tag == 330 || tag == 34665 {
                    // SubIFDs / ExifIFD: queue targets.
                    for k in 0..n.min(8) {
                        if let Some(v) = self.u32(value_off + k as usize * 4) {
                            queue.push(v as usize);
                        }
                    }
                }
                ifd.entries.push((tag, ty, n, value_off));
            }
            out.push(ifd);
            if let Some(next) = self.u32(off + 2 + count * 12) {
                if next != 0 {
                    queue.push(next as usize);
                }
            }
        }
        out
    }
    fn values(&self, ifd: &Ifd, tag: u16) -> Vec<f64> {
        let Some(&(_, ty, n, off)) = ifd.entries.iter().find(|e| e.0 == tag) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for i in 0..n.min(4096) as usize {
            let v = match ty {
                1 | 2 | 6 | 7 => self.data.get(off + i).map(|b| *b as f64),
                3 | 8 => self.u16(off + i * 2).map(|v| v as f64),
                4 | 9 => self.u32(off + i * 4).map(|v| v as f64),
                5 | 10 => match (self.u32(off + i * 8), self.u32(off + i * 8 + 4)) {
                    (Some(num), Some(den)) => {
                        if den == 0 { Some(0.0) } else { Some(num as f64 / den as f64) }
                    }
                    _ => None,
                },
                11 => self
                    .u32(off + i * 4)
                    .map(|v| f32::from_bits(v) as f64),
                12 => self.data.get(off + i * 8..off + i * 8 + 8).map(|b| {
                    let mut a = [0u8; 8];
                    a.copy_from_slice(b);
                    if self.le {
                        f64::from_le_bytes(a)
                    } else {
                        f64::from_be_bytes(a)
                    }
                }),
                _ => None,
            };
            match v {
                Some(v) => out.push(v),
                None => break,
            }
        }
        out
    }
    fn first(&self, ifd: &Ifd, tag: u16) -> Option<f64> {
        self.values(ifd, tag).into_iter().next()
    }
}

/* ---------------- develop ---------------- */

fn develop(data: &[u8]) -> Option<Vec<u8>> {
    let tiff = Tiff::parse(data)?;
    let ifds = tiff.ifds();
    // Raw IFD: CFA photometric (32803) or DNG tags, uncompressed,
    // single sample per pixel, largest area wins.
    let mut best: Option<(&Ifd, u32, u32)> = None;
    for ifd in &ifds {
        let w = tiff.first(ifd, 256).unwrap_or(0.0) as u32;
        let h = tiff.first(ifd, 257).unwrap_or(0.0) as u32;
        if w < 16 || h < 16 || (w as u64) * (h as u64) > 120_000_000 {
            continue;
        }
        let compression = tiff.first(ifd, 259).unwrap_or(1.0) as u32;
        let spp = tiff.first(ifd, 277).unwrap_or(1.0) as u32;
        let photo = tiff.first(ifd, 262).unwrap_or(0.0) as u32;
        if compression != 1 || spp != 1 {
            continue;
        }
        if photo != 32803 && tiff.first(ifd, 33422).is_none() && photo != 34892 {
            continue;
        }
        if best.map(|(_, bw, bh)| (w as u64) * (h as u64) > (bw as u64) * (bh as u64)).unwrap_or(true) {
            best = Some((ifd, w, h));
        }
    }
    let (ifd, w, h) = best?;
    let bits = tiff.first(ifd, 258).unwrap_or(16.0) as u32;
    if !(8..=16).contains(&bits) {
        return None;
    }
    let offsets = tiff.values(ifd, 273);
    let counts = tiff.values(ifd, 279);
    if offsets.is_empty() {
        return None;
    }
    let rows_per_strip = tiff.first(ifd, 278).unwrap_or(h as f64) as u32;
    let rows_per_strip = if rows_per_strip == 0 { h } else { rows_per_strip.min(h) };

    // Gather sensor samples.
    let total = (w as usize) * (h as usize);
    let mut raw: Vec<u16> = vec![0; total];
    let bytes_per = if bits <= 8 { 1 } else { 2 };
    for (i, &off) in offsets.iter().enumerate() {
        let start_row = i as u32 * rows_per_strip;
        if start_row >= h {
            break;
        }
        let rows = rows_per_strip.min(h - start_row);
        let want = (w as usize) * (rows as usize) * bytes_per;
        let avail = counts.get(i).map(|c| *c as usize).unwrap_or(want).min(want);
        let slice = data.get(off as usize..off as usize + avail)?;
        let dst = (start_row as usize) * (w as usize);
        if bytes_per == 1 {
            for (j, b) in slice.iter().enumerate() {
                if dst + j < total {
                    raw[dst + j] = (*b as u16) << 8;
                }
            }
        } else if bits == 16 || avail >= want {
            for j in 0..(avail / 2) {
                if dst + j >= total {
                    break;
                }
                raw[dst + j] = if tiff.le {
                    u16::from_le_bytes([slice[j * 2], slice[j * 2 + 1]])
                } else {
                    u16::from_be_bytes([slice[j * 2], slice[j * 2 + 1]])
                };
            }
        } else {
            // Packed 12/14-bit: unpack MSB-first bit stream.
            let mut acc: u32 = 0;
            let mut acc_bits = 0u32;
            let mut idx = 0usize;
            for &b in slice {
                acc = (acc << 8) | b as u32;
                acc_bits += 8;
                while acc_bits >= bits && dst + idx < total {
                    acc_bits -= bits;
                    let v = (acc >> acc_bits) & ((1u32 << bits) - 1);
                    raw[dst + idx] = (v << (16 - bits)) as u16;
                    idx += 1;
                }
            }
        }
    }

    let black = tiff
        .values(ifd, 50714)
        .into_iter()
        .fold(f64::MAX, f64::min);
    let black = if black == f64::MAX {
        0.0
    } else if bits < 16 {
        black * (65535.0 / ((1u32 << bits) - 1) as f64)
    } else {
        black
    };
    let white = tiff.first(ifd, 50717).unwrap_or(65535.0);
    let white = if bits < 16 && white <= ((1u32 << bits) - 1) as f64 {
        white * (65535.0 / ((1u32 << bits) - 1) as f64)
    } else {
        white
    };
    let range = (white - black).max(1.0);

    // CFA pattern: 0=R 1=G 2=B. Default RGGB.
    let pattern_vals = tiff.values(ifd, 33422);
    let mut pattern = [0u8, 1, 1, 2];
    if pattern_vals.len() >= 4 {
        for i in 0..4 {
            pattern[i] = pattern_vals[i] as u8;
        }
    }
    let color_at = |x: u32, y: u32| -> u8 { pattern[((y % 2) * 2 + (x % 2)) as usize] };

    // White balance from AsShotNeutral (inverted), green-normalized.
    let neutral = tiff.values(ifd, 50728);
    let mut wb = [1.0f64; 3];
    if neutral.len() >= 3 && neutral.iter().all(|v| *v > 0.0) {
        for i in 0..3 {
            wb[i] = neutral[1] / neutral[i];
        }
    }

    let sample = |x: i64, y: i64| -> f64 {
        let x = x.clamp(0, w as i64 - 1) as usize;
        let y = y.clamp(0, h as i64 - 1) as usize;
        ((raw[y * w as usize + x] as f64 - black) / range).clamp(0.0, 1.0)
    };

    let mut rgb: Vec<u8> = vec![0; total * 3];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let own = color_at(x as u32, y as u32) as usize;
            let mut chan = [0.0f64; 3];
            chan[own] = sample(x, y);
            // Bilinear: average same-color neighbors in 3x3.
            for c in 0..3 {
                if c == own {
                    continue;
                }
                let mut sum = 0.0;
                let mut n = 0.0;
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        if color_at((x + dx).clamp(0, w as i64 - 1) as u32, (y + dy).clamp(0, h as i64 - 1) as u32) as usize == c {
                            sum += sample(x + dx, y + dy);
                            n += 1.0;
                        }
                    }
                }
                chan[c] = if n > 0.0 { sum / n } else { chan[own] };
            }
            let idx = ((y as usize) * (w as usize) + x as usize) * 3;
            for c in 0..3 {
                let v = (chan[c] * wb[c]).clamp(0.0, 1.0);
                rgb[idx + c] = (v.powf(1.0 / 2.2) * 255.0 + 0.5) as u8;
            }
        }
    }

    let img = image::RgbImage::from_raw(w, h, rgb)?;
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some(out.into_inner())
}

/// Largest complete embedded JPEG (preview fallback for
/// compressed RAW). Bounded scan.
fn largest_embedded_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    let mut best: Option<(usize, usize)> = None; // start, len
    let mut i = 0usize;
    while i + 3 < data.len() {
        if data[i] == 0xFF && data[i + 1] == 0xD8 && data[i + 2] == 0xFF {
            // Find EOI.
            let mut j = i + 2;
            let mut end = None;
            while j + 1 < data.len() {
                if data[j] == 0xFF && data[j + 1] == 0xD9 {
                    end = Some(j + 2);
                    break;
                }
                j += 1;
            }
            if let Some(end) = end {
                let len = end - i;
                if len > 8192 && best.map(|(_, bl)| len > bl).unwrap_or(true) {
                    best = Some((i, len));
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    best.map(|(start, len)| data[start..start + len].to_vec())
}

/* ---------------- LibRaw (dynamic, beside this DLL) ---------------- */

mod libraw {
    use super::*;
    use std::ffi::{c_int, c_uint, c_void, CString};
    use std::sync::OnceLock;

    type Data = c_void;

    #[repr(C)]
    struct ProcessedImage {
        kind: c_int, // LIBRAW_IMAGE_BITMAP = 2
        height: u16,
        width: u16,
        colors: u16,
        bits: u16,
        data_size: c_uint,
        data: [u8; 1],
    }

    struct Api {
        init: unsafe extern "C" fn(c_uint) -> *mut Data,
        open_wfile: unsafe extern "C" fn(*mut Data, *const u16) -> c_int,
        unpack: unsafe extern "C" fn(*mut Data) -> c_int,
        dcraw_process: unsafe extern "C" fn(*mut Data) -> c_int,
        make_mem_image:
            unsafe extern "C" fn(*mut Data, *mut c_int) -> *mut ProcessedImage,
        clear_mem: unsafe extern "C" fn(*mut ProcessedImage),
        close: unsafe extern "C" fn(*mut Data),
        get_cam_mul: unsafe extern "C" fn(*mut Data, c_int) -> f32,
        set_user_mul: unsafe extern "C" fn(*mut Data, c_int, f32),
        set_demosaic: unsafe extern "C" fn(*mut Data, c_int),
        set_output_color: unsafe extern "C" fn(*mut Data, c_int),
        set_output_bps: unsafe extern "C" fn(*mut Data, c_int),
    }

    // Function pointers only; each render owns its LibRaw instance.
    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    static API: OnceLock<Option<Api>> = OnceLock::new();

    fn api() -> Option<&'static Api> {
        API.get_or_init(load).as_ref()
    }

    #[cfg(windows)]
    fn load() -> Option<Api> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::{
            GetModuleFileNameW, GetModuleHandleExW, GetProcAddress,
            LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        unsafe {
            // This DLL's own directory: libraw.dll must sit beside it.
            let mut module: windows_sys::Win32::Foundation::HMODULE =
                std::ptr::null_mut();
            let addr = super::viewshelf_plugin_api_version
                as *const c_void;
            let ok = GetModuleHandleExW(
                0x4 | 0x2, // FROM_ADDRESS | UNCHANGED_REFCOUNT
                addr as *const u16,
                &mut module,
            );
            if ok == 0 || module.is_null() {
                return None;
            }
            let mut buf = [0u16; 32768];
            let n = GetModuleFileNameW(
                module,
                buf.as_mut_ptr(),
                buf.len() as u32,
            );
            if n == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..n as usize]);
            let dir = std::path::Path::new(&full).parent()?.to_path_buf();
            let dll_path = dir.join("libraw.dll");
            let wide: Vec<u16> = dll_path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let handle = LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
                    | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal) => {{
                    let cname = CString::new($name).ok()?;
                    let proc =
                        GetProcAddress(handle, cname.as_ptr() as *const u8)?;
                    std::mem::transmute(proc)
                }};
            }
            Some(Api {
                init: sym!("libraw_init"),
                open_wfile: sym!("libraw_open_wfile"),
                unpack: sym!("libraw_unpack"),
                dcraw_process: sym!("libraw_dcraw_process"),
                make_mem_image: sym!("libraw_dcraw_make_mem_image"),
                clear_mem: sym!("libraw_dcraw_clear_mem"),
                close: sym!("libraw_close"),
                get_cam_mul: sym!("libraw_get_cam_mul"),
                set_user_mul: sym!("libraw_set_user_mul"),
                set_demosaic: sym!("libraw_set_demosaic"),
                set_output_color: sym!("libraw_set_output_color"),
                set_output_bps: sym!("libraw_set_output_bps"),
            })
        }
    }

    #[cfg(not(windows))]
    fn load() -> Option<Api> {
        None
    }

    struct Instance<'a> {
        api: &'a Api,
        data: *mut Data,
    }
    impl Drop for Instance<'_> {
        fn drop(&mut self) {
            unsafe { (self.api.close)(self.data) }
        }
    }

    /// Develop one RAW file to JPEG through LibRaw: camera white
    /// balance from the file, per-camera color matrix, sRGB 8-bit
    /// output, AHD demosaic (X-Trans uses its 3-pass path).
    pub fn develop_file(path: &str) -> Option<Vec<u8>> {
        let api = api()?;
        let data = unsafe { (api.init)(0) };
        if data.is_null() {
            return None;
        }
        let inst = Instance { api, data };
        // Wide path: Korean filenames must survive.
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        if unsafe { (api.open_wfile)(data, wide.as_ptr()) } != 0 {
            return None;
        }
        // Camera WB: cam_mul recorded in the file becomes user_mul
        // (the C API has no use_camera_wb setter). Zero entries
        // (second green on 3-color bodies) keep LibRaw defaults.
        for i in 0..4 {
            let mul = unsafe { (api.get_cam_mul)(data, i) };
            if mul > 0.0 && mul.is_finite() {
                unsafe { (api.set_user_mul)(data, i, mul) };
            }
        }
        unsafe {
            (api.set_demosaic)(data, 3);
            (api.set_output_color)(data, 1); // sRGB
            (api.set_output_bps)(data, 8);
        }
        if unsafe { (api.unpack)(data) } != 0 {
            return None;
        }
        if unsafe { (api.dcraw_process)(data) } != 0 {
            return None;
        }
        let mut err: c_int = 0;
        let img = unsafe { (api.make_mem_image)(data, &mut err) };
        if img.is_null() {
            return None;
        }
        let result = (|| {
            let (w, h, colors, bits) = unsafe {
                ((*img).width as u32, (*img).height as u32,
                 (*img).colors as usize, (*img).bits)
            };
            if w < 16 || h < 16 || bits != 8 || !(1..=4).contains(&colors) {
                return None;
            }
            if (w as u64) * (h as u64) > 120_000_000 {
                return None;
            }
            let need = (w as usize) * (h as usize) * colors;
            if (unsafe { (*img).data_size } as usize) < need {
                return None;
            }
            let pixels = unsafe {
                std::slice::from_raw_parts((*img).data.as_ptr(), need)
            };
            let rgb: Vec<u8> = match colors {
                3 => pixels.to_vec(),
                1 => pixels.iter().flat_map(|&v| [v, v, v]).collect(),
                _ => pixels
                    .chunks_exact(colors)
                    .flat_map(|c| [c[0], c[1], c[2]])
                    .collect(),
            };
            let image = image::RgbImage::from_raw(w, h, rgb)?;
            let mut out = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image)
                .write_to(&mut out, image::ImageFormat::Jpeg)
                .ok()?;
            Some(out.into_inner())
        })();
        unsafe { (api.clear_mem)(img) };
        drop(inst);
        result
    }
}
