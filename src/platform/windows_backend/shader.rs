use crate::config::{
    parse_hex_rgb, AccentMode, AppConfig, ClockColorMode, ClockConfig, ClockStyle, ColonMode,
    ShaderParams,
};
use crate::platform::windows_backend::player::{
    consume_waitable_slot, create_d3d11_device, create_host_window, create_swap_chain,
    is_dxgi_device_lost_hr, DCompState, OwnedHwnd,
};
use crate::platform::windows_backend::{attach_to_desktop, DesktopHost, OwnedHandle};
use crate::platform::{MonitorInfo, TickOutcome};
use anyhow::{Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageBuffer, Rgb};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;
use windows::core::PCSTR;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_MAP_WRITE_DISCARD, D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGISwapChain1, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT, DXGI_PRESENT_DO_NOT_WAIT,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    EnumFontFamiliesExW, ExtTextOutW, GetDC, GetTextExtentPoint32W, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, ENUMLOGFONTEXW,
    FF_DONTCARE, LOGFONTW, OUT_TT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

#[derive(Debug, Clone, Copy)]
pub struct BuiltinShader {
    pub id: &'static str,
    pub name: &'static str,
    pub thumb_file: &'static str,
    pub preview_time: f32,
}

pub const BUILTIN_SHADERS: &[BuiltinShader] = &[
    BuiltinShader {
        id: "aurora_silk",
        name: "Aurora Silk",
        thumb_file: "shader_aurora_silk_v2.jpg",
        preview_time: 12.5,
    },
    BuiltinShader {
        id: "liquid_glass",
        name: "Liquid Glass",
        thumb_file: "shader_liquid_glass_v1.jpg",
        preview_time: 8.4,
    },
    BuiltinShader {
        id: "plasma_orchid",
        name: "Plasma Orchid",
        thumb_file: "shader_plasma_orchid_v1.jpg",
        preview_time: 11.0,
    },
    BuiltinShader {
        id: "topo_dark",
        name: "Topography Dark",
        thumb_file: "shader_topo_dark_v1.jpg",
        preview_time: 5.5,
    },
    BuiltinShader {
        id: "topo_mono",
        name: "Topography Mono",
        thumb_file: "shader_topo_mono_v1.jpg",
        preview_time: 5.2,
    },
    BuiltinShader {
        id: "topo_amber",
        name: "Amber Topo",
        thumb_file: "shader_topo_amber_v1.jpg",
        preview_time: 6.4,
    },
    BuiltinShader {
        id: "ink_topo",
        name: "Ink Topo",
        thumb_file: "shader_ink_topo_v2.jpg",
        preview_time: 4.0,
    },
    BuiltinShader {
        id: "signal_scanlines",
        name: "Signal Scanlines",
        thumb_file: "shader_signal_scanlines_v1.jpg",
        preview_time: 4.8,
    },
    BuiltinShader {
        id: "dot_matrix",
        name: "Dot Matrix Flow",
        thumb_file: "shader_dot_matrix_v2.jpg",
        preview_time: 3.6,
    },
    BuiltinShader {
        id: "bayer_dither",
        name: "Bayer Dither",
        thumb_file: "shader_bayer_dither_v1.jpg",
        preview_time: 5.0,
    },
    BuiltinShader {
        id: "swiss_halftone",
        name: "Swiss Halftone",
        thumb_file: "shader_swiss_halftone_v2.jpg",
        preview_time: 4.5,
    },
    BuiltinShader {
        id: "satin_glass",
        name: "Satin Glass",
        thumb_file: "shader_satin_glass_v3.jpg",
        preview_time: 3.5,
    },
];

pub fn find_builtin_shader(id: &str) -> Option<&'static BuiltinShader> {
    BUILTIN_SHADERS.iter().find(|s| s.id == id)
}

fn shared_shader_epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

pub fn accent_rgb(accent: AccentMode) -> [f32; 3] {
    match accent {
        AccentMode::Teal => [0.18, 0.83, 0.75],
        AccentMode::Mono => [0.85, 0.87, 0.90],
        AccentMode::Indigo => [0.48, 0.52, 0.98],
        AccentMode::Amber => [0.96, 0.65, 0.14],
        AccentMode::Rose => [0.96, 0.36, 0.52],
    }
}

pub(crate) fn local_clock_vec4() -> [f32; 4] {
    let st = unsafe { GetLocalTime() };
    [
        st.wHour as f32,
        st.wMinute as f32,
        st.wSecond as f32,
        st.wMilliseconds as f32 / 1000.0,
    ]
}

fn clock_color_index(mode: ClockColorMode) -> f32 {
    match mode {
        ClockColorMode::White => 0.0,
        ClockColorMode::Accent => 1.0,
        ClockColorMode::Warm => 2.0,
        ClockColorMode::Dark => 3.0,
        ClockColorMode::Custom => 4.0,
    }
}

fn clock_style_index(style: ClockStyle) -> f32 {
    match style {
        ClockStyle::Quartz => 0.0,
        ClockStyle::Tube => 1.0,
        ClockStyle::Matrix => 2.0,
        ClockStyle::Analog => 3.0,
        ClockStyle::Font => 4.0,
    }
}

const FONT_GLYPHS: &[char; 11] = &['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':'];
const FONT_CELL_W: u32 = 128;
const FONT_CELL_H: u32 = 160;
const FONT_ATLAS_W: u32 = FONT_CELL_W * (FONT_GLYPHS.len() as u32);
const FONT_ATLAS_H: u32 = FONT_CELL_H;

fn to_wide_fixed<const N: usize>(s: &str) -> [u16; N] {
    let mut buf = [0u16; N];
    for (i, u) in OsStr::new(s).encode_wide().take(N - 1).enumerate() {
        buf[i] = u;
    }
    buf
}

extern "system" fn enum_font_cb(
    lpelfe: *const LOGFONTW,
    _lpntme: *const windows::Win32::Graphics::Gdi::TEXTMETRICW,
    font_type: u32,
    lparam: LPARAM,
) -> i32 {
    // Keep only scalable TrueType / outline fonts (skip raster bitmap fonts).
    if font_type & 0x0004 == 0 {
        return 1;
    }
    unsafe {
        let ex = lpelfe as *const ENUMLOGFONTEXW;
        let name_slice = &(*ex).elfFullName;
        let raw = &(*lpelfe).lfFaceName;
        let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        let name = String::from_utf16_lossy(&raw[..len]).trim().to_string();
        let _ = name_slice;
        if !name.is_empty() && !name.starts_with('@') {
            let set = &mut *(lparam.0 as *mut BTreeSet<String>);
            set.insert(name);
        }
    }
    1
}

/// Returns a sorted, deduplicated list of installed scalable system font families.
pub fn enumerate_system_fonts() -> Vec<String> {
    static FONTS: OnceLock<Vec<String>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut set = BTreeSet::<String>::new();
            unsafe {
                let screen_dc = GetDC(HWND::default());
                if !screen_dc.is_invalid() {
                    let lf = LOGFONTW {
                        lfCharSet: DEFAULT_CHARSET,
                        ..Default::default()
                    };
                    let _ = EnumFontFamiliesExW(
                        screen_dc,
                        &lf,
                        Some(enum_font_cb),
                        LPARAM(&mut set as *mut BTreeSet<String> as isize),
                        0,
                    );
                    let _ = ReleaseDC(HWND::default(), screen_dc);
                }
            }
            if set.is_empty() {
                vec![
                    "Segoe UI".to_string(),
                    "Consolas".to_string(),
                    "Arial".to_string(),
                ]
            } else {
                set.into_iter().collect()
            }
        })
        .clone()
}

pub(crate) struct FontAtlas {
    pub(crate) key: (String, u16),
    pub(crate) srv: ID3D11ShaderResourceView,
    pub(crate) sampler: ID3D11SamplerState,
    // Normalized advance widths for glyphs 0..9 and ':' plus [2].w = cap_height / FONT_CELL_H
    pub(crate) adv: [[f32; 4]; 3],
}

