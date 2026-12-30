//! Pure-Rust + Direct3D 11 interactive water-ripple & living-pond shader player for any static
//! image paired with a `.ripple.json` sidecar. Zero Chromium / WebView2, zero new external crates.
//!
//! Features:
//! - Up to 12 simultaneous expanding concentric wave rings with Snell-style UV refraction & glints.
//! - True looping swimming sprites (smooth Catmull-Rom pond paths, tangent heading, soft underwater
//!   shadow, S-curve body/tail spine wave, live submerged ripple refraction, & tap-to-scatter!).
//! - Mouse tap/click burst ripples + smooth glide wake (strictly gated to bare desktop & Mouse On).
//! - Audio-reactive pond ripples triggered by WASAPI loopback bass transients + mid/treble shimmer.

use super::pkg_physics::is_cursor_over_desktop;
use super::player::{
    consume_waitable_slot, create_d3d11_device, create_host_window, create_swap_chain,
    is_dxgi_device_lost_hr, DCompState, OwnedHwnd,
};
use super::shader::{compile_hlsl, VS_SRC};
use super::{attach_to_desktop, DesktopHost, OwnedHandle};
use crate::config::{FitMode, ShaderParams};
use crate::platform::{MonitorInfo, TickOutcome};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Instant;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGISwapChain1, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT, DXGI_PRESENT_DO_NOT_WAIT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

const MAX_RIPPLES: usize = 12;
const MAX_SWIMMERS: usize = 4;
const MAX_PADS: usize = 12;
const MAX_SPRITES: usize = 6;

