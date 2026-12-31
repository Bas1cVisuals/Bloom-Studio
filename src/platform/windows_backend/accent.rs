use anyhow::{Context, Result};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_VALUE_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

const DWM_SUBKEY: &str = "Software\\Microsoft\\Windows\\DWM";

#[derive(Debug, Clone, Copy)]
struct SavedDwmAccent {
    accent_color: Option<u32>,
    colorization_color: Option<u32>,
    color_prevalence: Option<u32>,
}

static SAVED_ACCENT: OnceLock<Mutex<Option<SavedDwmAccent>>> = OnceLock::new();

fn saved_slot() -> &'static Mutex<Option<SavedDwmAccent>> {
    SAVED_ACCENT.get_or_init(|| Mutex::new(None))
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Converts `(r, g, b)` to Windows DWM `AccentColor` DWORD layout (`0xFFBBGGRR`).
pub fn rgb_to_dwm_abgr(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

/// Converts `(r, g, b)` to Windows DWM `ColorizationColor` DWORD layout (`0xC4RRGGBB`).
pub fn rgb_to_dwm_argb(r: u8, g: u8, b: u8) -> u32 {
    0xC400_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Extracts a vibrant dominant RGB color from an image file via a fast 32x32 sample.
/// Returns `None` if the image cannot be opened or has no usable pixels.
pub fn sample_dominant_rgb(path: &Path) -> Option<(u8, u8, u8)> {
    let img = image::open(path).ok()?;
    let small = img
        .resize_exact(32, 32, image::imageops::FilterType::Triangle)
        .to_rgb8();

    // Weight colorful mid-tone pixels heavily so dark letterboxes and blown highlights don't dominate.
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut total_w = 0.0f64;

    let mut fallback_r = 0.0f64;
    let mut fallback_g = 0.0f64;
    let mut fallback_b = 0.0f64;
    let mut count = 0.0f64;

    for px in small.pixels() {
        let r = px[0] as f64;
        let g = px[1] as f64;
        let b = px[2] as f64;
        fallback_r += r;
        fallback_g += g;
        fallback_b += b;
        count += 1.0;

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        let sat = if max_c > 0.0 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };
        if (0.12..=0.90).contains(&luma) && sat >= 0.15 {
            let w = sat * sat * (1.0 - (luma - 0.5).abs() * 1.4).max(0.2);
            sum_r += r * w;
            sum_g += g * w;
            sum_b += b * w;
            total_w += w;
        }
    }

    if total_w > 0.01 {
        Some((
            (sum_r / total_w).clamp(0.0, 255.0).round() as u8,
            (sum_g / total_w).clamp(0.0, 255.0).round() as u8,
            (sum_b / total_w).clamp(0.0, 255.0).round() as u8,
        ))
    } else if count > 0.0 {
        Some((
            (fallback_r / count).clamp(0.0, 255.0).round() as u8,
            (fallback_g / count).clamp(0.0, 255.0).round() as u8,
            (fallback_b / count).clamp(0.0, 255.0).round() as u8,
        ))
    } else {
        None
    }
}

unsafe fn query_dword(hkey: HKEY, name: &str) -> Option<u32> {
    let wname = wide_null(name);
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut ty = REG_VALUE_TYPE(0);
    let status = RegQueryValueExW(
        hkey,
        PCWSTR(wname.as_ptr()),
        None,
        Some(&mut ty),
        Some(&mut val as *mut u32 as *mut u8),
        Some(&mut size),
    );
    if status.is_ok() && ty == REG_DWORD && size == 4 {
        Some(val)
    } else {
        None
    }
}

unsafe fn set_dword(hkey: HKEY, name: &str, value: u32) -> Result<()> {
    let wname = wide_null(name);
    let bytes = value.to_le_bytes();
    RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), 0, REG_DWORD, Some(&bytes))
        .ok()
        .with_context(|| format!("Failed to write DWM registry value {name}"))
}

