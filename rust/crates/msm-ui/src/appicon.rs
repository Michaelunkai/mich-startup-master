//! Own-icon extraction for an application's executable (tray icon for quiet apps).
//! The fingerprint is an FNV-1a hash of the 32-bit pixels of the small icon, so tests can tell a real
//! application icon from the generic Windows "default executable" icon.

use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Fingerprint of icon `index` of `path` (small size); None when the file has no such icon.
pub fn icon_fingerprint_at(path: &str, index: i32) -> Option<u64> {
    unsafe {
        let name = wide(path);
        let mut small = HICON::default();
        let count = ExtractIconExW(PCWSTR(name.as_ptr()), index, None, Some(&mut small), 1);
        if count == 0 || small.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let mut hash: Option<u64> = None;
        if GetIconInfo(small, &mut info).is_ok() {
            let mut bitmap = BITMAP::default();
            let got = GetObjectW(HGDIOBJ(info.hbmColor.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bitmap as *mut _ as *mut _));
            if got != 0 && bitmap.bmWidth > 0 && bitmap.bmHeight > 0 {
                let (w, h) = (bitmap.bmWidth, bitmap.bmHeight);
                let mut header = BITMAPINFO::default();
                header.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                };
                let mut pixels = vec![0u8; (w * h * 4) as usize];
                let hdc = GetDC(None);
                let lines = GetDIBits(hdc, info.hbmColor, 0, h as u32, Some(pixels.as_mut_ptr() as *mut _), &mut header, DIB_RGB_COLORS);
                ReleaseDC(None, hdc);
                if lines != 0 {
                    let mut value: u64 = 0xcbf29ce484222325;
                    for byte in &pixels {
                        value ^= *byte as u64;
                        value = value.wrapping_mul(0x100000001b3);
                    }
                    hash = Some(value);
                }
            }
            let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
            let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        }
        let _ = DestroyIcon(small);
        hash
    }
}

pub fn icon_fingerprint(exe_path: &str) -> Option<u64> {
    icon_fingerprint_at(exe_path, 0)
}

/// Fingerprint of the generic Windows executable icon (shell32.dll icon 2).
pub fn default_icon_fingerprint() -> Option<u64> {
    icon_fingerprint_at(r"C:\Windows\System32\shell32.dll", 2)
}

pub fn is_default_icon(fingerprint: u64) -> bool {
    default_icon_fingerprint() == Some(fingerprint)
}

/// Self-test fixture: real application icons are extracted, differ from each other and are not the default one.
pub fn run() -> Result<u32, String> {
    let notepad = icon_fingerprint(r"C:\Windows\System32\notepad.exe").ok_or("notepad has no icon")?;
    let explorer = icon_fingerprint(r"C:\Windows\explorer.exe").ok_or("explorer has no icon")?;
    let default = default_icon_fingerprint().ok_or("default icon missing")?;
    let mut checks = 0u32;
    let mut require = |condition: bool, text: &str| -> Result<(), String> {
        checks += 1;
        if condition { Ok(()) } else { Err(format!("appicon check {} failed: {}", checks, text)) }
    };
    require(!is_default_icon(notepad), "notepad icon is the default icon")?;
    require(!is_default_icon(explorer), "explorer icon is the default icon")?;
    require(notepad != explorer, "notepad and explorer share one icon")?;
    require(notepad != default, "notepad equals default")?;
    require(icon_fingerprint(r"C:\definitely\missing\nothing.exe").is_none(), "missing file has an icon")?;
    Ok(checks)
}
