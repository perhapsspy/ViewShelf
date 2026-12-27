//! ViewShelf PDF plugin (v2.8.0, API v1): renders PDF pages to
//! JPEG through pdfium.dll shipped beside this DLL in plugins/.
//! pdfium is loaded dynamically (never linked), from this DLL's
//! own directory only, so the plugin zip stays self-contained
//! and a missing pdfium.dll fails cleanly.

use std::ffi::{c_char, c_int, c_void, CString};
use std::io::Cursor;
use std::sync::OnceLock;

const KIND: &[u8] = b"pdf\0";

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
    let Some(path) = path_from(ptr, len) else { return -1 };
    pdfium::page_count(&path).unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn viewshelf_plugin_render(
    ptr: *const u8,
    len: usize,
    page: u32,
    out: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if out.is_null() || out_len.is_null() {
        return 1;
    }
    let Some(path) = path_from(ptr, len) else { return 1 };
    match pdfium::render_page(&path, page) {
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

mod pdfium {
    use super::*;

    type FpdfDocument = *mut c_void;
    type FpdfPage = *mut c_void;
    type FpdfBitmap = *mut c_void;

    struct Api {
        load_document: unsafe extern "C" fn(*const c_char, *const c_char) -> FpdfDocument,
        close_document: unsafe extern "C" fn(FpdfDocument),
        get_page_count: unsafe extern "C" fn(FpdfDocument) -> c_int,
        load_page: unsafe extern "C" fn(FpdfDocument, c_int) -> FpdfPage,
        close_page: unsafe extern "C" fn(FpdfPage),
        get_page_width: unsafe extern "C" fn(FpdfPage) -> f64,
        get_page_height: unsafe extern "C" fn(FpdfPage) -> f64,
        bitmap_create: unsafe extern "C" fn(c_int, c_int, c_int) -> FpdfBitmap,
        bitmap_destroy: unsafe extern "C" fn(FpdfBitmap),
        bitmap_fill_rect:
            unsafe extern "C" fn(FpdfBitmap, c_int, c_int, c_int, c_int, u32),
        bitmap_get_buffer: unsafe extern "C" fn(FpdfBitmap) -> *mut c_void,
        bitmap_get_stride: unsafe extern "C" fn(FpdfBitmap) -> c_int,
        render_page_bitmap: unsafe extern "C" fn(
            FpdfBitmap,
            FpdfPage,
            c_int,
            c_int,
            c_int,
            c_int,
            c_int,
            c_int,
        ),
    }

    // pdfium calls are serialized by the host per plugin, and
    // InitLibrary runs once here.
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
            GetModuleFileNameW, GetProcAddress, LoadLibraryExW,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        unsafe {
            // This DLL's own directory: pdfium.dll must sit beside it.
            let mut buf = [0u16; 32768];
            let n = GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32);
            // GetModuleFileNameW(null) is the exe; find our module via
            // a known export address instead.
            let _ = n;
            let mut module: windows_sys::Win32::Foundation::HMODULE = std::ptr::null_mut();
            let addr = viewshelf_plugin_api_version as usize as *const c_void;
            let ok = windows_sys::Win32::System::LibraryLoader::GetModuleHandleExW(
                0x4 | 0x2, // FROM_ADDRESS | UNCHANGED_REFCOUNT
                addr as *const u16,
                &mut module,
            );
            if ok == 0 || module.is_null() {
                return None;
            }
            let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32);
            if n == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..n as usize]);
            let dir = std::path::Path::new(&full).parent()?.to_path_buf();
            let pdfium_path = dir.join("pdfium.dll");
            let wide: Vec<u16> = pdfium_path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let handle = LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal) => {{
                    let cname = CString::new($name).ok()?;
                    let proc = GetProcAddress(handle, cname.as_ptr() as *const u8)?;
                    std::mem::transmute(proc)
                }};
            }
            let init: unsafe extern "C" fn() = sym!("FPDF_InitLibrary");
            init();
            Some(Api {
                load_document: sym!("FPDF_LoadDocument"),
                close_document: sym!("FPDF_CloseDocument"),
                get_page_count: sym!("FPDF_GetPageCount"),
                load_page: sym!("FPDF_LoadPage"),
                close_page: sym!("FPDF_ClosePage"),
                get_page_width: sym!("FPDF_GetPageWidth"),
                get_page_height: sym!("FPDF_GetPageHeight"),
                bitmap_create: sym!("FPDFBitmap_Create"),
                bitmap_destroy: sym!("FPDFBitmap_Destroy"),
                bitmap_fill_rect: sym!("FPDFBitmap_FillRect"),
                bitmap_get_buffer: sym!("FPDFBitmap_GetBuffer"),
                bitmap_get_stride: sym!("FPDFBitmap_GetStride"),
                render_page_bitmap: sym!("FPDF_RenderPageBitmap"),
            })
        }
    }

    #[cfg(not(windows))]
    fn load() -> Option<Api> {
        None
    }

    struct Doc<'a> {
        api: &'a Api,
        doc: FpdfDocument,
    }
    impl Drop for Doc<'_> {
        fn drop(&mut self) {
            unsafe { (self.api.close_document)(self.doc) }
        }
    }

    fn open(path: &str) -> Option<Doc<'static>> {
        let api = api()?;
        let cpath = CString::new(path).ok()?;
        let doc = unsafe { (api.load_document)(cpath.as_ptr(), std::ptr::null()) };
        if doc.is_null() {
            return None;
        }
        Some(Doc { api, doc })
    }

    pub fn page_count(path: &str) -> Option<i32> {
        let doc = open(path)?;
        let n = unsafe { (doc.api.get_page_count)(doc.doc) };
        if n <= 0 {
            None
        } else {
            Some(n)
        }
    }

    pub fn render_page(path: &str, page: u32) -> Option<Vec<u8>> {
        let doc = open(path)?;
        let api = doc.api;
        let count = unsafe { (api.get_page_count)(doc.doc) };
        if page as i32 >= count {
            return None;
        }
        let fpage = unsafe { (api.load_page)(doc.doc, page as c_int) };
        if fpage.is_null() {
            return None;
        }
        let result = (|| {
            let pw = unsafe { (api.get_page_width)(fpage) };
            let ph = unsafe { (api.get_page_height)(fpage) };
            if pw <= 0.0 || ph <= 0.0 {
                return None;
            }
            // Target ~2000px on the long side, capped.
            let scale = (2000.0 / pw.max(ph)).clamp(0.2, 4.0);
            let w = ((pw * scale).round() as i32).clamp(16, 4000);
            let h = ((ph * scale).round() as i32).clamp(16, 4000);
            if (w as i64) * (h as i64) > 16_000_000 {
                return None;
            }
            let bitmap = unsafe { (api.bitmap_create)(w, h, 1) };
            if bitmap.is_null() {
                return None;
            }
            let out = (|| {
                unsafe {
                    (api.bitmap_fill_rect)(bitmap, 0, 0, w, h, 0xFFFF_FFFF);
                    // flags: FPDF_ANNOT(1) | FPDF_LCD_TEXT(2) off; use 0
                    // plus FPDF_PRINTING? Plain render is fine.
                    (api.render_page_bitmap)(bitmap, fpage, 0, 0, w, h, 0, 0);
                    let stride = (api.bitmap_get_stride)(bitmap) as usize;
                    let buffer = (api.bitmap_get_buffer)(bitmap) as *const u8;
                    if buffer.is_null() || stride < (w as usize) * 4 {
                        return None;
                    }
                    let mut rgb = vec![0u8; (w as usize) * (h as usize) * 3];
                    for y in 0..h as usize {
                        let row = std::slice::from_raw_parts(
                            buffer.add(y * stride),
                            (w as usize) * 4,
                        );
                        for x in 0..w as usize {
                            // pdfium BGRA -> RGB
                            rgb[(y * w as usize + x) * 3] = row[x * 4 + 2];
                            rgb[(y * w as usize + x) * 3 + 1] = row[x * 4 + 1];
                            rgb[(y * w as usize + x) * 3 + 2] = row[x * 4];
                        }
                    }
                    let img = image::RgbImage::from_raw(w as u32, h as u32, rgb)?;
                    let mut cursor = Cursor::new(Vec::new());
                    image::DynamicImage::ImageRgb8(img)
                        .write_to(&mut cursor, image::ImageFormat::Jpeg)
                        .ok()?;
                    Some(cursor.into_inner())
                }
            })();
            unsafe { (api.bitmap_destroy)(bitmap) };
            out
        })();
        unsafe { (api.close_page)(fpage) };
        result
    }
}