pub(crate) fn build_font_atlas(device: &ID3D11Device, family: &str, weight: u16) -> Result<FontAtlas> {
    let clean_family = crate::config::sanitize_font_family(family);
    let clean_weight = ((weight.clamp(100, 900) + 50) / 100) * 100;
    let w = FONT_ATLAS_W as usize;
    let h = FONT_ATLAS_H as usize;
    let cw = FONT_CELL_W as usize;
    let ch_px = FONT_CELL_H as usize;

    let mut r8 = vec![0u8; w * h];
    let mut adv_px = [cw as f32 * 0.56; 11];
    let mut global_min_y = ch_px;
    let mut global_max_y = 0usize;

    unsafe {
        let screen_dc = GetDC(HWND::default());
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            if !screen_dc.is_invalid() {
                let _ = ReleaseDC(HWND::default(), screen_dc);
            }
            anyhow::bail!("CreateCompatibleDC failed");
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        if hbmp.is_invalid() || bits.is_null() {
            let _ = DeleteDC(mem_dc);
            if !screen_dc.is_invalid() {
                let _ = ReleaseDC(HWND::default(), screen_dc);
            }
            anyhow::bail!("CreateDIBSection failed");
        }
        let old_bmp = SelectObject(mem_dc, hbmp);
        std::ptr::write_bytes(bits as *mut u8, 0, w * h * 4);

        let face = to_wide_fixed::<32>(&clean_family);
        let hfont = CreateFontW(
            -120,
            0,
            0,
            0,
            clean_weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_TT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            ANTIALIASED_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            windows::core::PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(mem_dc, hfont);
        let _ = SetBkMode(mem_dc, TRANSPARENT);
        let _ = SetTextColor(mem_dc, COLORREF(0x00FF_FFFF));

        let px_slice = std::slice::from_raw_parts(bits as *const u8, w * h * 4);
        // Temporary single-cell scratch buffer to center ink accurately per glyph.
        for (idx, &glyph) in FONT_GLYPHS.iter().enumerate() {
            let utf16 = [glyph as u16, 0u16];
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(mem_dc, &utf16[..1], &mut sz);
            let cell_x = idx * cw;
            let draw_x = cell_x as i32 + ((cw as i32 - sz.cx) / 2);
            let draw_y = (ch_px as i32 - sz.cy) / 2;
            let _ = ExtTextOutW(
                mem_dc,
                draw_x,
                draw_y,
                Default::default(),
                None,
                windows::core::PCWSTR(utf16.as_ptr()),
                1,
                None,
            );

            // Detect real ink bounding box inside this cell (ignoring antialias floor noise).
            let mut min_x = cw;
            let mut max_x = 0usize;
            for y in 0..ch_px {
                for x in 0..cw {
                    let g = px_slice[(y * w + (cell_x + x)) * 4 + 1];
                    if g > 12 {
                        if x < min_x { min_x = x; }
                        if x > max_x { max_x = x; }
                        if idx < 10 {
                            if y < global_min_y { global_min_y = y; }
                            if y > global_max_y { global_max_y = y; }
                        }
                    }
                }
            }
            if max_x >= min_x {
                let ink_w = (max_x - min_x + 1) as f32;
                let ink_cx = (min_x + max_x) as f32 * 0.5;
                let shift_x = ((cw as f32 * 0.5) - ink_cx).round() as isize;
                for y in 0..ch_px {
                    for x in 0..cw {
                        let sx = x as isize - shift_x;
                        let val = if sx >= 0 && (sx as usize) < cw {
                            px_slice[(y * w + (cell_x + sx as usize)) * 4 + 1]
                        } else {
                            0
                        };
                        r8[y * w + (cell_x + x)] = val;
                    }
                }
                adv_px[idx] = if idx == 10 {
                    ink_w.max(cw as f32 * 0.14)
                } else {
                    ink_w.max(cw as f32 * 0.24)
                };
            }
        }

        // Recenter vertically across all digits 0..9 using shared cap height.
        let cap_h = if global_max_y > global_min_y {
            (global_max_y - global_min_y + 1) as f32
        } else {
            ch_px as f32 * 0.65
        };
        let ink_cy = if global_max_y > global_min_y {
            (global_min_y + global_max_y) as f32 * 0.5
        } else {
            ch_px as f32 * 0.5
        };
        let shift_y = ((ch_px as f32 * 0.5) - ink_cy).round() as isize;
        if shift_y != 0 {
            let src = r8.clone();
            for y in 0..ch_px {
                let sy = y as isize - shift_y;
                let dst_row = &mut r8[y * w..(y + 1) * w];
                if sy >= 0 && (sy as usize) < ch_px {
                    dst_row.copy_from_slice(&src[(sy as usize) * w..((sy as usize) + 1) * w]);
                } else {
                    dst_row.fill(0);
                }
            }
        }

        let _ = SelectObject(mem_dc, old_font);
        let _ = DeleteObject(hfont);
        let _ = SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(mem_dc);
        if !screen_dc.is_invalid() {
            let _ = ReleaseDC(HWND::default(), screen_dc);
        }

        let inv_cap = 1.0 / cap_h.max(24.0);
        let adv = [
            [
                adv_px[0] * inv_cap,
                adv_px[1] * inv_cap,
                adv_px[2] * inv_cap,
                adv_px[3] * inv_cap,
            ],
            [
                adv_px[4] * inv_cap,
                adv_px[5] * inv_cap,
                adv_px[6] * inv_cap,
                adv_px[7] * inv_cap,
            ],
            [
                adv_px[8] * inv_cap,
                adv_px[9] * inv_cap,
                adv_px[10] * inv_cap,
                cap_h / ch_px as f32,
            ],
        ];

        let desc = D3D11_TEXTURE2D_DESC {
            Width: FONT_ATLAS_W,
            Height: FONT_ATLAS_H,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: r8.as_ptr() as *const _,
            SysMemPitch: FONT_ATLAS_W,
            SysMemSlicePitch: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let tex = tex.context("CreateTexture2D font atlas failed")?;

        let mut srv: Option<ID3D11ShaderResourceView> = None;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        let srv = srv.context("CreateShaderResourceView font atlas failed")?;

        let samp_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler: Option<ID3D11SamplerState> = None;
        device.CreateSamplerState(&samp_desc, Some(&mut sampler))?;
        let sampler = sampler.context("CreateSamplerState failed")?;

        Ok(FontAtlas {
            key: (clean_family, clean_weight),
            srv,
            sampler,
            adv,
        })
    }
}

fn colon_mode_index(mode: ColonMode, legacy_blink: bool) -> f32 {
    match mode {
        ColonMode::Off => 0.0,
        ColonMode::Solid => 1.0,
        ColonMode::Pulse => {
            if legacy_blink {
                2.0
            } else {
                1.0
            }
        }
        ColonMode::Tick => 3.0,
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(crate) struct ShaderConstants {
    res: [f32; 2],
    time: f32,
    intensity: f32,
    accent: [f32; 3],
    hue: f32,
    sync_accent: f32,
    _pad: [f32; 3],
    // x=hours (0..23), y=minutes (0..59), z=seconds (0..59), w=fractional second (0..1)
    clock: [f32; 4],
    // x=pos_x (0..1), y=pos_y (0..1), z=size scale, w=opacity
    clock_pos: [f32; 4],
    // x=enabled, y=use_24h, z=show_seconds, w=colon_mode (0=off,1=solid,2=pulse,3=tick)
    clock_opt: [f32; 4],
    // x=color_mode (0=white,1=accent,2=warm,3=dark), y=glow, z=face_style (0..3), w=leading_zero
    clock_style: [f32; 4],
    // x=thickness, y=spacing, z=slant, w=ghost
    clock_tune: [f32; 4],
    // x=backing_plate, y=smooth_sweep, z=0, w=0
    clock_fx: [f32; 4],
    // x=r, y=g, z=b, w=0 (used when color_mode == 4 / Custom)
    clock_rgb: [f32; 4],
    // Per-glyph proportional widths for custom system font clock ("0123456789:") + [2].w = cap_ratio
    font_adv: [[f32; 4]; 3],
    // x=cursor_nx, y=cursor_ny, z=smooth_nx, w=smooth_ny (-1 when outside monitor / thumbnails)
    mouse: [f32; 4],
    // x=bass, y=mid, z=treble, w=rms (0..1 from optional WASAPI loopback capture)
    audio: [f32; 4],
}

impl ShaderConstants {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_state(
        res: [f32; 2],
        time: f32,
        params: ShaderParams,
        accent: AccentMode,
        clock_time: [f32; 4],
        clock: &ClockConfig,
        font_adv: [[f32; 4]; 3],
        mouse: [f32; 4],
        audio: [f32; 4],
    ) -> Self {
        let p = params.clamped();
        let c = clock.clone().clamped();
        let custom_rgb = parse_hex_rgb(&c.custom_color);
        Self {
            res,
            time,
            intensity: p.intensity,
            accent: accent_rgb(accent),
            hue: p.hue_shift,
            sync_accent: if p.sync_accent { 1.0 } else { 0.0 },
            _pad: [0.0; 3],
            clock: clock_time,
            clock_pos: [c.pos_x, c.pos_y, c.size, c.opacity],
            clock_opt: [
                if c.enabled { 1.0 } else { 0.0 },
                if c.use_24h { 1.0 } else { 0.0 },
                if c.show_seconds { 1.0 } else { 0.0 },
                colon_mode_index(c.colon_mode, c.blink_colon),
            ],
            clock_style: [
                clock_color_index(c.color),
                c.glow,
                clock_style_index(c.style),
                if c.leading_zero { 1.0 } else { 0.0 },
            ],
            clock_tune: [c.thickness, c.spacing, c.slant, c.ghost],
            clock_fx: [
                if c.backing_plate { 1.0 } else { 0.0 },
                if c.smooth_sweep { 1.0 } else { 0.0 },
                0.0,
                0.0,
            ],
            clock_rgb: [custom_rgb[0], custom_rgb[1], custom_rgb[2], 0.0],
            font_adv,
            mouse,
            audio,
        }
    }
}

pub(crate) const DEFAULT_FONT_ADV: [[f32; 4]; 3] = [
    [0.62, 0.36, 0.58, 0.58],
    [0.60, 0.58, 0.58, 0.56],
    [0.60, 0.58, 0.18, 0.68],
];

pub(crate) const VS_SRC: &str = r#"
struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint id : SV_VertexID) {
    VSOut o;
    // Clockwise winding in NDC so D3D11's default backface culling keeps the fullscreen triangle.
    float2 p = float2((id == 2) ? 3.0 : -1.0, (id == 1) ? 3.0 : -1.0);
    o.pos = float4(p, 0.0, 1.0);
    o.uv  = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}
"#;

pub(crate) const HLSL_COMMON: &str = r#"
cbuffer Params : register(b0) {
    float2 u_res;
    float  u_time;
    float  u_intensity;
    float3 u_accent;
    float  u_hue;
    float  u_sync_accent;
    float3 u_pad;
    float4 u_clock;       // (hours, minutes, seconds, fractional_second)
    float4 u_clock_pos;   // (pos_x, pos_y, size, opacity)
    float4 u_clock_opt;   // (enabled, use_24h, show_seconds, colon_mode)
    float4 u_clock_style; // (color_mode, glow, face_style, leading_zero)
    float4 u_clock_tune;  // (thickness, spacing, slant, ghost)
    float4 u_clock_fx;    // (backing_plate, smooth_sweep, 0, 0)
    float4 u_clock_rgb;   // (r, g, b, 0) for custom ink color
    float4 u_font_adv[3]; // glyph proportional advances 0..9, ':', [2].w = cap_ratio
    float4 u_mouse;       // (cursor_nx, cursor_ny, smooth_nx, smooth_ny), -1 when inactive
    float4 u_audio;       // (bass, mid, treble, rms) in 0..1
};
Texture2D<float> u_font_tex : register(t0);
SamplerState u_font_samp : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

float hash21(float2 p) {
    p = frac(p * float2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return frac(p.x * p.y);
}

float noise2(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + float2(1.0, 0.0));
    float c = hash21(i + float2(0.0, 1.0));
    float d = hash21(i + float2(1.0, 1.0));
    return lerp(lerp(a, b, u.x), lerp(c, d, u.x), u.y);
}

float fbm(float2 p) {
    float v = 0.0;
    float a = 0.5;
    float2x2 m = float2x2(0.80, -0.60, 0.60, 0.80);
    for (int i = 0; i < 5; i++) {
        v += a * noise2(p);
        p = mul(m, p) * 2.03 + float2(1.7, 9.2);
        a *= 0.5;
    }
    return v;
}

float3 hue_rotate(float3 col, float turns) {
    float angle = turns * 6.2831853;
    float s = sin(angle), c = cos(angle);
    float3 k = float3(0.57735027, 0.57735027, 0.57735027);
    return col * c + cross(k, col) * s + k * dot(k, col) * (1.0 - c);
}

float3 finish_color(float3 col, float2 frag_xy) {
    col = max(col, 0.0);
    // Subtle WASAPI audio-reactive bloom (0.0 when disabled — zero visual shift).
    float beat = u_audio.x * 0.22 + u_audio.w * 0.10;
    col *= (1.0 + beat);
    col = lerp(col, col * (0.45 + 1.15 * u_accent), u_sync_accent * 0.65);
    if (u_hue > 0.001) {
        col = max(hue_rotate(col, u_hue), 0.0);
    }
    col = col / (1.0 + col * 0.42);
    float dither = (hash21(frag_xy) - 0.5) * 0.008;
    return saturate(pow(max(col + dither, 0.0), 0.94));
}
"#;

const PS_AURORA_SILK: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 uv = inp.uv;
    float2 p = (uv - 0.5) * float2(aspect, 1.0);
    float t = u_time * 0.12;

    float3 col = lerp(float3(0.008, 0.014, 0.032), float3(0.016, 0.042, 0.068), pow(saturate(uv.y), 1.3));
    float2 sg = floor(uv * float2(290.0 * aspect, 290.0));
    float st = hash21(sg);
    if (st > 0.9962) {
        float2 sp = frac(uv * float2(290.0 * aspect, 290.0)) - 0.5;
        float tw = 0.6 + 0.4 * sin(u_time * 1.2 + st * 900.0);
        col += float3(0.76, 0.88, 1.0) * smoothstep(0.45, 0.05, length(sp)) * tw * (1.0 - uv.y * 0.72) * 0.70;
    }

    float3 emerald = float3(0.10, 0.96, 0.68);
    float3 cyan    = float3(0.14, 0.70, 0.98);
    float3 violet  = float3(0.54, 0.24, 0.94);

    float total = 0.0;
    for (int i = 0; i < 4; i++) {
        float fi = (float)i;
        float warp = fbm(float2(p.x * (0.95 + fi * 0.22) + t * (0.28 + fi * 0.09) + fi * 4.1, p.y * 0.55 - t * 0.15));
        float ridge = -0.02 + fi * 0.055 + sin(p.x * (1.15 + fi * 0.35) + warp * 3.1 + t * 0.55 + fi * 1.7) * 0.16;
        float h = ridge - p.y;
        float base = smoothstep(-0.045, 0.045, h);
        float rise = exp(-max(h, 0.0) * (2.6 + fi * 0.55));
        float streak = fbm(float2(p.x * (5.2 + fi * 1.4) + warp * 2.2 - t * 0.38, p.y * 0.7 + fi * 2.3));
        float curtain = base * rise * smoothstep(0.20, 0.85, streak) * (0.72 - fi * 0.11);
        float alt = saturate(h * 2.1);
        float3 rc = lerp(emerald, cyan, smoothstep(0.0, 0.48, alt));
        rc = lerp(rc, violet, smoothstep(0.38, 0.92, alt + fi * 0.10));
        col += rc * curtain * 1.05 * u_intensity;
        total += curtain;
    }

    col += float3(0.03, 0.24, 0.22) * saturate(total * 0.45) * smoothstep(0.35, 1.0, uv.y) * u_intensity;
    float vig = 1.0 - smoothstep(0.55, 1.4, length((uv - 0.5) * float2(1.1, 1.0)));
    col *= 0.82 + 0.18 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_LIQUID_GLASS: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 p = (inp.uv - 0.5) * float2(aspect, 1.0) * 2.1;
    float t = u_time * 0.16;

    float2 q = float2(
        fbm(p + float2(0.0, 0.0) + t * float2(0.32, -0.18)),
        fbm(p + float2(5.2, 1.3) + t * float2(-0.24, 0.28))
    );
    float2 r = float2(
        fbm(p + 3.1 * q + float2(1.7, 9.2) + 0.22 * t),
        fbm(p + 3.1 * q + float2(8.3, 2.8) - 0.19 * t)
    );
    float f = fbm(p + 2.4 * r);

    float fx = fbm(p + 2.4 * r + float2(0.03, 0.0));
    float fy = fbm(p + 2.4 * r + float2(0.0, 0.03));
    float3 nrm = normalize(float3((f - fx) * 14.0, (f - fy) * 14.0, 1.0));
    float3 light_dir = normalize(float3(0.45, 0.65, 0.72));
    float spec = pow(max(dot(nrm, light_dir), 0.0), 18.0);
    float rim  = pow(max(1.0 - nrm.z, 0.0), 2.2);

    float3 deep   = float3(0.025, 0.032, 0.068);
    float3 mid_a  = float3(0.11, 0.34, 0.68);
    float3 mid_b  = float3(0.46, 0.20, 0.72);
    float3 high   = float3(0.18, 0.88, 0.82);

    float3 col = lerp(deep, mid_a, smoothstep(0.18, 0.62, f));
    col = lerp(col, mid_b, smoothstep(0.35, 0.85, q.x));
    col = lerp(col, high, smoothstep(0.48, 0.92, r.y) * 0.72);
    col += (float3(0.75, 0.92, 1.0) * spec * 0.62 + float3(0.50, 0.78, 1.0) * rim * 0.30) * u_intensity;
    col *= (0.72 + 0.38 * u_intensity);

    float vig = 1.0 - smoothstep(0.65, 1.45, length(inp.uv - 0.5) * 1.6);
    col *= 0.82 + 0.18 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_PLASMA_ORCHID: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 p = (inp.uv - 0.5) * float2(aspect, 1.0) * 1.9;
    float t = u_time * 0.16;

    float2 q = float2(
        fbm(p + float2(t * 0.25, -t * 0.15)),
        fbm(p + float2(5.2, 1.3) + float2(-t * 0.18, t * 0.22))
    );
    float2 r = float2(
        fbm(p + 3.2 * q + float2(1.7, 9.2) + 0.18 * t),
        fbm(p + 3.2 * q + float2(8.3, 2.8) - 0.16 * t)
    );
    float f = fbm(p + 2.5 * r);

    float3 void_c   = float3(0.020, 0.012, 0.036);
    float3 indigo   = float3(0.14, 0.16, 0.62);
    float3 orchid   = float3(0.64, 0.18, 0.78);
    float3 rose     = float3(0.98, 0.34, 0.62);
    float3 lilac    = float3(0.92, 0.76, 1.0);

    float3 col = lerp(void_c, indigo, smoothstep(0.15, 0.58, f));
    col = lerp(col, orchid, smoothstep(0.32, 0.78, q.x) * 0.88);
    col += rose  * smoothstep(0.46, 0.90, r.y) * 0.68 * u_intensity;
    col += lilac * pow(max(smoothstep(0.55, 0.96, f * r.x * 1.45), 0.0), 2.0) * 0.45 * u_intensity;

    float vig = 1.0 - smoothstep(0.62, 1.50, length((inp.uv - 0.5) * float2(1.08, 1.0)));
    col *= 0.82 + 0.18 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_TOPO_DARK: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 p = (inp.uv - 0.5) * float2(aspect, 1.0) * 1.65;
    float t = u_time * 0.08;

    float h = fbm(p + float2(t * 0.4, -t * 0.25)) * 0.78
            + fbm(p * 1.9 - float2(t * 0.22, t * 0.30)) * 0.22;

    float d_minor = min(frac(h * 15.0), 1.0 - frac(h * 15.0));
    float d_major = min(frac(h * 3.0),  1.0 - frac(h * 3.0));
    float fw = max(fwidth(h * 15.0), 0.009);
    float fw_m = max(fwidth(h * 3.0), 0.004);
    float minor_line = 1.0 - smoothstep(0.0, fw * 1.4, d_minor);
    float major_line = 1.0 - smoothstep(0.0, fw_m * 2.1, d_major);
    float glow = exp(-d_major * 22.0) * 0.18;

    float3 base = lerp(float3(0.024, 0.028, 0.034), float3(0.044, 0.052, 0.064), h);
    float3 col = base;
    float3 accent = lerp(float3(0.18, 0.80, 0.76), float3(0.46, 0.56, 0.98), saturate(inp.uv.x * 0.85 + 0.1));
    col += float3(0.32, 0.38, 0.46) * minor_line * 0.55 * u_intensity;
    col += accent * (major_line * 0.88 + glow) * u_intensity;

    float vig = 1.0 - smoothstep(0.55, 1.50, length((inp.uv - 0.5) * float2(1.08, 1.0)));
    col *= 0.82 + 0.18 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_TOPO_MONO: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 p = (inp.uv - 0.5) * float2(aspect, 1.0) * 1.8;
    float t = u_time * 0.07;

    float h = fbm(p + float2(t * 0.35, -t * 0.22)) * 0.78
            + fbm(p * 2.0 - float2(t * 0.18, t * 0.26)) * 0.22;

    float d_minor = min(frac(h * 18.0), 1.0 - frac(h * 18.0));
    float d_major = min(frac(h * 3.6),  1.0 - frac(h * 3.6));
    float fw = max(fwidth(h * 18.0), 0.008);
    float fw_m = max(fwidth(h * 3.6), 0.004);
    float minor_l = 1.0 - smoothstep(0.0, fw * 1.35, d_minor);
    float major_l = 1.0 - smoothstep(0.0, fw_m * 1.9, d_major);

    float3 col = lerp(float3(0.022, 0.022, 0.026), float3(0.042, 0.043, 0.048), h);
    col += float3(0.24, 0.25, 0.28) * minor_l * 0.65 * u_intensity;
    col += float3(0.86, 0.88, 0.92) * major_l * 0.72 * u_intensity;
    col += float3(0.55, 0.58, 0.64) * exp(-d_major * 28.0) * 0.12 * u_intensity;

    float vig = 1.0 - smoothstep(0.55, 1.50, length((inp.uv - 0.5) * float2(1.06, 1.0)));
    col *= 0.84 + 0.16 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_TOPO_AMBER: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 p = (inp.uv - 0.5) * float2(aspect, 1.0) * 1.65;
    float t = u_time * 0.08;

    float h = fbm(p + float2(-t * 0.28, t * 0.20)) * 0.76
            + fbm(p * 1.85 + float2(t * 0.22, t * 0.16)) * 0.24;

    float d_minor = min(frac(h * 15.0), 1.0 - frac(h * 15.0));
    float d_major = min(frac(h * 3.0),  1.0 - frac(h * 3.0));
    float fw = max(fwidth(h * 15.0), 0.009);
    float fw_m = max(fwidth(h * 3.0), 0.004);
    float minor_l = 1.0 - smoothstep(0.0, fw * 1.4, d_minor);
    float major_l = 1.0 - smoothstep(0.0, fw_m * 2.1, d_major);

    float3 col = lerp(float3(0.026, 0.020, 0.018), float3(0.058, 0.036, 0.024), h);
    float3 warm = lerp(float3(0.95, 0.42, 0.16), float3(1.0, 0.76, 0.30), saturate(h * 1.35));
    col += float3(0.36, 0.22, 0.14) * minor_l * 0.58 * u_intensity;
    col += warm * (major_l * 0.88 + exp(-d_major * 20.0) * 0.22) * u_intensity;

    float vig = 1.0 - smoothstep(0.55, 1.50, length((inp.uv - 0.5) * float2(1.08, 1.0)));
    col *= 0.84 + 0.16 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_SIGNAL_SCANLINES: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 uv = inp.uv;
    float t = u_time * 0.36;

    float3 col = float3(0.016, 0.018, 0.024);
    float center_mask = exp(-pow((uv.x - 0.5) * 2.6, 2.0));
    float rows = 30.0;
    for (int i = 0; i < 30; i++) {
        float fi = (float)i;
        float base_y = 0.18 + (fi / (rows - 1.0)) * 0.74;
        float n = fbm(float2((uv.x - 0.5) * aspect * 3.1 + fi * 0.22, fi * 0.38 - t * 0.35));
        float wave = (pow(max(n, 0.0), 1.55) * 0.165) * (0.28 + 0.92 * center_mask);
        float y = base_y - wave;

        if (uv.y > y) {
            col = float3(0.016, 0.018, 0.024);
        }
        float d = abs(uv.y - y);
        float line_core = exp(-d * 680.0);
        float line_glow = exp(-d * 140.0) * 0.22;
        float depth = fi / (rows - 1.0);
        float3 tint = lerp(float3(0.28, 0.56, 0.98), float3(0.16, 0.90, 0.80), saturate(depth * 0.95 + (1.0 - center_mask) * 0.15));
        tint = lerp(tint, float3(0.92, 0.96, 1.0), smoothstep(0.05, 0.14, wave) * 0.55);
        col += tint * (line_core * 0.92 + line_glow * (0.4 + 0.6 * center_mask)) * (0.36 + 0.64 * depth) * u_intensity;
    }

    col *= 0.94 + 0.06 * sin(inp.pos.y * 1.57);
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_DOT_MATRIX: &str = r#"
float4 ps_main(VSOut inp) : SV_Target {
    float aspect = u_res.x / max(u_res.y, 1.0);
    float2 uv = inp.uv;
    float t = u_time * 0.35;

    float rows = 72.0;
    float2 grid = float2(rows * aspect, rows);
    float2 cell = floor(uv * grid);
    float2 f = frac(uv * grid) - 0.5;
    float2 cn = (cell + 0.5) / grid;

    float n = fbm((cn - 0.5) * float2(aspect, 1.0) * 2.5 + float2(t * 0.22, -t * 0.14));
    float pulse = 0.5 + 0.5 * sin(length((cn - 0.5) * float2(aspect, 1.0)) * 9.5 - t * 2.0 + n * 4.2);
    float amt = smoothstep(0.30, 0.90, n * 0.72 + pulse * 0.42);

    float rad = lerp(0.06, 0.25, amt);
    float dot_mask = smoothstep(rad, max(rad - 0.06, 0.01), length(f));

    float3 col = float3(0.018, 0.020, 0.024);
    float3 dc = lerp(float3(0.24, 0.30, 0.38), float3(0.22, 0.88, 0.84), smoothstep(0.36, 0.92, amt));
    dc = lerp(dc, float3(0.56, 0.54, 1.0), smoothstep(0.35, 0.85, cn.x) * 0.42 * amt);
    col += dc * dot_mask * (0.24 + 0.84 * amt) * u_intensity;

    float vig = 1.0 - smoothstep(0.58, 1.50, length((uv - 0.5) * float2(1.06, 1.0)));
    col *= 0.84 + 0.16 * vig;
    return float4(finish_color(col, inp.pos.xy), 1.0);
}
"#;

const PS_BAYER_DITHER: &str = r#"
float bayer_hash(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float bayer_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    return lerp(
        lerp(bayer_hash(i), bayer_hash(i + float2(1.0, 0.0)), u.x),
        lerp(bayer_hash(i + float2(0.0, 1.0)), bayer_hash(i + float2(1.0, 1.0)), u.x),
        u.y
    );
}

float bayer_fbm(float2 p) {
    float v = 0.0;
    float a = 0.5;
    for (int i = 0; i < 4; i++) {
        v += a * bayer_noise(p);
        p *= 2.05;
        a *= 0.5;
    }
    return v;
}

float bayer4(float2 pos) {
    int x = ((int)pos.x) & 3;
    int y = ((int)pos.y) & 3;
    int idx = x + y * 4;
    static const float m[16] = {
         0.0,  8.0,  2.0, 10.0,
        12.0,  4.0, 14.0,  6.0,
         3.0, 11.0,  1.0,  9.0,
        15.0,  7.0, 13.0,  5.0
    };
    return (m[idx] + 0.5) / 16.0;
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 fragCoord = float2(inp.pos.x, u_res.y - inp.pos.y);
    float2 uv = fragCoord / max(u_res, float2(1.0, 1.0));
    float t = u_time * 0.08;

    float n = bayer_fbm(uv * float2(2.6, 1.8) + float2(t, -t * 0.4));
    float band = 1.0 - abs(uv.y - (0.48 + (n - 0.5) * 0.55)) * 2.2;
    float luma = clamp((band * 0.9 + n * 0.25) * u_intensity, 0.0, 1.0);

    float scale = 3.0;
    float threshold = bayer4(floor(fragCoord / scale));
    float ink = step(threshold, luma);

    float3 bg = float3(0.055, 0.055, 0.058);
    float3 fg = float3(0.89, 0.87, 0.82);
    fg = lerp(fg, lerp(fg, u_accent, 0.72), u_sync_accent);
    if (u_hue > 0.001) {
        fg = max(hue_rotate(fg, u_hue), 0.0);
    }

    return float4(saturate(lerp(bg, fg, ink)), 1.0);
}
"#;

const PS_INK_TOPO: &str = r#"
float ink_hash(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float ink_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    return lerp(
        lerp(ink_hash(i), ink_hash(i + float2(1.0, 0.0)), u.x),
        lerp(ink_hash(i + float2(0.0, 1.0)), ink_hash(i + float2(1.0, 1.0)), u.x),
        u.y
    );
}

float ink_fbm(float2 p) {
    float v = 0.0;
    float a = 0.5;
    float2x2 rot = float2x2(0.80, -0.60, 0.60, 0.80);
    for (int i = 0; i < 5; i++) {
        v += a * ink_noise(p);
        p = mul(rot, p) * 2.02 + float2(3.1, 7.4);
        a *= 0.5;
    }
    return v;
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 fragCoord = float2(inp.pos.x, u_res.y - inp.pos.y);
    float2 uv = fragCoord / max(u_res.y, 1.0);

    // Tighter, finer USGS / Swiss cartographic contour map
    float n = ink_fbm(uv * 3.8 + float2(u_time * 0.03, u_time * 0.015));
    float levels = n * 28.0;
    float lineDist = abs(frac(levels - 0.5) - 0.5) / max(fwidth(levels), 0.0001);
    float fine_line = 1.0 - smoothstep(0.0, 0.95, lineDist);

    // Every 5th elevation line is a slightly bolder index contour
    float idx_levels = levels / 5.0;
    float idxDist = abs(frac(idx_levels - 0.5) - 0.5) / max(fwidth(idx_levels), 0.0001);
    float index_line = 1.0 - smoothstep(0.0, 1.15, idxDist);

    float3 paper = float3(0.058, 0.058, 0.062);
    float3 ink   = float3(0.86, 0.83, 0.78);
    ink = lerp(ink, lerp(ink, u_accent, 0.72), u_sync_accent);
    if (u_hue > 0.001) {
        ink = max(hue_rotate(ink, u_hue), 0.0);
    }

    float weight = saturate((fine_line * 0.38 + index_line * 0.78) * u_intensity);
    float3 col = lerp(paper, ink, weight);
    col += (ink_hash(fragCoord) - 0.5) * 0.022;
    return float4(saturate(col), 1.0);
}
"#;

const PS_SWISS_HALFTONE: &str = r#"
float sw_hash(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 fragCoord = float2(inp.pos.x, u_res.y - inp.pos.y);
    float res_y = max(u_res.y, 1.0);
    float2 uv = (fragCoord - 0.5 * u_res) / res_y;

    float density = 36.0;
    float2 gridUV = uv * density;
    float2 cellID = floor(gridUV);
    float2 cellF  = frac(gridUV) - 0.5;

    float2 cPos = (cellID + 0.5) / density;
    float wave  = 0.5 + 0.5 * sin(cPos.x * 4.2 + cPos.y * 2.8 - u_time * 0.7);
    float wave2 = 0.5 + 0.5 * cos(cPos.x * 2.1 - cPos.y * 3.6 + u_time * 0.45);
    float luma  = saturate(lerp(wave, wave2, 0.35) * u_intensity);

    float radius = lerp(0.06, 0.42, smoothstep(0.05, 0.95, luma));
    float d = length(cellF) - radius;
    float aa = 1.5 / (res_y / density);
    float dotMask = 1.0 - smoothstep(-aa, aa, d);

    float3 bg  = float3(0.055, 0.055, 0.058);
    float3 ink = float3(0.89, 0.87, 0.82);
    ink = lerp(ink, lerp(ink, u_accent, 0.72), u_sync_accent);
    if (u_hue > 0.001) {
        ink = max(hue_rotate(ink, u_hue), 0.0);
    }

    float3 col = lerp(bg, ink, dotMask);
    col += (sw_hash(fragCoord) - 0.5) * 0.02;
    return float4(saturate(col), 1.0);
}
"#;

const PS_SATIN_GLASS: &str = r#"
float sg_hash(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float sg_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    return lerp(
        lerp(sg_hash(i), sg_hash(i + float2(1.0, 0.0)), u.x),
        lerp(sg_hash(i + float2(0.0, 1.0)), sg_hash(i + float2(1.0, 1.0)), u.x),
        u.y
    );
}

float3 sg_backdrop(float2 uv) {
    // Apple macOS-inspired luminous aurora studio sweep (deep cobalt-indigo -> azure -> soft rose-violet corner)
    float key_cyan = exp(-dot(uv - float2(-0.52, 0.34), uv - float2(-0.52, 0.34)) * 1.4);
    float key_rose = exp(-dot(uv - float2( 0.56, 0.28), uv - float2( 0.56, 0.28)) * 1.65);
    float key_blue = exp(-dot(uv - float2( 0.05, -0.35), uv - float2( 0.05, -0.35)) * 1.5);
    float3 base_navy = float3(0.065, 0.095, 0.205);
    float3 mid_iris  = float3(0.16, 0.24, 0.48);
    float3 glow_sky  = float3(0.24, 0.66, 0.90);
    float3 glow_rose = float3(0.76, 0.38, 0.68);
    float3 glow_teal = float3(0.18, 0.46, 0.78);
    float3 bg = lerp(base_navy, mid_iris, saturate(0.45 + uv.y * 0.48));
    bg = lerp(bg, glow_sky,  key_cyan * 0.62);
    bg = lerp(bg, glow_rose, key_rose * 0.48);
    bg = lerp(bg, glow_teal, key_blue * 0.38);
    return bg;
}

float3 apply_glass_slab(
    float3 bg,
    float2 uv,
    float2 uv_raw,
    float freq,
    float amp,
    float phase,
    float thickness,
    float3 tint,
    float frost_amt,
    float opacity,
    float aa,
    float t
) {
    float yCenter = amp * sin(uv.x * freq + phase) + amp * 0.14 * sin(uv.x * freq * 2.05 - phase * 0.6);
    float dy = uv.y - yCenter;
    float d = abs(dy) - thickness;
    float normY = clamp(dy / max(thickness, 0.001), -1.0, 1.0);
    // Analytic surface slope for realistic directional specular sweep
    float slope = amp * freq * cos(uv.x * freq + phase);

    // Soft cast shadow beneath the floating glass slab (3D parallax separation)
    float shadow_d = abs(dy + 0.032 + thickness * 0.18) - thickness * 0.98;
    float cast_shadow = exp(-max(shadow_d, 0.0) * 18.0) * smoothstep(0.08, -0.02, shadow_d);
    bg *= 1.0 - cast_shadow * 0.22;

    float mask = 1.0 - smoothstep(-aa, aa, d);
    if (mask <= 0.001) {
        return bg;
    }

    // Subtle optical refraction + frosted multi-sample diffusion behind the slab
    float2 refract_off = float2(-slope * 0.032 * normY, -0.048 * normY * (1.0 - 0.35 * normY * normY));
    float2 blur_r = float2(0.016, 0.016) * frost_amt;
    float3 refr = (
        sg_backdrop(uv_raw + refract_off) * 0.40 +
        sg_backdrop(uv_raw + refract_off + float2( blur_r.x, 0.0)) * 0.15 +
        sg_backdrop(uv_raw + refract_off + float2(-blur_r.x, 0.0)) * 0.15 +
        sg_backdrop(uv_raw + refract_off + float2(0.0,  blur_r.y)) * 0.15 +
        sg_backdrop(uv_raw + refract_off + float2(0.0, -blur_r.y)) * 0.15
    );
    // Blend current composite slightly so overlapping glass slabs layer optically
    float3 behind = lerp(refr, bg, 0.42);

    // Curved satin glass shading: luminous inner crest, deep lower belly, frosted micro-texture
    float sheen = smoothstep(-1.0, 0.85, normY);
    float band_spec = exp(-pow((normY - 0.34) * 2.4, 2.0)) * (0.45 + 0.55 * saturate(-slope * 1.2 + 0.6));
    float micro_frost = (sg_noise(uv_raw * 340.0 + float2(t * 0.05, 0.0)) - 0.5) * 0.022;

    float3 glass_col = lerp(behind * 0.82, tint, frost_amt * 0.68);
    glass_col *= 0.86 + 0.22 * sheen;
    glass_col += float3(0.98, 0.98, 0.97) * band_spec * 0.20;
    glass_col += micro_frost;

    // Asymmetric bevel rims: crisp bright top edge + soft warm/cool bottom caustic edge + subtle prism dispersion
    float top_edge = exp(-abs(dy - thickness) * 210.0);
    float bot_edge = exp(-abs(dy + thickness) * 150.0);
    float inner_bevel = exp(-max(-d, 0.0) * 32.0) * smoothstep(-0.2, 1.0, normY);
    float caust_r = exp(-abs(dy - thickness + 0.0022) * 260.0);
    float caust_b = exp(-abs(dy - thickness - 0.0022) * 260.0);

    glass_col += float3(0.99, 0.98, 0.96) * top_edge * 0.72;
    glass_col += float3(0.88, 0.92, 0.96) * inner_bevel * 0.20;
    glass_col += float3(0.96, 0.93, 0.88) * bot_edge * 0.34;
    glass_col += float3(caust_r * 0.14, 0.0, caust_b * 0.18) * (0.6 + 0.4 * saturate(abs(slope)));

    // Subtle fresnel edge opacity so edges feel thick and polished
    float fresnel = pow(saturate(abs(normY)), 2.8);
    float a = mask * saturate(opacity + fresnel * 0.22);
    return lerp(bg, glass_col, a);
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 fragCoord = float2(inp.pos.x, u_res.y - inp.pos.y);
    float res_y = max(u_res.y, 1.0);
    float2 uv = (fragCoord - 0.5 * u_res) / res_y;
    float pxScale = max(1.0, res_y / 1080.0);
    float aa = (1.35 / res_y) * pxScale;
    float t = u_time * 0.16;

    // Architectural studio sweep with gentle breathing highlight
    float3 col = sg_backdrop(uv + float2(sin(t * 0.35) * 0.04, cos(t * 0.25) * 0.02));

    float3 hero_tint = lerp(float3(0.92, 0.82, 0.88), float3(0.74, 0.88, 0.98), saturate(0.55 - uv.x * 0.5));
    hero_tint = lerp(hero_tint, lerp(hero_tint, u_accent, 0.45), u_sync_accent);

    // 4 depth-ordered Apple macOS translucent frosted glass ribbons:
    // deep royal indigo -> azure teal -> orchid lavender -> luminous pearl-blush glass
    col = apply_glass_slab(col, uv + float2( 0.00,  0.14), uv, 1.85, 0.15,  1.2 - t * 0.45, 0.072, float3(0.18, 0.26, 0.62), 0.68, 0.58, aa, t);
    col = apply_glass_slab(col, uv + float2( 0.00,  0.04), uv, 2.25, 0.17,  0.5 + t * 0.85, 0.105, lerp(float3(0.14, 0.54, 0.84), float3(0.24, 0.78, 0.82), saturate(0.5 - uv.x * 0.6)), 0.74, 0.72, aa, t);
    col = apply_glass_slab(col, uv + float2( 0.00, -0.05), uv, 1.95, 0.15, -0.9 - t * 0.72, 0.115, lerp(float3(0.52, 0.40, 0.86), float3(0.84, 0.48, 0.74), saturate(0.5 + uv.x * 0.55)), 0.76, 0.68, aa, t);
    col = apply_glass_slab(col, uv + float2( 0.00, -0.01), uv, 2.45, 0.20,  2.1 + t * 0.55, 0.088, hero_tint, 0.78, 0.78, aa, t);

    // Delicate studio vignette to anchor corners and lift the center glass glow
    float vig = 1.0 - smoothstep(0.55, 1.42, length(uv * float2(0.76, 1.05)));
    col *= 0.88 + 0.12 * vig;

    if (u_hue > 0.001) {
        col = max(hue_rotate(col, u_hue), 0.0);
    }
    col *= lerp(0.76, 1.16, saturate((u_intensity - 0.4) / 1.2));
    col += (sg_hash(floor(fragCoord / pxScale)) - 0.5) * 0.013;
    return float4(saturate(col), 1.0);
}
"#;

pub(crate) const HLSL_CLOCK_POST: &str = r#"
// Exact Euclidean chamfered 7-segment bar SDF (Quartz style).
float sd_seg_h(float2 p, float l, float w) {
    p = abs(p);
    float k = max(l - w, 0.0);
    float2 pa = p - float2(k, w);
    float2 ba = float2(w, -w);
    float h = saturate(dot(pa, ba) / max(dot(ba, ba), 1e-6));
    float d_edge = min(
        length(float2(max(p.x - k, 0.0), p.y - w)),
        length(pa - ba * h)
    );
    return (p.y <= w && (p.x + p.y) <= l) ? -d_edge : d_edge;
}

// Smooth capsule horizontal bar SDF (Tube style).
float sd_pill_h(float2 p, float l, float w) {
    float k = max(l - w, 0.0);
    p.x -= clamp(p.x, -k, k);
    return length(p) - w;
}

float sd_round_box2(float2 p, float2 b, float r) {
    float2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float sd_seg_prim(float2 p, float l, float w, bool tube) {
    return tube ? sd_pill_h(p, l, w) : sd_seg_h(p, l, w);
}

void sd_7seg_digit_pair(float2 p, int digit, float w_scale, bool tube, out float d_on, out float d_off) {
    static const int SEG_MASK[10] = { 63, 6, 91, 79, 102, 109, 125, 7, 127, 111 };
    int idx = clamp(digit, 0, 9);
    int mask = SEG_MASK[idx];
    float l = tube ? 0.178 : 0.200;
    float w = (tube ? 0.042 : 0.044) * w_scale;
    float s0 = sd_seg_prim(p - float2( 0.00,  0.42), l, w, tube);
    float s1 = sd_seg_prim((p - float2( 0.21,  0.21)).yx, l, w, tube);
    float s2 = sd_seg_prim((p - float2( 0.21, -0.21)).yx, l, w, tube);
    float s3 = sd_seg_prim(p - float2( 0.00, -0.42), l, w, tube);
    float s4 = sd_seg_prim((p - float2(-0.21, -0.21)).yx, l, w, tube);
    float s5 = sd_seg_prim((p - float2(-0.21,  0.21)).yx, l, w, tube);
    float s6 = sd_seg_prim(p, l, w, tube);

    d_on = 1e5;
    d_off = 1e5;
    if ((mask & 1)  != 0) d_on = min(d_on, s0); else d_off = min(d_off, s0);
    if ((mask & 2)  != 0) d_on = min(d_on, s1); else d_off = min(d_off, s1);
    if ((mask & 4)  != 0) d_on = min(d_on, s2); else d_off = min(d_off, s2);
    if ((mask & 8)  != 0) d_on = min(d_on, s3); else d_off = min(d_off, s3);
    if ((mask & 16) != 0) d_on = min(d_on, s4); else d_off = min(d_off, s4);
    if ((mask & 32) != 0) d_on = min(d_on, s5); else d_off = min(d_off, s5);
    if ((mask & 64) != 0) d_on = min(d_on, s6); else d_off = min(d_off, s6);
}

// Compact 5x7 LED dot-matrix font (Nothing OS inspired, zero external bitmap files).
int matrix_row_bits(int digit, int row) {
    static const int FONT[70] = {
        14,17,19,21,25,17,14, // 0
         4,12, 4, 4, 4, 4,14, // 1
        14,17, 1, 6, 8,16,31, // 2
        14,17, 1, 6, 1,17,14, // 3
         2, 6,10,18,31, 2, 2, // 4
        31,16,30, 1, 1,17,14, // 5
         6, 8,16,30,17,17,14, // 6
        31, 1, 2, 4, 8, 8, 8, // 7
        14,17,17,14,17,17,14, // 8
        14,17,17,15, 1, 2,12  // 9
    };
    return FONT[clamp(digit, 0, 9) * 7 + clamp(row, 0, 6)];
}

void sd_matrix_digit_pair(float2 p, int digit, float w_scale, out float d_on, out float d_off) {
    float pitch = 0.132;
    float r = 0.048 * w_scale;
    d_on = 1e5;
    d_off = 1e5;
    float2 local = p / pitch;
    int col = clamp((int)floor(local.x + 2.5), 0, 4);
    int row = clamp((int)floor(3.5 - local.y), 0, 6);
    // Check nearest cell + immediate neighbors so AA/glow never clip at cell boundaries.
    for (int ry = -1; ry <= 1; ry++) {
        int rr = row + ry;
        if (rr < 0 || rr > 6) continue;
        int bits = matrix_row_bits(digit, rr);
        for (int cx = -1; cx <= 1; cx++) {
            int cc = col + cx;
            if (cc < 0 || cc > 4) continue;
            float2 cell_c = float2(((float)cc - 2.0) * pitch, (3.0 - (float)rr) * pitch);
            float d = length(p - cell_c) - r;
            bool lit = ((bits >> (4 - cc)) & 1) != 0;
            if (lit) d_on = min(d_on, d); else d_off = min(d_off, d);
        }
    }
}

float sd_colon(float2 p, float w_scale, int face_style) {
    float2 q = float2(abs(p.x), abs(abs(p.y) - 0.19));
    if (face_style >= 1) {
        float r = (face_style == 2 ? 0.048 : 0.046) * w_scale;
        return length(q) - r;
    }
    float hw = 0.034 * w_scale;
    float2 b = q - float2(hw, hw);
    return length(max(b, 0.0)) + min(max(b.x, b.y), 0.0) - 0.012 * w_scale;
}

float sd_hand(float2 p, float angle, float len_fwd, float len_back, float hw) {
    float2 dir = float2(sin(angle), cos(angle));
    float2 a = -dir * len_back;
    float2 b = dir * len_fwd;
    float2 pa = p - a;
    float2 ba = b - a;
    float h = saturate(dot(pa, ba) / max(dot(ba, ba), 1e-6));
    return length(pa - ba * h) - hw;
}

float4 apply_sdf_clock(float4 bg, float2 uv) {
    if (u_clock_opt.x < 0.5 || u_clock_pos.w <= 0.001) {
        return bg;
    }

    float aspect = u_res.x / max(u_res.y, 1.0);
    float size = max(u_clock_pos.z, 0.1);
    int face_style = (int)floor(u_clock_style.z + 0.5);
    bool show_sec = u_clock_opt.z > 0.5;
    float gap_scale = clamp(u_clock_tune.y, 0.7, 1.5);
    // Fast aspect-aware bounding-box early-out skips ~85-96% of pixels before SDF/font math.
    float2 cd = abs(uv - u_clock_pos.xy);
    float max_dy = (face_style == 3) ? (0.34 * size) : (0.14 * size + 0.06);
    float max_dx = (face_style == 3)
        ? (0.34 * size / max(aspect, 0.5))
        : (((show_sec ? 0.36 : 0.25) * size * (0.78 + 0.32 * gap_scale) + 0.08) / max(aspect * 0.58, 0.6));
    if (cd.y > max_dy || cd.x > max_dx) {
        return bg;
    }
    bool use_24h = u_clock_opt.y > 0.5;
    bool lead_zero = u_clock_style.w > 0.5;
    float w_scale = clamp(u_clock_tune.x, 0.5, 1.6);
    float slant = clamp(u_clock_tune.z, 0.0, 0.35);
    float ghost_amt = clamp(u_clock_tune.w, 0.0, 0.4);
    bool show_plate = u_clock_fx.x > 0.5;
    bool smooth_sweep = u_clock_fx.y > 0.5;
    int colon_mode = (int)floor(u_clock_opt.w + 0.5);

    int hr = (int)floor(u_clock.x + 0.0001) % 24;
    int mn = (int)floor(u_clock.y + 0.0001) % 60;
    int sc = (int)floor(u_clock.z + 0.0001) % 60;
    if (hr < 0) hr += 24;
    if (mn < 0) mn += 60;
    if (sc < 0) sc += 60;

    float mode = u_clock_style.x;
    bool is_custom = mode > 3.5;
    float3 fg = is_custom ? saturate(u_clock_rgb.rgb)
              : (mode > 2.5) ? float3(0.06, 0.07, 0.09)
              : (mode > 1.5) ? float3(0.937, 0.910, 0.855)
              : (mode > 0.5) ? u_accent
              : float3(0.95, 0.96, 0.98);
    float luma = dot(fg, float3(0.2126, 0.7152, 0.0722));
    bool dark_ink = (mode > 2.5 && mode < 3.5) || (is_custom && luma < 0.24);
    float3 sec_accent = (is_custom || (mode > 0.5 && mode < 1.5))
        ? (dark_ink ? float3(0.18, 0.20, 0.24) : float3(0.98, 0.98, 1.0))
        : u_accent;
    float3 halo_col = dark_ink ? float3(0.98, 0.98, 0.99) : float3(0.0, 0.0, 0.0);
    float3 plate_col = dark_ink ? float3(0.96, 0.96, 0.97) : float3(0.04, 0.05, 0.07);

    // Analog Braun / Swiss Railway Dial
    if (face_style == 3) {
        float scale = 0.23 * size;
        float2 p = float2((uv.x - u_clock_pos.x) * aspect, -(uv.y - u_clock_pos.y)) / scale;
        float r = length(p);
        if (r > 1.45) return bg;

        float px = max(1.45 / max(u_res.y * scale, 1.0), 0.004);
        float spread = lerp(0.86, 1.02, saturate((gap_scale - 0.7) / 0.8));
        float d_ring = abs(r - spread) - 0.014 * w_scale;
        float d_ticks = 1e5;
        for (int i = 0; i < 12; i++) {
            float a = (float)i * 0.523598775;
            bool cardinal = (i % 3) == 0;
            float t_len = cardinal ? 0.14 : 0.085;
            float t_w = (cardinal ? 0.022 : 0.013) * w_scale;
            float2 dir = float2(sin(a), cos(a));
            float2 pa = p - dir * (spread - 0.06 - t_len);
            float2 ba = dir * t_len;
            float h = saturate(dot(pa, ba) / max(dot(ba, ba), 1e-6));
            d_ticks = min(d_ticks, length(pa - ba * h) - t_w);
        }

        float sec_val = smooth_sweep ? ((float)sc + u_clock.w) : (float)sc;
        float a_hr = ((float)(hr % 12) + (float)mn / 60.0) / 12.0 * 6.2831853;
        float a_mn = ((float)mn + sec_val / 60.0) / 60.0 * 6.2831853;
        float a_sc = sec_val / 60.0 * 6.2831853;

        float d_hr = sd_hand(p, a_hr, 0.50, 0.08, 0.032 * w_scale);
        float d_mn = sd_hand(p, a_mn, 0.74, 0.10, 0.021 * w_scale);
        float d_hands = min(d_hr, d_mn);
        float d_sc = show_sec ? sd_hand(p, a_sc, 0.80, 0.18, 0.011 * w_scale) : 1e5;
        float d_hub = r - 0.048 * w_scale;
        float d_main = min(d_ticks, min(d_hands, d_hub));
        float d_all = min(d_main, d_sc);

    float3 col = bg.rgb;
    if (show_plate) {
        float d_plate = r - (spread + 0.11);
        float pa = (1.0 - smoothstep(-px, px, d_plate)) * (dark_ink ? 0.72 : 0.62) * u_clock_pos.w;
        float rim_a = (1.0 - smoothstep(-px, px, abs(d_plate) - 0.010)) * 0.24 * u_clock_pos.w;
        col = lerp(col, plate_col, saturate(pa));
        col = lerp(col, fg, saturate(rim_a));
    }

        float shadow_a = dark_ink
            ? exp(-max(d_all, 0.0) * 11.0) * 0.14 * u_clock_pos.w
            : exp(-max(d_all, 0.0) * 6.5) * 0.34 * u_clock_pos.w;
        col = lerp(col, halo_col, saturate(shadow_a));

        float ring_a = (1.0 - smoothstep(-px, px, d_ring)) * max(ghost_amt * 1.4, 0.18) * u_clock_pos.w;
        col = lerp(col, fg, saturate(ring_a));

        if (!dark_ink) {
            float glow_a = exp(-max(d_main, 0.0) * 9.0) * u_clock_style.y * 0.36 * u_clock_pos.w;
            col += fg * glow_a;
        }
        float main_a = (1.0 - smoothstep(-px, px, d_main)) * u_clock_pos.w;
        col = lerp(col, fg, saturate(main_a));
        if (show_sec) {
            float sec_a = (1.0 - smoothstep(-px, px, d_sc)) * u_clock_pos.w;
            col = lerp(col, sec_accent, saturate(sec_a));
            float pin_a = (1.0 - smoothstep(-px, px, r - 0.022 * w_scale)) * u_clock_pos.w;
            col = lerp(col, sec_accent, saturate(pin_a));
        }
        return float4(saturate(col), bg.a);
    }

    // System Font Atlas Face (face_style == 4): ultra-lightweight R8 glyph strip
    if (face_style == 4) {
        float scale = 0.145 * size;
        float2 p_raw = float2((uv.x - u_clock_pos.x) * aspect, -(uv.y - u_clock_pos.y)) / scale;
        float2 p = float2(p_raw.x - p_raw.y * slant, p_raw.y);
        if (!use_24h) {
            hr = hr % 12;
            if (hr == 0) hr = 12;
        }
        int h0 = hr / 10;
        int h1 = hr % 10;
        bool hide_lead = (!lead_zero && h0 == 0);
        float adv_lut[11] = {
            u_font_adv[0].x, u_font_adv[0].y, u_font_adv[0].z, u_font_adv[0].w,
            u_font_adv[1].x, u_font_adv[1].y, u_font_adv[1].z, u_font_adv[1].w,
            u_font_adv[2].x, u_font_adv[2].y, u_font_adv[2].z
        };
        float cap_ratio = max(u_font_adv[2].w, 0.25);
        float gap = 0.11 * gap_scale;
        float cgap = 0.14 * gap_scale;

        int glyphs[8];
        float g_gaps[8];
        int g_count = 0;
        if (!hide_lead) { glyphs[g_count] = h0; g_gaps[g_count] = gap; g_count++; }
        glyphs[g_count] = h1; g_gaps[g_count] = cgap; g_count++;
        glyphs[g_count] = 10; g_gaps[g_count] = cgap; g_count++;
        glyphs[g_count] = mn / 10; g_gaps[g_count] = gap; g_count++;
        glyphs[g_count] = mn % 10; g_gaps[g_count] = cgap; g_count++;
        if (show_sec) {
            glyphs[g_count] = 10; g_gaps[g_count] = cgap; g_count++;
            glyphs[g_count] = sc / 10; g_gaps[g_count] = gap; g_count++;
            glyphs[g_count] = sc % 10; g_gaps[g_count] = 0.0; g_count++;
        }

        float total_w = 0.0;
        for (int i = 0; i < g_count; i++) {
            total_w += adv_lut[glyphs[i]];
            if (i + 1 < g_count) total_w += g_gaps[i];
        }
        float half_w = total_w * 0.5;
        if (abs(p_raw.y) > 1.15 || abs(p_raw.x) > half_w + 0.90 + 0.45 * slant) {
            return bg;
        }

        float colon_vis = (colon_mode == 0) ? 0.0
                        : (colon_mode == 1) ? 1.0
                        : (colon_mode == 3) ? ((u_clock.w < 0.5) ? 1.0 : 0.14)
                        : (0.20 + 0.80 * smoothstep(0.32, 0.68, 1.0 - abs(u_clock.w - 0.5) * 2.0));

        float x = -half_w;
        float glyph_a = 0.0;
        float glyph_glow = 0.0;
        // 128/160 = 0.80 cell aspect -> reciprocal 1.25 maps X proportionally.
        float uv_scale_x = cap_ratio * 1.25;
        float uv_scale_y = cap_ratio;
        for (int j = 0; j < g_count; j++) {
            int g_id = glyphs[j];
            float aw = adv_lut[g_id];
            float cx = x + aw * 0.5;
            float2 lp = p - float2(cx, 0.0);
            float u_cell = 0.5 + lp.x * uv_scale_x;
            float v_cell = 0.5 - lp.y * uv_scale_y;
            if (u_cell > 0.01 && u_cell < 0.99 && v_cell > 0.01 && v_cell < 0.99) {
                float tex_u = ((float)g_id + u_cell) / 11.0;
                float s = u_font_tex.SampleLevel(u_font_samp, float2(tex_u, v_cell), 0.0);
                float vis = (g_id == 10) ? colon_vis : 1.0;
                // Adjustable stroke boldness via smooth threshold shaping around 0.48.
                float thresh = lerp(0.62, 0.28, saturate((w_scale - 0.5) / 1.1));
                float alpha = smoothstep(max(thresh - 0.24, 0.0), min(thresh + 0.24, 1.0), s) * vis;
                glyph_a = max(glyph_a, alpha);
                glyph_glow = max(glyph_glow, s * vis);
            }
            x += aw + g_gaps[j];
        }

        float px = max(1.35 / max(u_res.y * scale, 1.0), 0.004);
        float3 col = bg.rgb;
        if (show_plate) {
            float plate_hw = half_w + 0.36 + 0.44 * slant;
            float d_plate = sd_round_box2(p_raw, float2(plate_hw, 0.80), 0.28);
            float pa = (1.0 - smoothstep(-px, px, d_plate)) * (dark_ink ? 0.78 : 0.74) * u_clock_pos.w;
            float rim_a = (1.0 - smoothstep(-px, px, abs(d_plate) - 0.012)) * 0.22 * u_clock_pos.w;
            col = lerp(col, plate_col, saturate(pa));
            col = lerp(col, fg, saturate(rim_a));
        }

        if (!dark_ink && u_clock_style.y > 0.005) {
            col += fg * glyph_glow * u_clock_style.y * 0.22 * u_clock_pos.w;
        }
        float shadow_box = sd_round_box2(p_raw, float2(half_w + 0.14, 0.52), 0.2);
        col = lerp(col, halo_col, saturate(exp(-max(shadow_box, 0.0) * 5.0) * (dark_ink ? 0.08 : 0.18) * u_clock_pos.w * (show_plate ? 0.0 : 1.0)));
        col = lerp(col, fg, saturate(glyph_a * u_clock_pos.w));
        return float4(saturate(col), bg.a);
    }

    // Digital Faces: Quartz (0), Tube (1), Matrix 5x7 (2)
    float scale = 0.145 * size;
    float2 p_raw = float2((uv.x - u_clock_pos.x) * aspect, -(uv.y - u_clock_pos.y)) / scale;
    // Apply optional italic slant around horizontal midline (backing plate stays crisp & upright).
    float2 p = float2(p_raw.x - p_raw.y * slant, p_raw.y);

    if (!use_24h) {
        hr = hr % 12;
        if (hr == 0) hr = 12;
    }
    int h0 = hr / 10;
    int h1 = hr % 10;
    bool hide_lead = (!lead_zero && h0 == 0);

    bool is_mat = (face_style == 2);
    float d_w = is_mat ? 0.620 : 0.508;
    float d_gap = (is_mat ? 0.165 : 0.160) * gap_scale;
    float c_gap = (is_mat ? 0.175 : 0.180) * gap_scale;
    float c_half = is_mat ? 0.048 : 0.046;
    int n_dig = show_sec ? (hide_lead ? 5 : 6) : (hide_lead ? 3 : 4);
    int n_col = show_sec ? 2 : 1;
    int n_dgap = show_sec ? (hide_lead ? 2 : 3) : (hide_lead ? 1 : 2);
    float total_w = (float)n_dig * d_w + (float)n_dgap * d_gap + (float)n_col * (c_half * 2.0 + c_gap * 2.0);
    float half_w = total_w * 0.5;

    if (abs(p.y) > 1.05 || abs(p.x) > half_w + 0.72) {
        return bg;
    }

    float x = -half_w;
    float d_on = 1e5;
    float d_off = 1e5;
    float dg_on, dg_off;
    bool tube = (face_style == 1);

    if (!hide_lead) {
        if (is_mat) sd_matrix_digit_pair(p - float2(x + d_w * 0.5, 0.0), h0, w_scale, dg_on, dg_off);
        else sd_7seg_digit_pair(p - float2(x + d_w * 0.5, 0.0), h0, w_scale, tube, dg_on, dg_off);
        d_on = min(d_on, dg_on);
        d_off = min(d_off, dg_off);
        x += d_w + d_gap;
    }

    if (is_mat) sd_matrix_digit_pair(p - float2(x + d_w * 0.5, 0.0), h1, w_scale, dg_on, dg_off);
    else sd_7seg_digit_pair(p - float2(x + d_w * 0.5, 0.0), h1, w_scale, tube, dg_on, dg_off);
    d_on = min(d_on, dg_on);
    d_off = min(d_off, dg_off);
    x += d_w;

    float d_col = sd_colon(p - float2(x + c_gap + c_half, 0.0), w_scale, face_style);
    x += c_gap * 2.0 + c_half * 2.0;

    if (is_mat) sd_matrix_digit_pair(p - float2(x + d_w * 0.5, 0.0), mn / 10, w_scale, dg_on, dg_off);
    else sd_7seg_digit_pair(p - float2(x + d_w * 0.5, 0.0), mn / 10, w_scale, tube, dg_on, dg_off);
    d_on = min(d_on, dg_on);
    d_off = min(d_off, dg_off);
    x += d_w + d_gap;

    if (is_mat) sd_matrix_digit_pair(p - float2(x + d_w * 0.5, 0.0), mn % 10, w_scale, dg_on, dg_off);
    else sd_7seg_digit_pair(p - float2(x + d_w * 0.5, 0.0), mn % 10, w_scale, tube, dg_on, dg_off);
    d_on = min(d_on, dg_on);
    d_off = min(d_off, dg_off);

    if (show_sec) {
        x += d_w;
        d_col = min(d_col, sd_colon(p - float2(x + c_gap + c_half, 0.0), w_scale, face_style));
        x += c_gap * 2.0 + c_half * 2.0;

        if (is_mat) sd_matrix_digit_pair(p - float2(x + d_w * 0.5, 0.0), sc / 10, w_scale, dg_on, dg_off);
        else sd_7seg_digit_pair(p - float2(x + d_w * 0.5, 0.0), sc / 10, w_scale, tube, dg_on, dg_off);
        d_on = min(d_on, dg_on);
        d_off = min(d_off, dg_off);
        x += d_w + d_gap;

        if (is_mat) sd_matrix_digit_pair(p - float2(x + d_w * 0.5, 0.0), sc % 10, w_scale, dg_on, dg_off);
        else sd_7seg_digit_pair(p - float2(x + d_w * 0.5, 0.0), sc % 10, w_scale, tube, dg_on, dg_off);
        d_on = min(d_on, dg_on);
        d_off = min(d_off, dg_off);
    }

    float px = max(1.35 / max(u_res.y * scale, 1.0), 0.004);
    float colon_vis = (colon_mode == 0) ? 0.0
                    : (colon_mode == 1) ? 1.0
                    : (colon_mode == 3) ? ((u_clock.w < 0.5) ? 1.0 : 0.14)
                    : (0.20 + 0.80 * smoothstep(0.32, 0.68, 1.0 - abs(u_clock.w - 0.5) * 2.0));

    float d_all = (colon_mode == 0) ? d_on : min(d_on, d_col);

    float3 col = bg.rgb;
    if (show_plate) {
        float plate_hw = half_w + 0.34 + 0.44 * slant;
        float d_plate = sd_round_box2(p_raw, float2(plate_hw, 0.72), 0.26);
        float pa = (1.0 - smoothstep(-px, px, d_plate)) * (dark_ink ? 0.78 : 0.74) * u_clock_pos.w;
        float rim_a = (1.0 - smoothstep(-px, px, abs(d_plate) - 0.012)) * 0.22 * u_clock_pos.w;
        col = lerp(col, plate_col, saturate(pa));
        col = lerp(col, fg, saturate(rim_a));
    }

    float shadow_a = dark_ink
        ? exp(-max(d_all, 0.0) * 11.5) * 0.14 * u_clock_pos.w
        : exp(-max(d_all, 0.0) * 6.5) * 0.34 * u_clock_pos.w;
    col = lerp(col, halo_col, saturate(shadow_a));

    if (ghost_amt > 0.001) {
        float ghost_a = (1.0 - smoothstep(-px, px, d_off)) * ghost_amt * u_clock_pos.w;
        col = lerp(col, fg, saturate(ghost_a));
    }

    float digit_a = 1.0 - smoothstep(-px, px, d_on);
    float colon_a = (1.0 - smoothstep(-px, px, d_col)) * colon_vis;
    float mask = max(digit_a, colon_a);

    if (!dark_ink) {
        float glow_d = (colon_vis < 0.45) ? d_on : d_all;
        float glow_a = exp(-max(glow_d, 0.0) * 8.5) * u_clock_style.y * 0.42 * u_clock_pos.w;
        col += fg * glow_a;
    }

    col = lerp(col, fg, saturate(mask * u_clock_pos.w));
    return float4(saturate(col), bg.a);
}

float4 ps_main(VSOut inp) : SV_Target {
    float4 bg = bloom_bg_main(inp);
    return apply_sdf_clock(bg, inp.uv);
}
"#;

fn pixel_shader_source(id: &str) -> Result<String> {
    let body = match id {
        "aurora_silk" => PS_AURORA_SILK,
        "liquid_glass" => PS_LIQUID_GLASS,
        "plasma_orchid" => PS_PLASMA_ORCHID,
        "topo_dark" => PS_TOPO_DARK,
        "topo_mono" => PS_TOPO_MONO,
        "topo_amber" => PS_TOPO_AMBER,
        "ink_topo" => PS_INK_TOPO,
        "signal_scanlines" => PS_SIGNAL_SCANLINES,
        "dot_matrix" => PS_DOT_MATRIX,
        "bayer_dither" => PS_BAYER_DITHER,
        "swiss_halftone" => PS_SWISS_HALFTONE,
        "satin_glass" => PS_SATIN_GLASS,
        other => anyhow::bail!("Unknown built-in shader: {other}"),
    };
    let wrapped_body = body.replace(
        "float4 ps_main(VSOut inp) : SV_Target",
        "float4 bloom_bg_main(VSOut inp)",
    );
    Ok(format!("{HLSL_COMMON}\n{wrapped_body}\n{HLSL_CLOCK_POST}"))
}

pub(crate) fn compile_hlsl(source: &str, entry: &str, target: &str) -> Result<ID3DBlob> {
    let entry_c = std::ffi::CString::new(entry)?;
    let target_c = std::ffi::CString::new(target)?;
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            source.as_ptr() as *const _,
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_c.as_ptr() as *const u8),
            PCSTR(target_c.as_ptr() as *const u8),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = hr {
        let msg = errors
            .map(|b| unsafe {
                let ptr = b.GetBufferPointer() as *const u8;
                let len = b.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
            })
            .unwrap_or_default();
        anyhow::bail!("HLSL compile ({entry}/{target}) failed: {e}: {msg}");
    }
    code.context("D3DCompile returned empty bytecode")
}

fn custom_hlsl_pixel_source(path: &Path) -> Result<String> {
    const MAX_HLSL_BYTES: u64 = 256 * 1024;
    let meta = std::fs::metadata(path)
        .with_context(|| format!("read custom shader metadata {}", path.display()))?;
    if meta.len() > MAX_HLSL_BYTES {
        anyhow::bail!("Custom .hlsl shader exceeds 256 KB safety limit.");
    }
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read custom shader {}", path.display()))?;
    let src = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    if src.contains("cbuffer") && src.contains("ps_main") {
        return Ok(src.to_string());
    }
    if src.contains("ps_main") {
        let wrapped = src.replace(
            "float4 ps_main(VSOut inp) : SV_Target",
            "float4 bloom_bg_main(VSOut inp)",
        );
        return Ok(format!("{HLSL_COMMON}\n{wrapped}\n{HLSL_CLOCK_POST}"));
    }
    if src.contains("renderShader") {
        return Ok(format!(
            "{HLSL_COMMON}\n{src}\nfloat4 bloom_bg_main(VSOut inp) {{ return float4(finish_color(renderShader(inp.uv).rgb, inp.pos.xy), 1.0); }}\n{HLSL_CLOCK_POST}"
        ));
    }
    anyhow::bail!("Custom .hlsl shader must define renderShader(float2 uv) or ps_main(VSOut inp).")
}

fn compile_shader_pair(
    device: &ID3D11Device,
    shader_id: &str,
    custom_path: Option<&Path>,
) -> Result<(ID3D11VertexShader, ID3D11PixelShader)> {
    let ps_src = match custom_path {
        Some(p) => custom_hlsl_pixel_source(p)?,
        None => pixel_shader_source(shader_id)?,
    };
    let vs_blob = compile_hlsl(VS_SRC, "vs_main", "vs_5_0")
        .or_else(|_| compile_hlsl(VS_SRC, "vs_main", "vs_4_0"))?;
    let ps_blob = compile_hlsl(&ps_src, "ps_main", "ps_5_0")
        .or_else(|_| compile_hlsl(&ps_src, "ps_main", "ps_4_0"))?;
    unsafe {
        let vs_slice = std::slice::from_raw_parts(
            vs_blob.GetBufferPointer() as *const u8,
            vs_blob.GetBufferSize(),
        );
        let ps_slice = std::slice::from_raw_parts(
            ps_blob.GetBufferPointer() as *const u8,
            ps_blob.GetBufferSize(),
        );
        let mut vs: Option<ID3D11VertexShader> = None;
        let mut ps: Option<ID3D11PixelShader> = None;
        device.CreateVertexShader(vs_slice, None, Some(&mut vs))?;
        device.CreatePixelShader(ps_slice, None, Some(&mut ps))?;
        Ok((
            vs.context("CreateVertexShader returned None")?,
            ps.context("CreatePixelShader returned None")?,
        ))
    }
}

pub(crate) fn create_constant_buffer(
    device: &ID3D11Device,
    initial: &ShaderConstants,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of::<ShaderConstants>() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: initial as *const ShaderConstants as *const _,
        ..Default::default()
    };
    let mut cb: Option<ID3D11Buffer> = None;
    unsafe {
        device.CreateBuffer(&desc, Some(&init), Some(&mut cb))?;
    }
    cb.context("CreateBuffer failed")
}

#[inline]
pub(crate) unsafe fn upload_shader_cb(
    context: &ID3D11DeviceContext,
    cb: &ID3D11Buffer,
    constants: &ShaderConstants,
) {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if context
        .Map(cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
        .is_ok()
        && !mapped.pData.is_null()
    {
        std::ptr::copy_nonoverlapping(
            constants as *const ShaderConstants as *const u8,
            mapped.pData as *mut u8,
            std::mem::size_of::<ShaderConstants>(),
        );
        context.Unmap(cb, 0);
    }
}

pub struct ShaderWallpaperPlayer {
    shader_id: String,
    source_path: PathBuf,
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    waitable_handle: Option<OwnedHandle>,
    _dcomp: Option<DCompState>,
    swap_chain: IDXGISwapChain1,
    hwnd: OwnedHwnd,
    frame_slot_ready: bool,
    render_mode: &'static str,
    monitor_bounds: (i32, i32, i32, i32),
    target_width: u32,
    target_height: u32,
    paused: bool,
    params: ShaderParams,
    accent: AccentMode,
    clock: ClockConfig,
    font_atlas: Option<FontAtlas>,
    time_offset: f64,
    last_tick: Instant,
    force_one_frame: bool,
    mouse_smooth: [f32; 2],
    interactive: bool,
    audio_reactive: bool,
}

pub struct ShaderOptions<'a> {
    pub params: ShaderParams,
    pub accent: AccentMode,
    pub clock: &'a ClockConfig,
    pub interactive: bool,
    pub audio_reactive: bool,
}

impl ShaderWallpaperPlayer {
    pub fn new(
        host: DesktopHost,
        monitor: &MonitorInfo,
        shader_path: &Path,
        shader_id: &str,
        opts: ShaderOptions<'_>,
    ) -> Result<Self> {
        let ShaderOptions {
            params,
            accent,
            clock,
            interactive,
            audio_reactive,
        } = opts;
        let hwnd = OwnedHwnd(create_host_window(monitor)?);
        attach_to_desktop(hwnd.raw(), host, monitor)?;

        let target_width = monitor.width.max(1) as u32;
        let target_height = monitor.height.max(1) as u32;
        let d3d_device = create_d3d11_device()?;
        let context = unsafe { d3d_device.GetImmediateContext()? };
        let custom_path = if shader_id.is_empty() {
            Some(shader_path)
        } else {
            None
        };
        let (vs, ps) = compile_shader_pair(&d3d_device, shader_id, custom_path)?;

        let clean_params = params.clamped();
        let clean_clock = clock.clone().clamped();
        let font_atlas = if clean_clock.style == ClockStyle::Font {
            build_font_atlas(&d3d_device, &clean_clock.font_family, clean_clock.font_weight).ok()
        } else {
            None
        };
        let adv = font_atlas.as_ref().map(|a| a.adv).unwrap_or(DEFAULT_FONT_ADV);
        let epoch_t = shared_shader_epoch().elapsed().as_secs_f64();
        let init_cb = ShaderConstants::from_state(
            [target_width as f32, target_height as f32],
            (epoch_t * clean_params.speed as f64) as f32,
            clean_params,
            accent,
            local_clock_vec4(),
            &clean_clock,
            adv,
            [-1.0; 4],
            [0.0; 4],
        );
        let cb = create_constant_buffer(&d3d_device, &init_cb)?;
        let (swap_chain, waitable_handle, dcomp, render_mode) =
            create_swap_chain(&d3d_device, hwnd.raw(), target_width, target_height)?;

        Ok(Self {
            shader_id: shader_id.to_string(),
            source_path: shader_path.to_path_buf(),
            d3d_device,
            context,
            vs,
            ps,
            cb,
            waitable_handle,
            _dcomp: dcomp,
            swap_chain,
            hwnd,
            frame_slot_ready: false,
            render_mode,
            monitor_bounds: (monitor.left, monitor.top, monitor.width, monitor.height),
            target_width,
            target_height,
            paused: false,
            params: clean_params,
            accent,
            clock: clean_clock,
            font_atlas,
            time_offset: epoch_t * clean_params.speed as f64,
            last_tick: Instant::now(),
            force_one_frame: true,
            mouse_smooth: [0.5, 0.5],
            interactive,
            audio_reactive,
        })
    }

    pub fn set_interactive(&mut self, interactive: bool) {
        if self.interactive != interactive {
            self.interactive = interactive;
            if !interactive {
                self.mouse_smooth = [0.5, 0.5];
                self.force_one_frame = true;
            }
        }
    }

    pub fn set_audio_reactive(&mut self, enabled: bool) {
        self.audio_reactive = enabled;
    }

    pub fn render_mode(&self) -> &'static str {
        self.render_mode
    }

    pub fn shader_id(&self) -> &str {
        &self.shader_id
    }

    pub fn monitor_bounds(&self) -> (i32, i32, i32, i32) {
        self.monitor_bounds
    }

    pub fn source_path(&self) -> PathBuf {
        self.source_path.clone()
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        self.last_tick = Instant::now();
    }

    pub fn set_params(&mut self, params: ShaderParams, accent: AccentMode, clock: &ClockConfig) {
        let clamped = params.clamped();
        let clamped_clock = clock.clone().clamped();
        if self.params != clamped || self.accent != accent || self.clock != clamped_clock {
            let need_atlas = clamped_clock.style == ClockStyle::Font
                && self
                    .font_atlas
                    .as_ref()
                    .map(|a| {
                        a.key.0 != clamped_clock.font_family
                            || a.key.1 != clamped_clock.font_weight
                    })
                    .unwrap_or(true);
            if need_atlas {
                self.font_atlas = build_font_atlas(
                    &self.d3d_device,
                    &clamped_clock.font_family,
                    clamped_clock.font_weight,
                )
                .ok();
            } else if clamped_clock.style != ClockStyle::Font {
                self.font_atlas = None;
            }
            self.params = clamped;
            self.accent = accent;
            self.clock = clamped_clock;
            self.force_one_frame = true;
        }
    }

    pub fn tick_frame(&mut self) -> TickOutcome {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f64()
            .min(0.1);
        self.last_tick = now;

        if self.paused && !self.force_one_frame {
            return TickOutcome::Idle;
        }
        if !self.paused {
            self.time_offset += dt * self.params.speed as f64;
        }

        unsafe {
            if !consume_waitable_slot(&mut self.frame_slot_ready, self.waitable_handle.as_ref()) {
                return TickOutcome::Skipped;
            }

            let backbuffer: ID3D11Texture2D = match self.swap_chain.GetBuffer(0) {
                Ok(bb) => bb,
                Err(e) => {
                    let hr = e.code().0;
                    if is_dxgi_device_lost_hr(hr) {
                        return TickOutcome::DeviceLost(self.device_removed_reason_or(hr));
                    }
                    return TickOutcome::Skipped;
                }
            };

            let mut rtv: Option<ID3D11RenderTargetView> = None;
            if let Err(e) = self
                .d3d_device
                .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))
            {
                let hr = e.code().0;
                if is_dxgi_device_lost_hr(hr) {
                    return TickOutcome::DeviceLost(self.device_removed_reason_or(hr));
                }
                return TickOutcome::Skipped;
            }
            let Some(rtv) = rtv else {
                return TickOutcome::Skipped;
            };

            let adv = self
                .font_atlas
                .as_ref()
                .map(|a| a.adv)
                .unwrap_or(DEFAULT_FONT_ADV);
            let mut mouse = [-1.0f32; 4];
            let mut pt = windows::Win32::Foundation::POINT::default();
            if !self.paused
                && self.interactive
                && windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).is_ok()
            {
                let (left, top, width, height) = self.monitor_bounds;
                if width > 0
                    && height > 0
                    && pt.x >= left
                    && pt.x < left + width
                    && pt.y >= top
                    && pt.y < top + height
                {
                    let nx = ((pt.x - left) as f32 / width as f32).clamp(0.0, 1.0);
                    let ny = ((pt.y - top) as f32 / height as f32).clamp(0.0, 1.0);
                    let k = (1.0 - (-dt as f32 * 9.0).exp()).clamp(0.05, 1.0);
                    self.mouse_smooth[0] += (nx - self.mouse_smooth[0]) * k;
                    self.mouse_smooth[1] += (ny - self.mouse_smooth[1]) * k;
                    mouse = [nx, ny, self.mouse_smooth[0], self.mouse_smooth[1]];
                }
            }
            let audio = if self.audio_reactive && !self.paused {
                crate::platform::windows_backend::audio::sample_audio_bands()
            } else {
                [0.0; 4]
            };
            let constants = ShaderConstants::from_state(
                [self.target_width as f32, self.target_height as f32],
                self.time_offset as f32,
                self.params,
                self.accent,
                local_clock_vec4(),
                &self.clock,
                adv,
                mouse,
                audio,
            );
            upload_shader_cb(&self.context, &self.cb, &constants);

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.target_width as f32,
                Height: self.target_height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            self.context.RSSetViewports(Some(&[vp]));
            self.context
                .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&self.vs, None);
            self.context.PSSetShader(&self.ps, None);
            self.context
                .PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            if let Some(atlas) = &self.font_atlas {
                self.context
                    .PSSetShaderResources(0, Some(&[Some(atlas.srv.clone())]));
                self.context
                    .PSSetSamplers(0, Some(&[Some(atlas.sampler.clone())]));
            }
            self.context.Draw(3, 0);

            let flags = if self.waitable_handle.is_some() {
                DXGI_PRESENT(0)
            } else {
                DXGI_PRESENT_DO_NOT_WAIT
            };
            let hr = self.swap_chain.Present(0, flags);
            if hr.is_err() {
                if hr == DXGI_ERROR_WAS_STILL_DRAWING {
                    return TickOutcome::Skipped;
                }
                if is_dxgi_device_lost_hr(hr.0) {
                    return TickOutcome::DeviceLost(self.device_removed_reason_or(hr.0));
                }
                return TickOutcome::Skipped;
            }

            self.frame_slot_ready = false;
            self.force_one_frame = false;
            let _ = self.hwnd.raw();
            TickOutcome::Presented
        }
    }

    fn device_removed_reason_or(&self, fallback_hr: i32) -> i32 {
        unsafe {
            match self.d3d_device.GetDeviceRemovedReason() {
                Ok(()) => fallback_hr,
                Err(e) => e.code().0,
            }
        }
    }
}