#[derive(Debug, Clone, Deserialize)]
pub struct RippleSwimmer {
    pub head: [f32; 2],
    pub tail: [f32; 2],
    #[serde(default = "default_swimmer_radius")]
    pub radius: f32,
    #[serde(default)]
    pub phase: f32,
    #[serde(default = "default_one")]
    pub speed: f32,
    #[serde(default = "default_swimmer_amp")]
    pub amp: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RippleSpriteSpec {
    pub image: String,
    #[serde(default = "default_sprite_scale")]
    pub scale: f32,
    #[serde(default = "default_sprite_speed")]
    pub speed: f32,
    #[serde(default = "default_swim_rate")]
    pub swim_rate: f32,
    #[serde(default)]
    pub phase: f32,
    #[serde(default)]
    pub path: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RipplePad {
    pub pos: [f32; 2],
    #[serde(default = "default_pad_radius")]
    pub radius: f32,
    #[serde(default)]
    pub phase: f32,
    #[serde(default)]
    pub kind: String, // "pad" | "lotus" | "bud" | "plant"
}

fn pad_kind_code(kind: &str) -> u8 {
    match kind.trim().to_ascii_lowercase().as_str() {
        "lotus" | "flower" => 1,
        "bud" => 2,
        "plant" | "weed" | "leaf" => 3,
        _ => 0,
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RippleConfig {
    pub image: String,
    #[serde(default = "default_one")]
    pub water_intensity: f32,
    #[serde(default = "default_caustics")]
    pub caustics: f32,
    #[serde(default = "default_true")]
    pub audio_ripples: bool,
    #[serde(default)]
    pub swimmers: Vec<RippleSwimmer>,
    #[serde(default)]
    pub sprites: Vec<RippleSpriteSpec>,
    #[serde(default)]
    pub pads: Vec<RipplePad>,
    #[serde(default)]
    pub emitters: Vec<[f32; 2]>,
}

fn default_one() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}
fn default_swimmer_radius() -> f32 {
    0.10
}
fn default_swimmer_amp() -> f32 {
    0.015
}
fn default_sprite_scale() -> f32 {
    0.32
}
fn default_sprite_speed() -> f32 {
    0.045
}
fn default_swim_rate() -> f32 {
    3.2
}
fn default_pad_radius() -> f32 {
    0.12
}
fn default_caustics() -> f32 {
    0.42
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct RippleConstants {
    res: [f32; 4],                       // x=target_w, y=target_h, z=img_w, w=img_h
    time_vec: [f32; 4],                  // x=time, y=intensity, z=caustics, w=fit_mode
    counts: [f32; 4],                    // x=swimmer_count, y=pad_count, z=0, w=0
    audio: [f32; 4],                     // x=bass, y=mid, z=treble, w=rms
    ripples: [[f32; 4]; MAX_RIPPLES],    // x=uv_x, y=uv_y, z=age_secs, w=strength
    swimmers: [[f32; 4]; MAX_SWIMMERS],  // x=hx, y=hy, z=tx, w=ty
    swim_meta: [[f32; 4]; MAX_SWIMMERS], // x=radius, y=phase, z=speed, w=amp
    pads: [[f32; 4]; MAX_PADS],          // x=px, y=py, z=radius, w=kind (0=pad,1=lotus,2=bud,3=plant)
    pad_dyn: [[f32; 4]; MAX_PADS],       // x=off_x, y=off_y, z=angle_rad, w=bob_scale
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct SpriteConstants {
    res: [f32; 4],                    // x=target_w, y=target_h, z=img_w, w=img_h
    pose: [f32; 4],                   // x=pos_u, y=pos_v, z=heading_rad, w=scale
    anim: [f32; 4],                   // x=swim_phase, y=fit_mode, z=is_shadow, w=opacity
    ripples: [[f32; 4]; MAX_RIPPLES], // x=uv_x, y=uv_y, z=age_secs, w=strength
}

const RIPPLE_PS_SRC: &str = r#"
cbuffer RippleCB : register(b0) {
    float4 u_res;
    float4 u_time_vec;
    float4 u_counts;
    float4 u_audio;
    float4 u_ripples[12];
    float4 u_swimmers[4];
    float4 u_swim_meta[4];
    float4 u_pads[12];
    float4 u_pad_dyn[12];
};

Texture2D u_bg : register(t0);
SamplerState u_samp : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

float2 fit_uv(float2 uv) {
    float src_ar = u_res.z / max(u_res.w, 1.0);
    float dst_ar = u_res.x / max(u_res.y, 1.0);
    float mode = u_time_vec.w;
    if (mode < 0.5) {
        if (dst_ar > src_ar) {
            float scale = src_ar / dst_ar;
            return float2(uv.x, (uv.y - 0.5) * scale + 0.5);
        } else {
            float scale = dst_ar / src_ar;
            return float2((uv.x - 0.5) * scale + 0.5, uv.y);
        }
    } else if (mode < 1.5) {
        if (dst_ar > src_ar) {
            float scale = dst_ar / src_ar;
            return float2((uv.x - 0.5) * scale + 0.5, uv.y);
        } else {
            float scale = src_ar / dst_ar;
            return float2(uv.x, (uv.y - 0.5) * scale + 0.5);
        }
    }
    return uv;
}

float hash21(float2 p) {
    p = frac(p * float2(127.1, 311.7));
    p += dot(p, p + 34.5);
    return frac(p.x * p.y);
}

float vnoise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    return lerp(
        lerp(hash21(i), hash21(i + float2(1.0, 0.0)), u.x),
        lerp(hash21(i + float2(0.0, 1.0)), hash21(i + float2(1.0, 1.0)), u.x),
        u.y
    );
}

float caustic_net(float2 p, float t) {
    float a = vnoise(p * 6.5 + float2(t * 0.22, -t * 0.14));
    float b = vnoise(p * 9.0 + float2(-t * 0.18, t * 0.24) + a * 0.65);
    float ridge = 1.0 - abs(a - b) * 2.4;
    return pow(saturate(ridge), 4.0);
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 suv = fit_uv(inp.uv);
    if (suv.x < 0.0 || suv.x > 1.0 || suv.y < 0.0 || suv.y > 1.0) {
        return float4(0.04, 0.07, 0.08, 1.0);
    }

    float aspect = u_res.z / max(u_res.w, 1.0);
    float t = u_time_vec.x;
    float intensity = clamp(u_time_vec.y, 0.0, 2.2);
    float caustic_amt = clamp(u_time_vec.z, 0.0, 1.0);
    float bass = u_audio.x;
    float mid = u_audio.y;
    float treble = u_audio.z;

    float2 wave_grad = float2(0.0, 0.0);
    float crest_glint = 0.0;

    [unroll] for (int i = 0; i < 12; i++) {
        float4 rp = u_ripples[i];
        float str = rp.w;
        float age = rp.z;
        if (str > 0.002 && age >= 0.0 && age < 4.2) {
            float2 dv = suv - rp.xy;
            dv.x *= aspect;
            float dist = length(dv);
            float radius = age * 0.28;
            float ring_d = dist - radius;
            float env = exp(-ring_d * ring_d * 76.0)
                      * exp(-age * 0.84)
                      * smoothstep(0.0, 0.05, age)
                      * str;
            if (env > 0.0008 && dist > 0.001) {
                float phase = ring_d * 74.0;
                float d_wave = cos(phase) * 74.0 * env * 0.00024;
                float2 dir = dv / dist;
                wave_grad += float2(dir.x / aspect, dir.y) * d_wave;
                float crest = pow(saturate(sin(phase)), 3.0) * env;
                crest_glint += crest * 0.26;
            }
        }
    }

    float amb_gain = (0.0010 + 0.0014 * mid) * intensity;
    float2 amb_p = float2(suv.x * aspect, suv.y);
    float wx = sin(amb_p.x * 26.0 + t * 1.15 + cos(amb_p.y * 19.0 - t * 0.85) * 0.9);
    float wy = cos(amb_p.y * 23.0 - t * 1.02 + sin(amb_p.x * 21.0 + t * 0.78) * 0.8);
    wave_grad += float2(wx, wy) * amb_gain;

    // Optional legacy in-place swimmers (used when no separate sprite layers are configured).
    float2 fish_disp = float2(0.0, 0.0);
    int s_cnt = (int)floor(u_counts.x + 0.5);
    [unroll] for (int si = 0; si < 4; si++) {
        if (si < s_cnt) {
            float4 sw = u_swimmers[si];
            float4 sm = u_swim_meta[si];
            float2 h = float2(sw.x * aspect, sw.y);
            float2 tl = float2(sw.z * aspect, sw.w);
            float2 p = float2(suv.x * aspect, suv.y);
            float2 axis = tl - h;
            float len = max(length(axis), 0.001);
            float2 fwd = axis / len;
            float2 perp = float2(-fwd.y, fwd.x);
            float2 rel = p - h;
            float along = dot(rel, fwd) / len;
            float side = dot(rel, perp);
            float body_w = sm.x * (0.68 + 0.38 * smoothstep(0.0, 0.85, along) - 0.16 * smoothstep(0.85, 1.32, along));
            float u_clamped = clamp(along, 0.0, 1.15);
            float norm_u = (along - 0.48) / 0.68;
            float norm_v = side / max(body_w, 0.02);
            float mask = 1.0 - smoothstep(0.32, 1.08, norm_u * norm_u + norm_v * norm_v);
            if (mask > 0.001) {
                float speed = sm.z * (1.0 + 0.25 * bass);
                float s_curve = sin(t * 2.55 * speed + sm.y - u_clamped * 4.9);
                float flex = pow(saturate(u_clamped + 0.12), 1.35);
                float2 disp_a = perp * (s_curve * sm.w * flex) * mask;
                fish_disp += float2(disp_a.x / aspect, disp_a.y);
            }
        }
    }

    // Rigid-pivot buoyant lily pads, lotus blooms, buds & underwater leaves driven by CPU springs.
    float2 pad_disp = float2(0.0, 0.0);
    float pad_mask_sum = 0.0;
    float pad_rim_glow = 0.0;
    float pad_weight_acc = 0.0;
    float pad_best_prio = -1.0;
    float2 pad_best_disp = float2(0.0, 0.0);
    int p_cnt = (int)floor(u_counts.y + 0.5);
    [unroll] for (int pi = 0; pi < 12; pi++) {
        if (pi < p_cnt) {
            float4 pd = u_pads[pi];
            float4 dyn = u_pad_dyn[pi];
            float2 d = float2((suv.x - pd.x - dyn.x / aspect) * aspect, suv.y - pd.y - dyn.y);
            float dist = length(d);
            float r = max(pd.z, 0.02);
            // Inner 68% moves rigidly (sharp ink lines, dew drops & petals); outer rim eases seamlessly.
            float m = 1.0 - smoothstep(r * 0.68, r * 1.12, dist);
            if (m > 0.001) {
                float kind = pd.w;
                float prio = (kind > 0.5 && kind < 2.5) ? 2.0 : (kind > 2.5 ? 0.5 : 1.0);
                // Inverse transform (translate + rotate + buoyant scale/dip) around the floating center.
                float c = cos(-dyn.z);
                float s = sin(-dyn.z);
                float inv_sc = 1.0 / max(1.0 + dyn.w, 0.88);
                float2 rd = float2(d.x * c - d.y * s, d.x * s + d.y * c) * inv_sc;
                float2 local_off = (rd - d) - float2(dyn.x, dyn.y);
                float2 uv_off = float2(local_off.x / aspect, local_off.y);
                float edge_fade = smoothstep(0.0, 0.045, suv.x)
                    * smoothstep(0.0, 0.045, 1.0 - suv.x)
                    * smoothstep(0.0, 0.045, suv.y)
                    * smoothstep(0.0, 0.045, 1.0 - suv.y);
                float mw = m * edge_fade;
                // Foreground lotus blooms/buds win over underlying flat pads so petals stay intact.
                float pscore = prio * m;
                if (pscore > pad_best_prio + 0.05) {
                    pad_best_prio = pscore;
                    pad_best_disp = uv_off * mw;
                } else {
                    pad_disp += uv_off * mw * 0.35;
                    pad_weight_acc += mw * 0.35;
                }
                // Plants/submerged weeds allow water ripples/caustics partially over them; pads/lotus block them.
                float cover = (kind > 2.5) ? 0.42 : 0.94;
                pad_mask_sum = max(pad_mask_sum, m * cover);
                // Subtle water meniscus highlight right around a moving pad rim.
                float motion = length(dyn.xy) * 28.0 + abs(dyn.w) * 18.0 + abs(dyn.z) * 8.0;
                float rim = exp(-pow((dist - r * 0.96) / max(r * 0.14, 0.01), 2.0));
                pad_rim_glow += rim * saturate(motion) * (kind > 2.5 ? 0.0 : 0.085);
            }
        }
    }
    if (pad_best_prio > 0.0) {
        pad_disp = (pad_best_disp + pad_disp * 0.35) / (1.0 + pad_weight_acc * 0.35);
    }
    float disp_len = length(pad_disp);
    if (disp_len > 0.024) {
        pad_disp *= 0.024 / disp_len;
    }

    float water_weight = lerp(1.0, 0.14, saturate(pad_mask_sum));
    float2 refract_off = wave_grad * water_weight * (0.55 + 0.55 * intensity);
    float2 final_uv = clamp(suv + refract_off + fish_disp + pad_disp, 0.001, 0.999);
    float3 col = u_bg.Sample(u_samp, final_uv).rgb;

    float caust = caustic_net(amb_p + refract_off * 14.0, t);
    float caust_mask = 1.0 - saturate(pad_mask_sum * 0.92);
    col += float3(0.95, 0.98, 0.92) * caust * (caustic_amt * (0.075 + 0.070 * treble + 0.045 * bass)) * caust_mask * intensity;

    float glint_mask = 1.0 - saturate(pad_mask_sum * 0.88);
    col += float3(0.96, 0.99, 1.0) * (crest_glint * glint_mask + pad_rim_glow) * (0.45 + 0.55 * intensity);
    return float4(saturate(col), 1.0);
}
"#;

const SPRITE_PS_SRC: &str = r#"
cbuffer SpriteCB : register(b0) {
    float4 u_res;            // target_w, target_h, img_w, img_h
    float4 u_pose;           // pos_u, pos_v, heading_rad (0 = +X right), scale
    float4 u_anim;           // swim_phase, fit_mode, is_shadow, opacity
    float4 u_ripples[12];
};

Texture2D u_sprite : register(t0);
SamplerState u_samp : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

float2 fit_uv(float2 uv) {
    float src_ar = u_res.z / max(u_res.w, 1.0);
    float dst_ar = u_res.x / max(u_res.y, 1.0);
    float mode = u_anim.y;
    if (mode < 0.5) {
        if (dst_ar > src_ar) {
            float scale = src_ar / dst_ar;
            return float2(uv.x, (uv.y - 0.5) * scale + 0.5);
        } else {
            float scale = dst_ar / src_ar;
            return float2((uv.x - 0.5) * scale + 0.5, uv.y);
        }
    } else if (mode < 1.5) {
        if (dst_ar > src_ar) {
            float scale = dst_ar / src_ar;
            return float2((uv.x - 0.5) * scale + 0.5, uv.y);
        } else {
            float scale = src_ar / dst_ar;
            return float2(uv.x, (uv.y - 0.5) * scale + 0.5);
        }
    }
    return uv;
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 suv = fit_uv(inp.uv);
    float aspect = u_res.z / max(u_res.w, 1.0);
    float is_shadow = u_anim.z;

    // Subtle underwater wave shimmer over submerged fish.
    float2 woff = float2(0.0, 0.0);
    if (is_shadow < 0.5) {
        [unroll] for (int i = 0; i < 12; i++) {
            float4 rp = u_ripples[i];
            if (rp.w > 0.002 && rp.z >= 0.0 && rp.z < 4.2) {
                float2 dv = suv - rp.xy;
                dv.x *= aspect;
                float dist = length(dv);
                float ring_d = dist - rp.z * 0.28;
                float env = exp(-ring_d * ring_d * 76.0) * exp(-rp.z * 0.84) * smoothstep(0.0, 0.05, rp.z) * rp.w;
                if (env > 0.001 && dist > 0.001) {
                    float d_wave = cos(ring_d * 74.0) * env * 0.005;
                    float2 dir = dv / dist;
                    woff += float2(dir.x / aspect, dir.y) * d_wave;
                }
            }
        }
    }

    float2 rel = suv + woff - u_pose.xy;
    rel.x *= aspect;
    float sc = max(u_pose.w, 0.05);
    // Sprite head points straight UP (-Y in UV); align local -Y along velocity heading (cos h, sin h).
    float s = sin(u_pose.z);
    float c = cos(u_pose.z);
    // Basis: forward = (c, s) maps to local (0, -1); right = (-s, c) maps to local (1, 0).
    float lx = dot(rel, float2(-s, c)) / sc;
    float ly = -dot(rel, float2(c, s)) / sc;
    // Progressive S-curve body & tail undulation (head steady, graceful caudal sweep).
    float along = saturate(ly + 0.42);
    float sway = sin(u_anim.x - along * 5.4) * 0.078 * pow(along, 1.32);
    float2 tex_uv = float2(lx + 0.5 - sway, ly + 0.5);
    if (tex_uv.x < 0.0 || tex_uv.x > 1.0 || tex_uv.y < 0.0 || tex_uv.y > 1.0) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    float4 sp = u_sprite.Sample(u_samp, tex_uv);
    if (is_shadow > 0.5) {
        // Soft 5-tap underwater shadow blur so fish read deep below the surface.
        float b = 0.011;
        float sa = sp.a * 0.36
            + u_sprite.Sample(u_samp, clamp(tex_uv + float2( b,  0.0), 0.0, 1.0)).a * 0.16
            + u_sprite.Sample(u_samp, clamp(tex_uv + float2(-b,  0.0), 0.0, 1.0)).a * 0.16
            + u_sprite.Sample(u_samp, clamp(tex_uv + float2( 0.0,  b), 0.0, 1.0)).a * 0.16
            + u_sprite.Sample(u_samp, clamp(tex_uv + float2( 0.0, -b), 0.0, 1.0)).a * 0.16;
        float sha = sa * u_anim.w;
        if (sha < 0.004) {
            return float4(0.0, 0.0, 0.0, 0.0);
        }
        return float4(0.03, 0.08, 0.09, sha * 0.32);
    }
    float a = sp.a * u_anim.w;
    if (a < 0.004) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    // Slight cool pond-water tint + surface ripple crests gliding over the submerged koi.
    float crest_glint = 0.0;
    [unroll] for (int gi = 0; gi < 12; gi++) {
        float4 rp = u_ripples[gi];
        if (rp.w > 0.002 && rp.z >= 0.0 && rp.z < 4.2) {
            float2 dv = suv - rp.xy;
            dv.x *= aspect;
            float dist = length(dv);
            float ring_d = dist - rp.z * 0.28;
            float env = exp(-ring_d * ring_d * 76.0) * exp(-rp.z * 0.84) * smoothstep(0.0, 0.05, rp.z) * rp.w;
            if (env > 0.001) {
                crest_glint += pow(saturate(sin(ring_d * 74.0)), 3.0) * env * 0.24;
            }
        }
    }
    float3 tinted = lerp(sp.rgb, sp.rgb * float3(0.91, 0.97, 0.98), 0.18);
    tinted = saturate(tinted + float3(0.96, 0.99, 1.0) * crest_glint);
    return float4(tinted, a);
}
"#;

pub fn is_ripple_path(path: &Path) -> bool {
    path.to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".ripple.json")
}

pub fn pkg_has_ripple_json(path: &Path) -> bool {
    crate::scene_server::is_pkg_path(path)
        && crate::pkg_engine::PkgArchive::open(path)
            .ok()
            .is_some_and(|a| a.has_entry("ripple.json"))
}

struct RippleBundle {
    cfg: RippleConfig,
    bg_bytes: Vec<u8>,
    sprites: Vec<(RippleSpriteSpec, Vec<u8>)>,
}

fn load_ripple_bundle(path: &Path) -> Result<RippleBundle> {
    if crate::scene_server::is_pkg_path(path) {
        let mut arch = crate::pkg_engine::PkgArchive::open(path)
            .with_context(|| format!("Failed to open ripple .pkg: {}", path.display()))?;
        let raw_bytes = arch
            .read_entry("ripple.json")
            .context("Missing ripple.json inside .pkg archive")?;
        let raw = String::from_utf8(raw_bytes).context("ripple.json is not valid UTF-8")?;
        let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let cfg: RippleConfig = serde_json::from_str(trimmed)
            .with_context(|| format!("Invalid ripple.json in {}", path.display()))?;
        let bg_key = cfg.image.replace('\\', "/");
        let bg_bytes = arch
            .read_entry(&bg_key)
            .with_context(|| format!("Ripple background \"{bg_key}\" missing from .pkg"))?;
        let mut sp_bytes = Vec::new();
        for sp in cfg.sprites.iter().take(MAX_SPRITES) {
            if sp.path.is_empty() {
                continue;
            }
            let key = sp.image.replace('\\', "/");
            if let Ok(bytes) = arch.read_entry(&key) {
                sp_bytes.push((sp.clone(), bytes));
            }
        }
        return Ok(RippleBundle {
            cfg,
            bg_bytes,
            sprites: sp_bytes,
        });
    }

    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read ripple config: {}", path.display()))?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let cfg: RippleConfig = serde_json::from_str(trimmed)
        .with_context(|| format!("Invalid ripple config JSON: {}", path.display()))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let img_path = {
        let p = PathBuf::from(&cfg.image);
        if p.is_absolute() { p } else { base_dir.join(p) }
    };
    let bg_bytes = std::fs::read(&img_path)
        .with_context(|| format!("Ripple image not found: {}", img_path.display()))?;
    let mut sp_bytes = Vec::new();
    for sp in cfg.sprites.iter().take(MAX_SPRITES) {
        if sp.path.is_empty() {
            continue;
        }
        let p = {
            let pb = PathBuf::from(&sp.image);
            if pb.is_absolute() { pb } else { base_dir.join(pb) }
        };
        if let Ok(bytes) = std::fs::read(&p) {
            sp_bytes.push((sp.clone(), bytes));
        }
    }
    Ok(RippleBundle {
        cfg,
        bg_bytes,
        sprites: sp_bytes,
    })
}

/// Reads an embedded `preview.jpg` (or background image fallback) for instant card thumbnails.
pub fn load_ripple_preview_bytes(path: &Path) -> Option<Vec<u8>> {
    if crate::scene_server::is_pkg_path(path) {
        let mut arch = crate::pkg_engine::PkgArchive::open(path).ok()?;
        if !arch.has_entry("ripple.json") {
            return None;
        }
        for name in ["preview.jpg", "preview.png", "preview.webp", "preview.jpeg"] {
            if let Ok(bytes) = arch.read_entry(name) {
                return Some(bytes);
            }
        }
        let raw_bytes = arch.read_entry("ripple.json").ok()?;
        let raw = String::from_utf8(raw_bytes).ok()?;
        let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let cfg: RippleConfig = serde_json::from_str(trimmed).ok()?;
        return arch.read_entry(&cfg.image.replace('\\', "/")).ok();
    }
    if !is_ripple_path(path) {
        return None;
    }
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    for name in ["preview.jpg", "preview.png", "preview.webp", "preview.jpeg"] {
        let p = base_dir.join(name);
        if p.is_file() {
            if let Ok(bytes) = std::fs::read(&p) {
                return Some(bytes);
            }
        }
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let cfg: RippleConfig = serde_json::from_str(trimmed).ok()?;
    let p = {
        let pb = PathBuf::from(&cfg.image);
        if pb.is_absolute() { pb } else { base_dir.join(pb) }
    };
    std::fs::read(p).ok()
}

#[derive(Clone, Copy)]
struct RippleRing {
    x: f32,
    y: f32,
    age: f32,
    strength: f32,
}

impl Default for RippleRing {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            age: 99.0,
            strength: 0.0,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct PadState {
    off_x: f32,
    off_y: f32,
    vx: f32,
    vy: f32,
    angle: f32,
    omega: f32,
    bob: f32,
    vbob: f32,
    ripple_cooldown: f32,
}

struct LiveSprite {
    srv: ID3D11ShaderResourceView,
    path: Vec<[f32; 2]>,
    scale: f32,
    speed: f32,
    swim_rate: f32,
    u: f32, // loop progress in [0, 1)
    swim_phase: f32,
    pos: [f32; 2],
    heading: f32,
    boost: f32, // tap-to-scatter burst speed
    wake_timer: f32,
}

fn catmull_rom_closed(pts: &[[f32; 2]], t01: f32) -> ([f32; 2], [f32; 2]) {
    let n = pts.len();
    if n == 0 {
        return ([0.5, 0.5], [1.0, 0.0]);
    }
    if n == 1 {
        return (pts[0], [1.0, 0.0]);
    }
    let s = t01.rem_euclid(1.0) * n as f32;
    let i1 = s.floor() as usize % n;
    let t = s - s.floor();
    let p0 = pts[(i1 + n - 1) % n];
    let p1 = pts[i1];
    let p2 = pts[(i1 + 1) % n];
    let p3 = pts[(i1 + 2) % n];
    let t2 = t * t;
    let t3 = t2 * t;
    let eval = |c0: f32, c1: f32, c2: f32, c3: f32| -> f32 {
        0.5 * ((2.0 * c1)
            + (-c0 + c2) * t
            + (2.0 * c0 - 5.0 * c1 + 4.0 * c2 - c3) * t2
            + (-c0 + 3.0 * c1 - 3.0 * c2 + c3) * t3)
    };
    let deriv = |c0: f32, c1: f32, c2: f32, c3: f32| -> f32 {
        0.5 * ((-c0 + c2)
            + 2.0 * (2.0 * c0 - 5.0 * c1 + 4.0 * c2 - c3) * t
            + 3.0 * (-c0 + 3.0 * c1 - 3.0 * c2 + c3) * t2)
    };
    (
        [eval(p0[0], p1[0], p2[0], p3[0]), eval(p0[1], p1[1], p2[1], p3[1])],
        [deriv(p0[0], p1[0], p2[0], p3[0]), deriv(p0[1], p1[1], p2[1], p3[1])],
    )
}

fn step_angle(current: f32, target: f32, alpha: f32) -> f32 {
    let mut diff = (target - current).rem_euclid(std::f32::consts::TAU);
    if diff > std::f32::consts::PI {
        diff -= std::f32::consts::TAU;
    }
    current + diff * alpha.clamp(0.0, 1.0)
}

pub struct RippleWallpaperPlayer {
    source_path: PathBuf,
    cfg: RippleConfig,
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    _vs: ID3D11VertexShader,
    ps_bg: ID3D11PixelShader,
    ps_sprite: ID3D11PixelShader,
    cb_bg: ID3D11Buffer,
    cb_sprite: ID3D11Buffer,
    bg_srv: ID3D11ShaderResourceView,
    sampler: ID3D11SamplerState,
    blend_opaque: ID3D11BlendState,
    blend_alpha: ID3D11BlendState,
    sprites: Vec<LiveSprite>,
    waitable_handle: Option<OwnedHandle>,
    _dcomp: Option<DCompState>,
    swap_chain: IDXGISwapChain1,
    cached_rtv: Option<ID3D11RenderTargetView>,
    hwnd: OwnedHwnd,
    frame_slot_ready: bool,
    render_mode: &'static str,
    monitor_bounds: (i32, i32, i32, i32),
    target_w: u32,
    target_h: u32,
    img_w: u32,
    img_h: u32,
    fit_mode: FitMode,
    params: ShaderParams,
    interactive: bool,
    audio_reactive: bool,
    paused: bool,
    elapsed: f32,
    last_tick: Instant,
    force_one_frame: bool,
    ripples: [RippleRing; MAX_RIPPLES],
    ripple_cursor: usize,
    was_down: bool,
    last_wake_uv: Option<(f32, f32)>,
    last_hover_pt: (i32, i32),
    cached_hover_over_desktop: bool,
    cached_hover_at: Instant,
    bass: f32,
    mid: f32,
    treble: f32,
    prev_bass: f32,
    last_audio_ripple_at: f32,
    emitter_idx: usize,
    next_fish_wake: [f32; MAX_SWIMMERS],
    pad_states: [PadState; MAX_PADS],
    pad_rip_gen: [u32; MAX_RIPPLES],
    pad_rip_seen: [[u32; MAX_RIPPLES]; MAX_PADS],
}

fn screen_to_image_uv(
    pt: POINT,
    bounds: (i32, i32, i32, i32),
    img_w: u32,
    img_h: u32,
    fit_mode: FitMode,
) -> Option<(f32, f32)> {
    let (left, top, width, height) = bounds;
    if width <= 0 || height <= 0 {
        return None;
    }
    let ux = (pt.x - left) as f32 / width as f32;
    let uy = (pt.y - top) as f32 / height as f32;
    let src_ar = img_w.max(1) as f32 / img_h.max(1) as f32;
    let dst_ar = width as f32 / height as f32;
    let (sx, sy) = match fit_mode {
        FitMode::Fill => {
            if dst_ar > src_ar {
                (ux, (uy - 0.5) * (src_ar / dst_ar) + 0.5)
            } else {
                ((ux - 0.5) * (dst_ar / src_ar) + 0.5, uy)
            }
        }
        FitMode::Fit => {
            if dst_ar > src_ar {
                ((ux - 0.5) * (dst_ar / src_ar) + 0.5, uy)
            } else {
                (ux, (uy - 0.5) * (src_ar / dst_ar) + 0.5)
            }
        }
        FitMode::Stretch => (ux, uy),
    };
    if (0.0..=1.0).contains(&sx) && (0.0..=1.0).contains(&sy) {
        Some((sx, sy))
    } else {
        None
    }
}

fn upload_image_bytes_srv(
    device: &ID3D11Device,
    bytes: &[u8],
    label: &str,
    max_w: u32,
    max_h: u32,
) -> Result<(ID3D11ShaderResourceView, u32, u32)> {
    let img = image::load_from_memory(bytes)
        .with_context(|| format!("Failed to decode image {label}"))?;
    let mut rgba = img.to_rgba8();
    let (mut w, mut h) = rgba.dimensions();
    if w > max_w.max(512) || h > max_h.max(512) {
        let s = ((max_w.max(512) as f32 / w as f32).min(max_h.max(512) as f32 / h as f32)).min(1.0);
        let nw = ((w as f32 * s).round() as u32).max(1);
        let nh = ((h as f32 * s).round() as u32).max(1);
        rgba = image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Triangle);
        w = nw;
        h = nh;
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: rgba.as_ptr() as *const _,
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    };
    unsafe {
        let mut tex: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let tex = tex.context("Ripple texture None")?;
        let mut srv: Option<ID3D11ShaderResourceView> = None;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        Ok((srv.context("Ripple SRV None")?, w, h))
    }
}

fn create_blend(device: &ID3D11Device, alpha: bool) -> Result<ID3D11BlendState> {
    let rt = if alpha {
        D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        }
    } else {
        D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: false.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_ZERO,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        }
    };
    let desc = D3D11_BLEND_DESC {
        RenderTarget: [rt; 8],
        ..Default::default()
    };
    let mut state = None;
    unsafe {
        device.CreateBlendState(&desc, Some(&mut state))?;
    }
    state.context("Ripple BlendState None")
}

#[inline]
unsafe fn upload_cb<T>(ctx: &ID3D11DeviceContext, buf: &ID3D11Buffer, val: &T) {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if ctx
        .Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
        .is_ok()
        && !mapped.pData.is_null()
    {
        std::ptr::copy_nonoverlapping(
            val as *const T as *const u8,
            mapped.pData as *mut u8,
            std::mem::size_of::<T>(),
        );
        ctx.Unmap(buf, 0);
    }
}

fn load_live_sprites(
    device: &ID3D11Device,
    sprite_items: &[(RippleSpriteSpec, Vec<u8>)],
    aspect: f32,
) -> Vec<LiveSprite> {
    let mut out = Vec::new();
    for (i, (sp, bytes)) in sprite_items.iter().take(MAX_SPRITES).enumerate() {
        if sp.path.is_empty() {
            continue;
        }
        let Ok((srv, _, _)) = upload_image_bytes_srv(device, bytes, &sp.image, 512, 512) else {
            continue;
        };
        let u0 = sp.phase.rem_euclid(1.0);
        let (pos, vel) = catmull_rom_closed(&sp.path, u0);
        let heading = vel[1].atan2(vel[0] * aspect);
        out.push(LiveSprite {
            srv,
            path: sp.path.clone(),
            scale: sp.scale.clamp(0.08, 0.8),
            speed: sp.speed.clamp(0.005, 0.3),
            swim_rate: sp.swim_rate.clamp(0.5, 8.0),
            u: u0,
            swim_phase: (i as f32) * 2.1,
            pos,
            heading,
            boost: 0.0,
            wake_timer: 0.35 + (i as f32) * 0.55,
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_bg_constants(
    target_w: u32,
    target_h: u32,
    img_w: u32,
    img_h: u32,
    time: f32,
    params: ShaderParams,
    fit_mode: FitMode,
    cfg: &RippleConfig,
    audio: [f32; 4],
    ripples: &[RippleRing; MAX_RIPPLES],
    pad_states: &[PadState; MAX_PADS],
) -> RippleConstants {
    let mut r_arr = [[0.0f32; 4]; MAX_RIPPLES];
    for (i, r) in ripples.iter().enumerate() {
        r_arr[i] = [r.x, r.y, r.age, r.strength];
    }
    let mut sw_arr = [[0.0f32; 4]; MAX_SWIMMERS];
    let mut sw_meta = [[0.0f32; 4]; MAX_SWIMMERS];
    let sw_cnt = cfg.swimmers.len().min(MAX_SWIMMERS);
    for (i, s) in cfg.swimmers.iter().take(sw_cnt).enumerate() {
        sw_arr[i] = [s.head[0], s.head[1], s.tail[0], s.tail[1]];
        sw_meta[i] = [s.radius.clamp(0.02, 0.45), s.phase, s.speed.clamp(0.1, 4.0), s.amp.clamp(0.0, 0.06)];
    }
    let mut pd_arr = [[0.0f32; 4]; MAX_PADS];
    let mut pd_dyn = [[0.0f32; 4]; MAX_PADS];
    let pd_cnt = cfg.pads.len().min(MAX_PADS);
    for (i, p) in cfg.pads.iter().take(pd_cnt).enumerate() {
        pd_arr[i] = [p.pos[0], p.pos[1], p.radius.clamp(0.02, 0.45), pad_kind_code(&p.kind) as f32];
        let st = pad_states[i];
        pd_dyn[i] = [st.off_x, st.off_y, st.angle, st.bob];
    }
    let fit_f = match fit_mode {
        FitMode::Fill => 0.0,
        FitMode::Fit => 1.0,
        FitMode::Stretch => 2.0,
    };
    RippleConstants {
        res: [target_w as f32, target_h as f32, img_w as f32, img_h as f32],
        time_vec: [
            time,
            (cfg.water_intensity * params.intensity).clamp(0.0, 2.2),
            cfg.caustics.clamp(0.0, 1.0),
            fit_f,
        ],
        counts: [sw_cnt as f32, pd_cnt as f32, 0.0, 0.0],
        audio,
        ripples: r_arr,
        swimmers: sw_arr,
        swim_meta: sw_meta,
        pads: pd_arr,
        pad_dyn: pd_dyn,
    }
}

#[allow(clippy::too_many_arguments)]
fn step_pads_physics(
    pads: &[RipplePad],
    pad_states: &mut [PadState; MAX_PADS],
    ripples: &[RippleRing; MAX_RIPPLES],
    pad_rip_gen: &[u32; MAX_RIPPLES],
    pad_rip_seen: &mut [[u32; MAX_RIPPLES]; MAX_PADS],
    sprites: &[LiveSprite],
    elapsed: f32,
    dt: f32,
    raw_dt: f32,
    bass: f32,
    aspect: f32,
) {
    let pd_cnt = pads.len().min(MAX_PADS);
    for (pi, pad) in pads.iter().take(pd_cnt).enumerate() {
        let st = &mut pad_states[pi];
        let kind = pad_kind_code(&pad.kind);
        let r = pad.radius.clamp(0.02, 0.45);
        st.ripple_cooldown = (st.ripple_cooldown - raw_dt).max(0.0);

        // Per-kind spring-damper tuning: heavy anchored lotus vs gliding pad vs light bud/plant.
        let (k_pos, d_pos, k_rot, d_rot, k_bob, d_bob, amb_amp, rot_amp) = match kind {
            1 => (22.0f32, 4.2f32, 14.0f32, 3.6f32, 24.0f32, 4.0f32, 0.0046f32, 0.032f32), // lotus
            2 => (18.0, 3.4, 12.0, 3.0, 22.0, 3.6, 0.0052, 0.044),                         // bud
            3 => (16.0, 3.2, 11.0, 2.8, 20.0, 3.8, 0.0070, 0.048),                         // plant/weed
            _ => (14.0, 3.5, 9.5, 3.1, 20.0, 3.8, 0.0055, 0.026),                          // lily pad
        };

        // Gentle organic pond current sway (unique phase per pad so the pond breathes naturally).
        let ph = pad.phase;
        let target_x = (elapsed * 0.62 + ph).sin() * amb_amp
            + (elapsed * 1.18 + ph * 1.9).cos() * amb_amp * 0.35;
        let target_y = (elapsed * 0.51 + ph * 1.37).cos() * amb_amp * 0.85
            + (elapsed * 0.94 + ph * 0.7).sin() * amb_amp * 0.25;
        let target_ang = (elapsed * 0.47 + ph * 1.15).sin() * rot_amp;
        let target_bob = (elapsed * 0.78 + ph * 0.9).sin() * 0.008 + bass * (if kind == 1 { 0.018 } else { 0.012 });

        // 1) Impulse from passing water ripples (tap bursts, glide wakes, koi wakes, audio drops).
        for (ri, rp) in ripples.iter().enumerate() {
            if rp.strength <= 0.002 || rp.age < 0.0 || rp.age >= 4.2 {
                continue;
            }
            if pad_rip_seen[pi][ri] == pad_rip_gen[ri] {
                continue;
            }
            let dx = (pad.pos[0] - rp.x) * aspect;
            let dy = pad.pos[1] - rp.y;
            let dist = dx.hypot(dy);
            let wave_r = rp.age * 0.28;
            if (dist - wave_r).abs() <= r * 0.55 + 0.045 && dist > 0.008 {
                let imp = (rp.strength * (-rp.age * 0.72).exp()).clamp(0.0, 1.2);
                let nx = dx / dist;
                let ny = dy / dist;
                let push = match kind {
                    1 => 0.048,
                    2 => 0.056,
                    3 => 0.062,
                    _ => 0.058,
                };
                st.vx += nx * imp * push;
                st.vy += ny * imp * push;
                // Slight tangential twist so the leaf/lotus gently turns as the crest hits off-center.
                let torque = if ((pi + ri) & 1) == 0 { 1.0 } else { -1.0 };
                st.omega += torque * imp * if kind == 1 { 0.16 } else { 0.13 };
                st.vbob += imp * 0.18;
                pad_rip_seen[pi][ri] = pad_rip_gen[ri];
            }
        }

        // 2) Bow-wave nudge when a swimming koi glides near a lily pad or stem.
        for sp in sprites {
            let dx = (pad.pos[0] - sp.pos[0]) * aspect;
            let dy = pad.pos[1] - sp.pos[1];
            let dist = dx.hypot(dy);
            let reach = r + sp.scale * 0.34;
            if dist < reach && dist > 0.01 {
                let prox = (1.0 - dist / reach).powi(2);
                let push = prox * (0.14 + sp.boost * 0.12) * raw_dt;
                st.vx += (dx / dist) * push;
                st.vy += (dy / dist) * push;
                let cross = sp.heading.cos() * dy - sp.heading.sin() * dx;
                st.omega += cross.signum() * prox * 0.35 * raw_dt;
                st.vbob += prox * 0.14 * raw_dt;
            }
        }

        // Integrate damped harmonic spring (semi-implicit Euler, clamped for unconditional stability).
        let step_dt = dt.max(raw_dt * 0.35).min(0.05);
        st.vx += ((target_x - st.off_x) * k_pos - st.vx * d_pos) * step_dt;
        st.vy += ((target_y - st.off_y) * k_pos - st.vy * d_pos) * step_dt;
        st.omega += ((target_ang - st.angle) * k_rot - st.omega * d_rot) * step_dt;
        st.vbob += ((target_bob - st.bob) * k_bob - st.vbob * d_bob) * step_dt;

        st.off_x = (st.off_x + st.vx * step_dt).clamp(-0.020, 0.020);
        st.off_y = (st.off_y + st.vy * step_dt).clamp(-0.020, 0.020);
        st.angle = (st.angle + st.omega * step_dt).clamp(-0.085, 0.085);
        st.bob = (st.bob + st.vbob * step_dt).clamp(-0.048, 0.048);
    }
}

impl RippleWallpaperPlayer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: DesktopHost,
        monitor: &MonitorInfo,
        config_path: &Path,
        fit_mode: FitMode,
        params: ShaderParams,
        interactive: bool,
        audio_reactive: bool,
    ) -> Result<Self> {
        let RippleBundle {
            cfg,
            bg_bytes,
            sprites: sprite_items,
        } = load_ripple_bundle(config_path)?;
        let hwnd = OwnedHwnd(create_host_window(monitor)?);
        attach_to_desktop(hwnd.raw(), host, monitor)?;

        let target_w = monitor.width.max(1) as u32;
        let target_h = monitor.height.max(1) as u32;
        let d3d_device = create_d3d11_device()?;
        let context = unsafe { d3d_device.GetImmediateContext()? };
        let (bg_srv, img_w, img_h) =
            upload_image_bytes_srv(&d3d_device, &bg_bytes, &cfg.image, target_w, target_h)?;
        let aspect = img_w.max(1) as f32 / img_h.max(1) as f32;
        let sprites = load_live_sprites(&d3d_device, &sprite_items, aspect);

        let vs_blob = compile_hlsl(VS_SRC, "vs_main", "vs_5_0")?;
        let ps_bg_blob = compile_hlsl(RIPPLE_PS_SRC, "ps_main", "ps_5_0")?;
        let ps_sp_blob = compile_hlsl(SPRITE_PS_SRC, "ps_main", "ps_5_0")?;
        let (vs, ps_bg, ps_sprite, sampler, cb_bg, cb_sprite) = unsafe {
            let mut vs = None;
            let mut ps_bg = None;
            let mut ps_sp = None;
            d3d_device.CreateVertexShader(
                std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8, vs_blob.GetBufferSize()),
                None,
                Some(&mut vs),
            )?;
            d3d_device.CreatePixelShader(
                std::slice::from_raw_parts(ps_bg_blob.GetBufferPointer() as *const u8, ps_bg_blob.GetBufferSize()),
                None,
                Some(&mut ps_bg),
            )?;
            d3d_device.CreatePixelShader(
                std::slice::from_raw_parts(ps_sp_blob.GetBufferPointer() as *const u8, ps_sp_blob.GetBufferSize()),
                None,
                Some(&mut ps_sp),
            )?;
            let sdesc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut samp = None;
            d3d_device.CreateSamplerState(&sdesc, Some(&mut samp))?;
            let mk_cb = |sz: usize| -> Result<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC {
                    ByteWidth: sz as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                };
                let mut b = None;
                d3d_device.CreateBuffer(&d, None, Some(&mut b))?;
                b.context("Ripple CB None")
            };
            (
                vs.context("Ripple VS None")?,
                ps_bg.context("Ripple BG PS None")?,
                ps_sp.context("Ripple Sprite PS None")?,
                samp.context("Ripple sampler None")?,
                mk_cb(std::mem::size_of::<RippleConstants>())?,
                mk_cb(std::mem::size_of::<SpriteConstants>())?,
            )
        };
        let blend_opaque = create_blend(&d3d_device, false)?;
        let blend_alpha = create_blend(&d3d_device, true)?;
        let (swap_chain, waitable_handle, dcomp, render_mode) =
            create_swap_chain(&d3d_device, hwnd.raw(), target_w, target_h)?;

        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: target_w as f32,
            Height: target_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            context.RSSetViewports(Some(&[vp]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&vs, None);
            context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
        }

        let mut next_fish_wake = [0.6f32; MAX_SWIMMERS];
        for (i, slot) in next_fish_wake.iter_mut().enumerate() {
            *slot = 0.45 + (i as f32) * 0.78;
        }

        Ok(Self {
            source_path: config_path.to_path_buf(),
            cfg,
            d3d_device,
            context,
            _vs: vs,
            ps_bg,
            ps_sprite,
            cb_bg,
            cb_sprite,
            bg_srv,
            sampler,
            blend_opaque,
            blend_alpha,
            sprites,
            waitable_handle,
            _dcomp: dcomp,
            swap_chain,
            cached_rtv: None,
            hwnd,
            frame_slot_ready: false,
            render_mode,
            monitor_bounds: (monitor.left, monitor.top, monitor.width, monitor.height),
            target_w,
            target_h,
            img_w,
            img_h,
            fit_mode,
            params: params.clamped(),
            interactive,
            audio_reactive,
            paused: false,
            elapsed: 0.0,
            last_tick: Instant::now(),
            force_one_frame: true,
            ripples: [RippleRing::default(); MAX_RIPPLES],
            ripple_cursor: 0,
            was_down: false,
            last_wake_uv: None,
            last_hover_pt: (i32::MIN, i32::MIN),
            cached_hover_over_desktop: false,
            cached_hover_at: Instant::now(),
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            prev_bass: 0.0,
            last_audio_ripple_at: -10.0,
            emitter_idx: 0,
            next_fish_wake,
            pad_states: [PadState::default(); MAX_PADS],
            pad_rip_gen: [0; MAX_RIPPLES],
            pad_rip_seen: [[0; MAX_RIPPLES]; MAX_PADS],
        })
    }

    pub fn render_mode(&self) -> &'static str {
        self.render_mode
    }

    pub fn vram_mb(&self) -> f32 {
        let bg = (self.img_w as f32 * self.img_h as f32 * 4.0) / (1024.0 * 1024.0);
        let sp = self.sprites.len() as f32;
        bg + sp
    }

    pub fn monitor_bounds(&self) -> (i32, i32, i32, i32) {
        self.monitor_bounds
    }

    pub fn source_path(&self) -> PathBuf {
        self.source_path.clone()
    }

    pub fn set_fit_mode(&mut self, fit_mode: FitMode) {
        if self.fit_mode != fit_mode {
            self.fit_mode = fit_mode;
            self.force_one_frame = true;
        }
    }

    pub fn set_params(&mut self, params: ShaderParams) {
        self.params = params.clamped();
    }

    pub fn set_interactive(&mut self, interactive: bool) {
        if self.interactive != interactive {
            self.interactive = interactive;
            self.was_down = false;
            self.last_wake_uv = None;
            self.last_hover_pt = (i32::MIN, i32::MIN);
            self.cached_hover_over_desktop = false;
        }
    }

    pub fn set_audio_reactive(&mut self, enabled: bool) {
        self.audio_reactive = enabled;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.last_tick = Instant::now();
    }

    fn spawn_ripple(&mut self, x: f32, y: f32, strength: f32) {
        let slot = self.ripple_cursor;
        self.ripples[slot] = RippleRing {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
            age: 0.0,
            strength: strength.clamp(0.0, 1.5),
        };
        self.pad_rip_gen[slot] = self.pad_rip_gen[slot].wrapping_add(1);
        self.ripple_cursor = (slot + 1) % MAX_RIPPLES;
    }

    fn nudge_pads_near(&mut self, ux: f32, uy: f32, clicked: bool) {
        let aspect = self.img_w.max(1) as f32 / self.img_h.max(1) as f32;
        let pd_cnt = self.cfg.pads.len().min(MAX_PADS);
        let mut rim_spawn: Option<(f32, f32, f32)> = None;
        for (pi, pad) in self.cfg.pads.iter().take(pd_cnt).enumerate() {
            let dx = (pad.pos[0] - ux) * aspect;
            let dy = pad.pos[1] - uy;
            let dist = dx.hypot(dy);
            let r = pad.radius.clamp(0.02, 0.45);
            if dist <= r * 1.18 {
                let st = &mut self.pad_states[pi];
                let hit = 1.0 - (dist / (r * 1.18));
                let (nx, ny) = if dist > 0.005 { (dx / dist, dy / dist) } else { (0.0, 1.0) };
                if clicked {
                    // Clicking directly dips the leaf/lotus gently into the pond and rocks it sideways.
                    st.vx += nx * (0.08 + 0.06 * hit);
                    st.vy += ny * (0.08 + 0.06 * hit);
                    st.omega += (nx * 0.42 - ny * 0.16) * (0.6 + 0.4 * hit);
                    st.vbob -= 0.34 + 0.14 * hit;
                    if st.ripple_cooldown <= 0.0 {
                        // Spawn a subtle splash ring around the pond-facing edge of the leaf/lotus.
                        let edge_x = pad.pos[0] + (0.5 - pad.pos[0]).signum() * (r * 0.85 / aspect);
                        let edge_y = pad.pos[1] + (0.5 - pad.pos[1]).signum() * (r * 0.45);
                        rim_spawn = Some((edge_x, edge_y, 0.72));
                        st.ripple_cooldown = 0.28;
                    }
                } else {
                    // Gentle hover brush sway without splashing.
                    st.vx += nx * 0.032 * hit;
                    st.vy += ny * 0.032 * hit;
                    st.omega += (nx * 0.16 - ny * 0.06) * hit;
                    st.vbob -= 0.11 * hit;
                }
            }
        }
        if let Some((ex, ey, s)) = rim_spawn {
            self.spawn_ripple(ex, ey, s);
        }
    }

    fn scatter_near(&mut self, ux: f32, uy: f32) {
        for sp in &mut self.sprites {
            let d = (sp.pos[0] - ux).hypot(sp.pos[1] - uy);
            if d < 0.24 {
                sp.boost = (sp.boost + (1.0 - d / 0.24) * 2.2).min(2.6);
            }
        }
    }

    pub fn tick_frame(&mut self) -> TickOutcome {
        let now = Instant::now();
        let raw_dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0001, 0.066);
        self.last_tick = now;

        if self.paused && !self.force_one_frame {
            return TickOutcome::Idle;
        }
        let speed = self.params.speed.clamp(0.0, 2.5);
        let dt = raw_dt * speed;
        if !self.paused {
            self.elapsed += dt;
            for r in &mut self.ripples {
                if r.strength > 0.002 {
                    r.age += raw_dt;
                    if r.age >= 4.2 {
                        r.strength = 0.0;
                    }
                }
            }

            // Advance real looping koi sprites along smooth Catmull-Rom pond curves.
            let aspect = self.img_w.max(1) as f32 / self.img_h.max(1) as f32;
            let mut wake_spawns: [(f32, f32, f32); MAX_SPRITES] = [(0.0, 0.0, 0.0); MAX_SPRITES];
            let mut wake_len = 0usize;
            for sp in &mut self.sprites {
                let spd_mul = 1.0 + sp.boost + self.bass * 0.45;
                sp.u = (sp.u + dt * sp.speed * spd_mul).rem_euclid(1.0);
                sp.swim_phase += dt * sp.swim_rate * (1.0 + sp.boost * 1.15 + self.bass * 0.35);
                sp.boost *= (-raw_dt * 1.35).exp();
                let (pos, vel) = catmull_rom_closed(&sp.path, sp.u);
                sp.pos = pos;
                let target_heading = vel[1].atan2(vel[0] * aspect);
                sp.heading = step_angle(sp.heading, target_heading, raw_dt * 5.0);
                sp.wake_timer -= raw_dt * (1.0 + sp.boost * 0.8);
                if sp.wake_timer <= 0.0 && wake_len < MAX_SPRITES {
                    let hx = pos[0] + sp.heading.cos() * (sp.scale * 0.14 / aspect);
                    let hy = pos[1] + sp.heading.sin() * (sp.scale * 0.14);
                    wake_spawns[wake_len] = (hx, hy, (0.34 + sp.boost * 0.16).min(0.65));
                    wake_len += 1;
                    sp.wake_timer = 1.15 + (sp.boost * -0.45).max(-0.5);
                }
            }
            for &(wx, wy, ws) in &wake_spawns[..wake_len] {
                self.spawn_ripple(wx, wy, ws);
            }

            // Legacy in-place swimmers (only when no sprite list is configured).
            if self.sprites.is_empty() {
                let sw_cnt = self.cfg.swimmers.len().min(MAX_SWIMMERS);
                for i in 0..sw_cnt {
                    if self.elapsed >= self.next_fish_wake[i] {
                        let s = &self.cfg.swimmers[i];
                        let px = s.head[0] + (s.tail[0] - s.head[0]) * 0.18;
                        let py = s.head[1] + (s.tail[1] - s.head[1]) * 0.18;
                        self.spawn_ripple(px, py, 0.42);
                        self.next_fish_wake[i] = self.elapsed + 2.35 + (i as f32) * 0.42;
                    }
                }
            }

            // Audio-reactive pond ripples driven by WASAPI loopback bass transients.
            if self.audio_reactive && self.cfg.audio_ripples {
                let b = super::audio::sample_audio_bands();
                let rk = (1.0 - (-raw_dt * 12.0).exp()).clamp(0.05, 1.0);
                self.bass += (b[0] - self.bass) * rk;
                self.mid += (b[1] - self.mid) * rk;
                self.treble += (b[2] - self.treble) * rk;
                if self.bass > 0.18
                    && (self.bass - self.prev_bass > 0.045 || self.bass > 0.52)
                    && self.elapsed - self.last_audio_ripple_at >= 0.26
                {
                    let emitter = if !self.cfg.emitters.is_empty() {
                        let e = self.cfg.emitters[self.emitter_idx % self.cfg.emitters.len()];
                        self.emitter_idx = (self.emitter_idx + 1) % self.cfg.emitters.len();
                        e
                    } else {
                        [0.5, 0.5]
                    };
                    self.spawn_ripple(emitter[0], emitter[1], (0.48 + self.bass * 0.72).clamp(0.45, 1.15));
                    self.last_audio_ripple_at = self.elapsed;
                }
                self.prev_bass = self.bass;
            } else {
                let dk = (1.0 - (-raw_dt * 6.0).exp()).clamp(0.05, 1.0);
                self.bass *= 1.0 - dk;
                self.mid *= 1.0 - dk;
                self.treble *= 1.0 - dk;
                self.prev_bass = self.bass;
            }

            let aspect = self.img_w.max(1) as f32 / self.img_h.max(1) as f32;
            step_pads_physics(
                &self.cfg.pads,
                &mut self.pad_states,
                &self.ripples,
                &self.pad_rip_gen,
                &mut self.pad_rip_seen,
                &self.sprites,
                self.elapsed,
                dt,
                raw_dt,
                self.bass,
                aspect,
            );
            // Mouse tap/click burst + scatter + glide wake (strictly bare desktop & Mouse On).
            if self.interactive {
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    let (left, top, width, height) = self.monitor_bounds;
                    if pt.x >= left && pt.x < left + width && pt.y >= top && pt.y < top + height {
                        if (pt.x, pt.y) != self.last_hover_pt
                            || now.saturating_duration_since(self.cached_hover_at).as_millis() >= 150
                        {
                            self.last_hover_pt = (pt.x, pt.y);
                            self.cached_hover_over_desktop = is_cursor_over_desktop(pt);
                            self.cached_hover_at = now;
                        }
                        if self.cached_hover_over_desktop {
                            let down = unsafe {
                                (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16) & 0x8000 != 0
                            };
                            if let Some((ux, uy)) = screen_to_image_uv(
                                pt,
                                self.monitor_bounds,
                                self.img_w,
                                self.img_h,
                                self.fit_mode,
                            ) {
                                if down && !self.was_down {
                                    self.spawn_ripple(ux, uy, 1.05);
                                    self.scatter_near(ux, uy);
                                    self.nudge_pads_near(ux, uy, true);
                                    self.last_wake_uv = Some((ux, uy));
                                } else if let Some((lx, ly)) = self.last_wake_uv {
                                    let dist = (ux - lx).hypot(uy - ly);
                                    if dist >= if down { 0.038 } else { 0.068 } {
                                        self.spawn_ripple(ux, uy, if down { 0.72 } else { 0.42 });
                                        self.nudge_pads_near(ux, uy, false);
                                        self.last_wake_uv = Some((ux, uy));
                                    }
                                } else {
                                    self.last_wake_uv = Some((ux, uy));
                                }
                            }
                            self.was_down = down;
                        } else {
                            self.was_down = false;
                            self.last_wake_uv = None;
                        }
                    } else {
                        self.was_down = false;
                        self.last_wake_uv = None;
                    }
                }
            }
        }

