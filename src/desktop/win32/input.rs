//! The strip and the pane share a DirectComposition window. HTTRANSPARENT
//! alone cannot guarantee hit testing through to another process.
use super::*;

const INPUT_STYLES: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;

pub(super) unsafe fn set_style(h: HWND, passive: bool, open: bool) -> bool {
    let flags = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    let base = flags & !INPUT_STYLES;
    let desired = if !passive {
        base
    } else if open {
        base | WS_EX_LAYERED
    } else {
        base | INPUT_STYLES
    };
    if flags == desired {
        return false;
    }
    // Reset the layer before switching between SetLayeredWindowAttributes
    // (whole strip) and UpdateLayeredWindow (only the pane accepts input).
    if flags & WS_EX_LAYERED != 0 && desired & WS_EX_LAYERED != 0 {
        SetWindowLongW(h, GWL_EXSTYLE, base as i32);
    }
    SetWindowLongW(h, GWL_EXSTYLE, desired as i32);
    if passive && !open && SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA) == 0 {
        // Keep the strip visible if the desktop cannot initialize a layer.
        SetWindowLongW(h, GWL_EXSTYLE, (base | WS_EX_TRANSPARENT) as i32);
    }
    true
}

type Rect = (i32, i32, i32, i32);

// DirectComposition still paints the entire scene. The native bitmap underneath
// needs just one unit of alpha inside the pane for Windows to route clicks there.
fn mask((x, y, w, h): Rect, (px, py, pw, ph): Rect) -> Option<Vec<u32>> {
    let left = (px - x).max(0);
    let right = (px + pw - x).min(w);
    let top = (py - y).max(0);
    let bottom = (py + ph - y).min(h);
    if left >= right || top >= bottom {
        return None;
    }
    let count = (w as usize).checked_mul(h as usize)?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).ok()?;
    pixels.resize(count, 0);
    for row in top..bottom {
        let start = row as usize * w as usize;
        pixels[start + left as usize..start + right as usize].fill(1 << 24);
    }
    Some(pixels)
}

pub(super) unsafe fn mask_pane(h: HWND, pane: Rect) {
    let flags = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if flags & INPUT_STYLES != WS_EX_LAYERED {
        return;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(h, &mut r) != 0 {
        let w = r.right - r.left;
        let height = r.bottom - r.top;
        if let Some(pixels) = mask((r.left, r.top, w, height), pane)
            && apply(h, w, height, &pixels)
        {
            return;
        }
    }
    // Keep the tray-opened controls usable even if GDI is out of resources.
    SetWindowLongW(h, GWL_EXSTYLE, (flags & !WS_EX_LAYERED) as i32);
}

unsafe fn apply(h: HWND, width: i32, height: i32, pixels: &[u32]) -> bool {
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return false;
    }
    let bitmap = CreateBitmap(width, height, 1, 32, pixels.as_ptr().cast());
    let mut ok = false;
    if !bitmap.is_null() {
        let old = SelectObject(dc, bitmap);
        if !old.is_null() {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            // Pass the size even on the first update after a style change.
            // The window may already be sized while its new layer is empty.
            ok = UpdateLayeredWindow(
                h,
                null_mut(),
                null(),
                &SIZE {
                    cx: width,
                    cy: height,
                },
                dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
            SelectObject(dc, old);
        }
        DeleteObject(bitmap);
    }
    DeleteDC(dc);
    ok
}

#[test]
fn only_the_clipped_pane_accepts_input_on_offset_screens() {
    let window = (-1200, -20, 6, 5);
    for pane in [(-1199, -18, 3, 3), (-1203, -22, 5, 5), (-1196, -17, 8, 4)] {
        let pixels = mask(window, pane).unwrap();
        for (i, alpha) in pixels.into_iter().enumerate() {
            let p = (
                window.0 + i as i32 % window.2,
                window.1 + i as i32 / window.2,
            );
            assert_eq!(alpha != 0, inside(p, pane));
        }
    }
    assert!(mask(window, (0, 0, 1, 1)).is_none());
}

#[test]
fn switching_between_bar_and_panel_resets_the_native_layer() {
    unsafe {
        // A hidden window exercises the actual Win32 APIs without taking focus.
        let base = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let h = CreateWindowExW(
            base,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            10,
            10,
            80,
            60,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!h.is_null());
        let style = || GetWindowLongW(h, GWL_EXSTYLE) as u32;
        for _ in 0..2 {
            assert!(set_style(h, true, false));
            assert_eq!(style() & INPUT_STYLES, INPUT_STYLES);
            assert!(!set_style(h, true, false));
            assert!(set_style(h, true, true));
            mask_pane(h, (10, 30, 60, 36));
            assert_eq!(style() & INPUT_STYLES, WS_EX_LAYERED);
        }
        assert!(set_style(h, false, false));
        assert_eq!(style() & (base | INPUT_STYLES), base);
        DestroyWindow(h);
    }
}