unsafe fn delete_value_if_exists(hkey: HKEY, name: &str) {
    let wname = wide_null(name);
    let _ = RegDeleteValueW(hkey, PCWSTR(wname.as_ptr()));
}

unsafe fn broadcast_color_change() {
    let topic = wide_null("ImmersiveColorSet");
    let _ = SendMessageTimeoutW(
        HWND_BROADCAST,
        WM_SETTINGCHANGE,
        WPARAM(0),
        LPARAM(topic.as_ptr() as isize),
        SMTO_ABORTIFHUNG,
        100,
        None,
    );
}

/// Applies the given RGB color as the Windows accent color under HKCU (no admin required).
/// Snapshots the user's previous values once so `restore_windows_accent()` can revert cleanly.
pub fn apply_windows_accent_rgb(r: u8, g: u8, b: u8) -> Result<()> {
    let subkey = wide_null(DWM_SUBKEY);
    unsafe {
        if let Ok(mut guard) = saved_slot().lock() {
            if guard.is_none() {
                let mut read_key = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey.as_ptr()),
                    0,
                    KEY_READ,
                    &mut read_key,
                )
                .is_ok()
                {
                    *guard = Some(SavedDwmAccent {
                        accent_color: query_dword(read_key, "AccentColor"),
                        colorization_color: query_dword(read_key, "ColorizationColor"),
                        color_prevalence: query_dword(read_key, "ColorPrevalence"),
                    });
                    let _ = RegCloseKey(read_key);
                }
            }
        }

        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .ok()
        .context("Cannot open HKCU\\Software\\Microsoft\\Windows\\DWM")?;

        let r1 = set_dword(hkey, "AccentColor", rgb_to_dwm_abgr(r, g, b));
        let r2 = set_dword(hkey, "ColorizationColor", rgb_to_dwm_argb(r, g, b));
        let r3 = set_dword(hkey, "ColorPrevalence", 1);
        let _ = RegCloseKey(hkey);
        r1?;
        r2?;
        r3?;
        broadcast_color_change();
    }
    Ok(())
}

/// Restores the Windows accent settings captured before Bloom Studio modified them.
pub fn restore_windows_accent() {
    let saved = match saved_slot().lock() {
        Ok(mut guard) => guard.take(),
        Err(_) => None,
    };
    let Some(prev) = saved else {
        return;
    };
    let subkey = wide_null(DWM_SUBKEY);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .is_ok()
        {
            match prev.accent_color {
                Some(v) => {
                    let _ = set_dword(hkey, "AccentColor", v);
                }
                None => delete_value_if_exists(hkey, "AccentColor"),
            }
            match prev.colorization_color {
                Some(v) => {
                    let _ = set_dword(hkey, "ColorizationColor", v);
                }
                None => delete_value_if_exists(hkey, "ColorizationColor"),
            }
            match prev.color_prevalence {
                Some(v) => {
                    let _ = set_dword(hkey, "ColorPrevalence", v);
                }
                None => delete_value_if_exists(hkey, "ColorPrevalence"),
            }
            let _ = RegCloseKey(hkey);
            broadcast_color_change();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwm_color_packing_matches_windows_layouts() {
        assert_eq!(rgb_to_dwm_abgr(0x12, 0x34, 0x56), 0xFF56_3412);
        assert_eq!(rgb_to_dwm_argb(0x12, 0x34, 0x56), 0xC412_3456);
    }

    #[test]
    fn samples_dominant_vibrant_color_from_image() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("bloom_accent_test_{now}.png"));
        let mut img = image::RgbImage::from_pixel(32, 32, image::Rgb([12, 12, 14]));
        for y in 4..28 {
            for x in 4..28 {
                img.put_pixel(x, y, image::Rgb([22, 190, 165]));
            }
        }
        img.save(&path).unwrap();
        let rgb = sample_dominant_rgb(&path).expect("should sample color");
        let _ = std::fs::remove_file(&path);
        assert!(rgb.1 > 160 && rgb.2 > 140 && rgb.0 < 60, "got {rgb:?}");
    }
}