        unsafe {
            if !consume_waitable_slot(&mut self.frame_slot_ready, self.waitable_handle.as_ref()) {
                return TickOutcome::Skipped;
            }
            if self.cached_rtv.is_none() {
                let backbuffer: ID3D11Texture2D = match self.swap_chain.GetBuffer(0) {
                    Ok(bb) => bb,
                    Err(e) => {
                        let hr = e.code().0;
                        if is_dxgi_device_lost_hr(hr) {
                            return TickOutcome::DeviceLost(hr);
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
                        return TickOutcome::DeviceLost(hr);
                    }
                    return TickOutcome::Skipped;
                }
                self.cached_rtv = rtv;
            }
            let Some(rtv) = self.cached_rtv.as_ref() else {
                return TickOutcome::Skipped;
            };

            let rms = (self.bass + self.mid + self.treble) * 0.333;
            let bg_c = build_bg_constants(
                self.target_w,
                self.target_h,
                self.img_w,
                self.img_h,
                self.elapsed,
                self.params,
                self.fit_mode,
                &self.cfg,
                [self.bass, self.mid, self.treble, rms],
                &self.ripples,
                &self.pad_states,
            );
            upload_cb(&self.context, &self.cb_bg, &bg_c);
            self.context
                .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.context.OMSetBlendState(&self.blend_opaque, None, 0xFFFF_FFFF);
            self.context.PSSetShader(&self.ps_bg, None);
            self.context.PSSetConstantBuffers(0, Some(&[Some(self.cb_bg.clone())]));
            self.context.PSSetShaderResources(0, Some(&[Some(self.bg_srv.clone())]));
            self.context.Draw(3, 0);

            if !self.sprites.is_empty() {
                let mut r_arr = [[0.0f32; 4]; MAX_RIPPLES];
                for (i, r) in self.ripples.iter().enumerate() {
                    r_arr[i] = [r.x, r.y, r.age, r.strength];
                }
                let fit_f = match self.fit_mode {
                    FitMode::Fill => 0.0,
                    FitMode::Fit => 1.0,
                    FitMode::Stretch => 2.0,
                };
                self.context.OMSetBlendState(&self.blend_alpha, None, 0xFFFF_FFFF);
                self.context.PSSetShader(&self.ps_sprite, None);
                self.context.PSSetConstantBuffers(0, Some(&[Some(self.cb_sprite.clone())]));
                self.context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

                // Pass 2a: soft underwater shadows beneath all swimming fish.
                for sp in &self.sprites {
                    self.context.PSSetShaderResources(0, Some(&[Some(sp.srv.clone())]));
                    let sc = SpriteConstants {
                        res: [self.target_w as f32, self.target_h as f32, self.img_w as f32, self.img_h as f32],
                        pose: [sp.pos[0] + 0.011, sp.pos[1] + 0.016, sp.heading, sp.scale],
                        anim: [sp.swim_phase, fit_f, 1.0, 0.92],
                        ripples: r_arr,
                    };
                    upload_cb(&self.context, &self.cb_sprite, &sc);
                    self.context.Draw(3, 0);
                }
                // Pass 2b: swimming watercolor koi bodies with S-curve tail wave & ripple refraction.
                for sp in &self.sprites {
                    self.context.PSSetShaderResources(0, Some(&[Some(sp.srv.clone())]));
                    let sc = SpriteConstants {
                        res: [self.target_w as f32, self.target_h as f32, self.img_w as f32, self.img_h as f32],
                        pose: [sp.pos[0], sp.pos[1], sp.heading, sp.scale],
                        anim: [sp.swim_phase, fit_f, 0.0, 1.0],
                        ripples: r_arr,
                    };
                    upload_cb(&self.context, &self.cb_sprite, &sc);
                    self.context.Draw(3, 0);
                }
            }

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
                self.cached_rtv = None;
                if is_dxgi_device_lost_hr(hr.0) {
                    return TickOutcome::DeviceLost(hr.0);
                }
                return TickOutcome::Skipped;
            }
            self.frame_slot_ready = false;
            self.force_one_frame = false;
            let _ = self.hwnd.raw();
            TickOutcome::Presented
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ripple_hlsl_compiles_cleanly_and_cb_is_16byte_aligned() {
        assert_eq!(std::mem::size_of::<RippleConstants>() % 16, 0);
        assert_eq!(std::mem::size_of::<SpriteConstants>() % 16, 0);
        assert!(compile_hlsl(VS_SRC, "vs_main", "vs_5_0").is_ok());
        assert!(compile_hlsl(RIPPLE_PS_SRC, "ps_main", "ps_5_0").is_ok());
        assert!(compile_hlsl(SPRITE_PS_SRC, "ps_main", "ps_5_0").is_ok());
    }

    #[test]
    fn renders_env_ripple_debug_preview() {
        let Ok(cfg_raw) = std::env::var("BLOOM_TEST_RIPPLE") else {
            return;
        };
        let Ok(out_raw) = std::env::var("BLOOM_DEBUG_RIPPLE_OUT") else {
            return;
        };
        let cfg_path = Path::new(&cfg_raw);
        let RippleBundle {
            cfg,
            bg_bytes,
            sprites: sprite_items,
        } = load_ripple_bundle(cfg_path).expect("load ripple bundle");
        let device = create_d3d11_device().expect("d3d11");
        let context = unsafe { device.GetImmediateContext().unwrap() };
        let width = 1344u32;
        let height = 756u32;
        let (bg_srv, img_w, img_h) =
            upload_image_bytes_srv(&device, &bg_bytes, &cfg.image, width, height).unwrap();
        let aspect = img_w.max(1) as f32 / img_h.max(1) as f32;
        let mut sprites = load_live_sprites(&device, &sprite_items, aspect);
        let vs_blob = compile_hlsl(VS_SRC, "vs_main", "vs_5_0").unwrap();
        let ps_bg_blob = compile_hlsl(RIPPLE_PS_SRC, "ps_main", "ps_5_0").unwrap();
        let ps_sp_blob = compile_hlsl(SPRITE_PS_SRC, "ps_main", "ps_5_0").unwrap();
        let mut ripples = [RippleRing::default(); MAX_RIPPLES];
        ripples[0] = RippleRing { x: 0.49, y: 0.56, age: 0.45, strength: 1.05 };
        ripples[1] = RippleRing { x: 0.62, y: 0.44, age: 0.55, strength: 0.72 };
        let mut pad_states = [PadState::default(); MAX_PADS];
        let mut pad_rip_seen = [[0u32; MAX_RIPPLES]; MAX_PADS];
        let pad_rip_gen = [1u32; MAX_RIPPLES];
        // Simulate ~0.6s of real pond physics + ripple impulses so the preview tests live pad/lotus motion!
        for _ in 0..36 {
            step_pads_physics(&cfg.pads, &mut pad_states, &ripples, &pad_rip_gen, &mut pad_rip_seen, &sprites, 2.1, 1.0 / 60.0, 1.0 / 60.0, 0.42, aspect);
        }
        // Apply a crisp direct click dip on the left inner lily pad & right lotus bloom for t2 comparison.
        let mut pad_states_clicked = pad_states;
        if let Some(p) = cfg.pads.iter().position(|p| p.pos[0] > 0.28 && p.pos[0] < 0.36 && p.pos[1] > 0.20) {
            pad_states_clicked[p].off_x = -0.011;
            pad_states_clicked[p].off_y = -0.008;
            pad_states_clicked[p].angle = 0.055;
            pad_states_clicked[p].bob = -0.032;
        }
        if let Some(p) = cfg.pads.iter().position(|p| p.kind == "lotus" && p.pos[0] > 0.75) {
            pad_states_clicked[p].off_x = 0.010;
            pad_states_clicked[p].off_y = -0.006;
            pad_states_clicked[p].angle = -0.055;
            pad_states_clicked[p].bob = 0.028;
        }
        let bg_c = build_bg_constants(width, height, img_w, img_h, 2.1, ShaderParams::default(), FitMode::Fill, &cfg, [0.55, 0.35, 0.25, 0.4], &ripples, &pad_states);
        let bg_c_t2 = build_bg_constants(width, height, img_w, img_h, 2.1, ShaderParams::default(), FitMode::Fill, &cfg, [0.55, 0.35, 0.25, 0.4], &ripples, &pad_states_clicked);
        let blend_opaque = create_blend(&device, false).unwrap();
        let blend_alpha = create_blend(&device, true).unwrap();
        unsafe {
            let mut vs = None;
            let mut ps_bg = None;
            let mut ps_sp = None;
            device.CreateVertexShader(std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8, vs_blob.GetBufferSize()), None, Some(&mut vs)).unwrap();
            device.CreatePixelShader(std::slice::from_raw_parts(ps_bg_blob.GetBufferPointer() as *const u8, ps_bg_blob.GetBufferSize()), None, Some(&mut ps_bg)).unwrap();
            device.CreatePixelShader(std::slice::from_raw_parts(ps_sp_blob.GetBufferPointer() as *const u8, ps_sp_blob.GetBufferSize()), None, Some(&mut ps_sp)).unwrap();
            let sdesc = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: f32::MAX, ..Default::default() };
            let mut samp = None;
            device.CreateSamplerState(&sdesc, Some(&mut samp)).unwrap();
            let samp = samp.unwrap();
            let mk_cb = |sz: usize| {
                let d = D3D11_BUFFER_DESC { ByteWidth: sz as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
                let mut b = None;
                device.CreateBuffer(&d, None, Some(&mut b)).unwrap();
                b.unwrap()
            };
            let cb_bg = mk_cb(std::mem::size_of::<RippleConstants>());
            let cb_sp = mk_cb(std::mem::size_of::<SpriteConstants>());
            let rt_desc = D3D11_TEXTURE2D_DESC { Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: windows::Win32::Graphics::Direct3D11::D3D11_USAGE_DEFAULT, BindFlags: windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() };
            let st_desc = D3D11_TEXTURE2D_DESC { Usage: windows::Win32::Graphics::Direct3D11::D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: windows::Win32::Graphics::Direct3D11::D3D11_CPU_ACCESS_READ.0 as u32, ..rt_desc };
            let mut rt = None; let mut st = None; let mut rtv = None;
            device.CreateTexture2D(&rt_desc, None, Some(&mut rt)).unwrap();
            device.CreateTexture2D(&st_desc, None, Some(&mut st)).unwrap();
            let rt = rt.unwrap(); let st = st.unwrap();
            device.CreateRenderTargetView(&rt, None, Some(&mut rtv)).unwrap();
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: width as f32, Height: height as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            context.RSSetViewports(Some(&[vp]));
            context.OMSetRenderTargets(Some(&[Some(rtv.unwrap())]), None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&vs.unwrap(), None);
            context.PSSetSamplers(0, Some(&[Some(samp)]));
            let ps_bg = ps_bg.unwrap();
            let ps_sp = ps_sp.unwrap();
            let save_frame = |path: &str, sprites: &[LiveSprite], bg_const: &RippleConstants| {
                context.OMSetBlendState(&blend_opaque, None, 0xFFFF_FFFF);
                upload_cb(&context, &cb_bg, bg_const);
                context.PSSetShader(&ps_bg, None);
                context.PSSetConstantBuffers(0, Some(&[Some(cb_bg.clone())]));
                context.PSSetShaderResources(0, Some(&[Some(bg_srv.clone())]));
                context.Draw(3, 0);

                let mut r_arr = [[0.0f32; 4]; MAX_RIPPLES];
                for (i, r) in ripples.iter().enumerate() { r_arr[i] = [r.x, r.y, r.age, r.strength]; }
                context.OMSetBlendState(&blend_alpha, None, 0xFFFF_FFFF);
                context.PSSetShader(&ps_sp, None);
                context.PSSetConstantBuffers(0, Some(&[Some(cb_sp.clone())]));
                for shadow in [1.0f32, 0.0] {
                    for sp in sprites {
                        let ox = if shadow > 0.5 { 0.012 } else { 0.0 };
                        let oy = if shadow > 0.5 { 0.018 } else { 0.0 };
                        let sc = SpriteConstants { res: [width as f32, height as f32, img_w as f32, img_h as f32], pose: [sp.pos[0] + ox, sp.pos[1] + oy, sp.heading, sp.scale], anim: [sp.swim_phase, 0.0, shadow, if shadow > 0.5 { 0.92 } else { 1.0 }], ripples: r_arr };
                        upload_cb(&context, &cb_sp, &sc);
                        context.PSSetShaderResources(0, Some(&[Some(sp.srv.clone())]));
                        context.Draw(3, 0);
                    }
                }
                context.CopyResource(&st, &rt);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&st, 0, windows::Win32::Graphics::Direct3D11::D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
                let mut rgb = vec![0u8; (width * height * 3) as usize];
                for y in 0..height as usize {
                    let row = std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), (width * 4) as usize);
                    for x in 0..width as usize {
                        rgb[(y * width as usize + x) * 3] = row[x * 4];
                        rgb[(y * width as usize + x) * 3 + 1] = row[x * 4 + 1];
                        rgb[(y * width as usize + x) * 3 + 2] = row[x * 4 + 2];
                    }
                }
                context.Unmap(&st, 0);
                image::ImageBuffer::<image::Rgb<u8>, Vec<u8>>::from_raw(width, height, rgb).unwrap().save(path).unwrap();
            };
            save_frame(&out_raw, &sprites, &bg_c);
            // Also emit a second frame +5.5s later with reacted lily pad & lotus impulse to confirm zero tearing!
            for sp in &mut sprites {
                sp.u = (sp.u + 5.5 * sp.speed).rem_euclid(1.0);
                sp.swim_phase += 5.5 * sp.swim_rate;
                let (pos, vel) = catmull_rom_closed(&sp.path, sp.u);
                sp.pos = pos;
                sp.heading = vel[1].atan2(vel[0] * aspect);
            }
            let out_t2 = out_raw.replace(".jpg", "_t2.jpg");
            if out_t2 != out_raw {
                save_frame(&out_t2, &sprites, &bg_c_t2);
            }
        }
    }
}