/// Renders an exact 480x270 JPEG thumbnail directly through the real HLSL shader on D3D11.
pub fn ensure_shader_thumbnail(shader_id: &str) -> Option<PathBuf> {
    let meta = find_builtin_shader(shader_id)?;
    let thumbs_dir = AppConfig::thumbs_dir();
    std::fs::create_dir_all(&thumbs_dir).ok()?;
    let out_path = thumbs_dir.join(meta.thumb_file);
    if out_path.exists() {
        return Some(out_path);
    }

    render_shader_preview_to_jpeg(shader_id, None, meta.preview_time, &out_path).ok()?;
    Some(out_path)
}

pub fn render_custom_shader_thumbnail(source_path: &Path, out_path: &Path) -> Result<()> {
    render_shader_preview_to_jpeg("", Some(source_path), 4.2, out_path)
}

fn render_shader_preview_to_jpeg(
    shader_id: &str,
    custom_path: Option<&Path>,
    preview_time: f32,
    out_path: &Path,
) -> Result<()> {
    const W: u32 = 480;
    const H: u32 = 270;

    let device = create_d3d11_device()?;
    let context = unsafe { device.GetImmediateContext()? };
    let (vs, ps) = compile_shader_pair(&device, shader_id, custom_path)?;

    let constants = ShaderConstants::from_state(
        [W as f32, H as f32],
        preview_time,
        ShaderParams::default(),
        AccentMode::Teal,
        [10.0, 24.0, 36.0, 0.25],
        &ClockConfig::default(),
        DEFAULT_FONT_ADV,
        [-1.0; 4],
        [0.0; 4],
    );
    let cb = create_constant_buffer(&device, &constants)?;

    let rt_desc = D3D11_TEXTURE2D_DESC {
        Width: W,
        Height: H,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..rt_desc
    };

    unsafe {
        let mut rt_tex: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&rt_desc, None, Some(&mut rt_tex))?;
        let rt_tex = rt_tex.context("CreateTexture2D RT failed")?;

        let mut staging: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
        let staging = staging.context("CreateTexture2D staging failed")?;

        let mut rtv: Option<ID3D11RenderTargetView> = None;
        device.CreateRenderTargetView(&rt_tex, None, Some(&mut rtv))?;
        let rtv = rtv.context("CreateRenderTargetView failed")?;

        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: W as f32,
            Height: H as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        context.RSSetViewports(Some(&[vp]));
        context.OMSetRenderTargets(Some(&[Some(rtv)]), None);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.VSSetShader(&vs, None);
        context.PSSetShader(&ps, None);
        context.PSSetConstantBuffers(0, Some(&[Some(cb)]));
        context.Draw(3, 0);
        context.CopyResource(&staging, &rt_tex);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let mut rgb = vec![0u8; (W * H * 3) as usize];
        let src_ptr = mapped.pData as *const u8;
        let pitch = mapped.RowPitch as usize;
        for y in 0..H as usize {
            let row = std::slice::from_raw_parts(src_ptr.add(y * pitch), (W * 4) as usize);
            let dst_row = &mut rgb[y * (W as usize * 3)..(y + 1) * (W as usize * 3)];
            for x in 0..W as usize {
                let s = x * 4;
                let d = x * 3;
                dst_row[d] = row[s + 2];
                dst_row[d + 1] = row[s + 1];
                dst_row[d + 2] = row[s];
            }
        }
        context.Unmap(&staging, 0);

        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_raw(W, H, rgb).context("ImageBuffer creation failed")?;
        let tmp = out_path.with_extension("jpg.tmp");
        {
            let mut file = std::fs::File::create(&tmp)?;
            let mut enc = JpegEncoder::new_with_quality(&mut file, 88);
            enc.encode_image(&img)?;
        }
        if out_path.exists() {
            let _ = std::fs::remove_file(out_path);
        }
        std::fs::rename(&tmp, out_path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_hlsl_shaders_compile_cleanly() {
        let vs = compile_hlsl(VS_SRC, "vs_main", "vs_5_0");
        assert!(vs.is_ok(), "VS failed: {:?}", vs.err());
        assert_eq!(std::mem::size_of::<ShaderConstants>(), 240);
        assert_eq!(std::mem::size_of::<ShaderConstants>() % 16, 0);
        for shader in BUILTIN_SHADERS {
            let src = pixel_shader_source(shader.id).expect("source");
            let res = compile_hlsl(&src, "ps_main", "ps_5_0");
            assert!(
                res.is_ok(),
                "Shader {} failed to compile: {:?}",
                shader.id,
                res.err()
            );
        }

        // Verify minimal sideloaded custom .hlsl snippet compiles with u_mouse & u_audio.
        let tmp = std::env::temp_dir().join(format!("bloom_custom_test_{}.hlsl", std::process::id()));
        std::fs::write(
            &tmp,
            "float4 renderShader(float2 uv) { float pulse = u_audio.x * 0.4 + 0.1; float glow = exp(-length(uv - u_mouse.zw) * 6.0); return float4(uv.x * pulse, uv.y * 0.5, glow, 1.0); }",
        )
        .unwrap();
        let custom_src = custom_hlsl_pixel_source(&tmp).expect("custom wrap");
        let _ = std::fs::remove_file(&tmp);
        let custom_res = compile_hlsl(&custom_src, "ps_main", "ps_5_0");
        assert!(custom_res.is_ok(), "Custom HLSL failed: {:?}", custom_res.err());
    }
}
