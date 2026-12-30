//! Pure-Rust + Direct3D 11 native renderer for Wallpaper Engine `PKGV00xx` scene packages.
//! Zero Chromium / WebView2, zero disk extraction, display-native GPU texture scaling,
//! per-slot `.tex` sampler flags, material `combos` + WE preprocessor, 8-slot pluck waves,
//! and pre-decoded WASAPI PCM SFX mixing.

use super::pkg_audio::PkgAudioPlayer;
use super::pkg_bones::{BoneConstants, BoneRigState};
use super::pkg_particles::PkgParticleSystem;
use super::pkg_physics::{
    is_cursor_over_desktop, screen_to_scene_topdown, PkgPhysics, MAX_PLUCK_SLOTS,
};
use super::player::{
    consume_waitable_slot, create_d3d11_device, create_host_window, create_swap_chain,
    is_dxgi_device_lost_hr, DCompState, OwnedHwnd,
};
use super::{attach_to_desktop, DesktopHost, OwnedHandle};
use crate::config::FitMode;
use crate::pkg_engine::{
    compute_native_tex_scale, decode_tex_mip0, parse_mdl_rest_mesh, parse_pkg_properties,
    parse_scene_spec, PkgArchive, PkgBlend, PkgMoonSpec, PkgProperty, PkgShaderKind, PkgVertex,
    TexFormat,
};
use crate::pkg_shader::{
    shader_supports_vertex_skinning, transpile_we_frag_to_hlsl_with_combos,
    transpile_we_vert_to_hlsl_ex,
};
use crate::platform::{MonitorInfo, TickOutcome};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;
use windows::core::PCSTR;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD,
    D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC2_UNORM, DXGI_FORMAT_BC3_UNORM,
    DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32B32A32_UINT, DXGI_FORMAT_R32G32B32_FLOAT,
    DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_UINT,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGISwapChain1, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT, DXGI_PRESENT_DO_NOT_WAIT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct LayerConstants {
    ortho: [f32; 2],
    target: [f32; 2],
    origin: [f32; 2],
    scale: [f32; 2],
    offset: [f32; 2],
    alpha: f32,
    fit_mode: f32, // 0=fill, 1=fit, 2=stretch
    time: f32,
    sway_amp: f32,
    _pad: [f32; 2],
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct PkgConstants {
    mvp: [f32; 16],
    color4: [f32; 4],
    frame: [f32; 4],
    core: [f32; 4],
    plucks: [[f32; 4]; MAX_PLUCK_SLOTS],
    time_vec: [f32; 4],  // x=time, y=0, z=cursor_nx, w=cursor_ny
    audio: [f32; 4],     // bass, mid, treble, rms
    tex_res: [f32; 4],   // tex0_w, tex0_h, ortho_w, ortho_h
    mouse_vel: [f32; 4], // cursor_scene_x, cursor_scene_y, vel_x, vel_y
    origin: [f32; 4],    // origin_x, origin_y, sway_scale, 0
}

const PKG_HLSL: &str = r#"
cbuffer LayerCB : register(b0) {
    float2 u_ortho;
    float2 u_target;
    float2 u_origin;
    float2 u_scale;
    float2 u_offset;
    float  u_alpha;
    float  u_fit_mode;
    float  u_time;
    float  u_sway_amp;
    float2 u_pad;
};

struct VSIn {
    float2 pos  : POSITION;
    float2 uv   : TEXCOORD0;
    float  sway : TEXCOORD1;
};

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(VSIn inp) {
    VSOut o;
    float phase = u_origin.x * 0.0023 + u_origin.y * 0.0017 + inp.pos.x * 0.003 + inp.pos.y * 0.002;
    float gust = sin(u_time * 1.15 + phase) * 0.65 + sin(u_time * 2.1 + phase * 1.7) * 0.35;
    float drift_y = cos(u_time * 0.85 + phase * 1.3) * 0.45;
    float2 sway_vec = float2(gust * 9.0 + u_offset.x * 0.035, drift_y * 4.0 + u_offset.y * 0.02) * inp.sway * u_sway_amp;
    float2 world = u_origin + inp.pos * u_scale + u_offset + sway_vec;
    float2 norm = world / max(u_ortho, 1.0);
    float2 p = norm * 2.0 - 1.0;

    float src_ar = u_ortho.x / max(u_ortho.y, 1.0);
    float dst_ar = u_target.x / max(u_target.y, 1.0);
    if (u_fit_mode < 0.5) {
        if (dst_ar > src_ar) p.y *= dst_ar / src_ar;
        else p.x *= src_ar / dst_ar;
    } else if (u_fit_mode < 1.5) {
        if (dst_ar > src_ar) p.x *= src_ar / dst_ar;
        else p.y *= dst_ar / src_ar;
    }
    o.pos = float4(p, 0.0, 1.0);
    o.uv = inp.uv;
    return o;
}

Texture2D u_tex : register(t0);
SamplerState u_samp : register(s0);

float4 ps_main(VSOut inp) : SV_Target {
    float4 c = u_tex.Sample(u_samp, inp.uv);
    return float4(c.rgb, c.a * u_alpha);
}
"#;

pub(super) struct CustomShaderPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
}

#[derive(Clone)]
struct CachedTex {
    srv: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
    /// Raw `.tex` flags (`0x1` = point/no-interp, `0x2` = clamp UV).
    flags: u32,
}

pub(super) struct GpuLayer {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    vertex_stride: u32,
    pub(super) bone_rig: Option<BoneRigState>,
    index_count: u32,
    srvs: [Option<ID3D11ShaderResourceView>; 4],
    samplers: [Option<ID3D11SamplerState>; 4],
    tex0_size: [f32; 2],
    custom_shader_key: Option<String>,
    shader_short: String,
    pub(super) origin: [f32; 2],
    pub(super) scale: [f32; 2],
    parallax: [f32; 2],
    alpha: f32,
    blend: PkgBlend,
    eclipse_fx: bool,
    is_core: bool,
    const_color4: Option<[f32; 4]>,
}

pub(super) struct PipelineAssets {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    cb: ID3D11Buffer,
    custom_cb: ID3D11Buffer,
    bones_cb: ID3D11Buffer,
    rasterizer: ID3D11RasterizerState,
    blend_opaque: ID3D11BlendState,
    blend_alpha: ID3D11BlendState,
    blend_add: ID3D11BlendState,
}

fn compile_hlsl(src: &str, entry: &str, target: &str) -> Result<ID3DBlob> {
    let entry_c = std::ffi::CString::new(entry)?;
    let target_c = std::ffi::CString::new(target)?;
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            src.as_ptr() as *const _,
            src.len(),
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
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    b.GetBufferPointer() as *const u8,
                    b.GetBufferSize(),
                ))
                .into_owned()
            })
            .unwrap_or_default();
        bail!("PKG HLSL compile ({entry}) failed: {e}: {msg}");
    }
    code.context("D3DCompile returned empty bytecode")
}

fn create_blend_state(device: &ID3D11Device, mode: PkgBlend) -> Result<ID3D11BlendState> {
    let rt = match mode {
        PkgBlend::Opaque => D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: false.into(),
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        },
        PkgBlend::Alpha => D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        },
        PkgBlend::Additive => D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_ONE,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        },
    };
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = rt;
    let mut out: Option<ID3D11BlendState> = None;
    unsafe {
        device.CreateBlendState(&desc, Some(&mut out))?;
    }
    out.context("CreateBlendState returned None")
}

fn make_sampler(device: &ID3D11Device, point: bool, wrap: bool) -> Result<ID3D11SamplerState> {
    let addr = if wrap {
        D3D11_TEXTURE_ADDRESS_WRAP
    } else {
        D3D11_TEXTURE_ADDRESS_CLAMP
    };
    let desc = D3D11_SAMPLER_DESC {
        Filter: if point {
            D3D11_FILTER_MIN_MAG_MIP_POINT
        } else {
            D3D11_FILTER_MIN_MAG_MIP_LINEAR
        },
        AddressU: addr,
        AddressV: addr,
        AddressW: addr,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut out: Option<ID3D11SamplerState> = None;
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut out))?;
    }
    out.context("CreateSamplerState returned None")
}

pub(super) fn create_pipeline(device: &ID3D11Device) -> Result<PipelineAssets> {
    let vs_blob = compile_hlsl(PKG_HLSL, "vs_main", "vs_5_0")?;
    let ps_blob = compile_hlsl(PKG_HLSL, "ps_main", "ps_5_0")?;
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

        let pos_name = b"POSITION\0";
        let uv_name = b"TEXCOORD\0";
        let layout_desc = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(pos_name.as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(uv_name.as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(uv_name.as_ptr()),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut input_layout: Option<ID3D11InputLayout> = None;
        device.CreateInputLayout(&layout_desc, vs_slice, Some(&mut input_layout))?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<LayerConstants>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut cb: Option<ID3D11Buffer> = None;
        device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;

        let custom_cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<PkgConstants>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut custom_cb: Option<ID3D11Buffer> = None;
        device.CreateBuffer(&custom_cb_desc, None, Some(&mut custom_cb))?;

        let bones_init_data = BoneConstants::default();
        let bones_cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<BoneConstants>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let bones_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: &bones_init_data as *const _ as *const _,
            ..Default::default()
        };
        let mut bones_cb: Option<ID3D11Buffer> = None;
        device.CreateBuffer(&bones_cb_desc, Some(&bones_init), Some(&mut bones_cb))?;

        let rast_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let mut rasterizer: Option<ID3D11RasterizerState> = None;
        device.CreateRasterizerState(&rast_desc, Some(&mut rasterizer))?;

        Ok(PipelineAssets {
            vs: vs.context("VS None")?,
            ps: ps.context("PS None")?,
            input_layout: input_layout.context("InputLayout None")?,
            cb: cb.context("CB None")?,
            custom_cb: custom_cb.context("CustomCB None")?,
            bones_cb: bones_cb.context("BonesCB None")?,
            rasterizer: rasterizer.context("Rasterizer None")?,
            blend_opaque: create_blend_state(device, PkgBlend::Opaque)?,
            blend_alpha: create_blend_state(device, PkgBlend::Alpha)?,
            blend_add: create_blend_state(device, PkgBlend::Additive)?,
        })
    }
}

fn upload_texture(
    device: &ID3D11Device,
    archive: &mut PkgArchive,
    tex_entry: &str,
    display_scale: f32,
) -> Result<(CachedTex, u64)> {
    let raw = archive.read_entry(tex_entry)?;
    let decoded = decode_tex_mip0(&raw, display_scale)?;
    drop(raw);

    let (dxgi_fmt, row_pitch, gpu_bytes): (_, u32, u64) = match decoded.format {
        TexFormat::Rgba8 => (
            DXGI_FORMAT_R8G8B8A8_UNORM,
            decoded.width * 4,
            (decoded.width as u64) * (decoded.height as u64) * 4,
        ),
        TexFormat::Bc1 => {
            let bw = decoded.width.div_ceil(4).max(1);
            let bh = decoded.height.div_ceil(4).max(1);
            (DXGI_FORMAT_BC1_UNORM, bw * 8, (bw as u64) * (bh as u64) * 8)
        }
        TexFormat::Bc2 => {
            let bw = decoded.width.div_ceil(4).max(1);
            let bh = decoded.height.div_ceil(4).max(1);
            (DXGI_FORMAT_BC2_UNORM, bw * 16, (bw as u64) * (bh as u64) * 16)
        }
        TexFormat::Bc3 => {
            let bw = decoded.width.div_ceil(4).max(1);
            let bh = decoded.height.div_ceil(4).max(1);
            (DXGI_FORMAT_BC3_UNORM, bw * 16, (bw as u64) * (bh as u64) * 16)
        }
    };

    let desc = D3D11_TEXTURE2D_DESC {
        Width: decoded.width,
        Height: decoded.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: dxgi_fmt,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: decoded.bytes.as_ptr() as *const _,
        SysMemPitch: row_pitch,
        SysMemSlicePitch: 0,
    };

    let mut tex: Option<ID3D11Texture2D> = None;
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let tex = tex.context("CreateTexture2D returned None")?;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
    }
    Ok((
        CachedTex {
            srv: srv.context("CreateSRV returned None")?,
            width: decoded.width,
            height: decoded.height,
            flags: decoded.flags,
        },
        gpu_bytes,
    ))
}

fn create_mesh_buffers_raw<T>(
    device: &ID3D11Device,
    vertices: &[T],
    indices: &[u32],
) -> Result<(ID3D11Buffer, ID3D11Buffer)> {
    let vb_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(vertices) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        ..Default::default()
    };
    let vb_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: vertices.as_ptr() as *const _,
        ..Default::default()
    };
    let ib_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(indices) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
        ..Default::default()
    };
    let ib_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: indices.as_ptr() as *const _,
        ..Default::default()
    };
    let mut vb: Option<ID3D11Buffer> = None;
    let mut ib: Option<ID3D11Buffer> = None;
    unsafe {
        device.CreateBuffer(&vb_desc, Some(&vb_init), Some(&mut vb))?;
        device.CreateBuffer(&ib_desc, Some(&ib_init), Some(&mut ib))?;
    }
    Ok((vb.context("VB None")?, ib.context("IB None")?))
}

fn compile_custom_shader(
    device: &ID3D11Device,
    archive: &mut PkgArchive,
    vert_entry: &str,
    frag_entry: &str,
    combos: &HashMap<String, i32>,
    enable_skinning: bool,
) -> Result<CustomShaderPipeline> {
    let vsrc = String::from_utf8_lossy(&archive.read_entry(vert_entry)?).into_owned();
    let fsrc = String::from_utf8_lossy(&archive.read_entry(frag_entry)?).into_owned();
    let vhlsl = transpile_we_vert_to_hlsl_ex(&vsrc, combos, enable_skinning);
    let fhlsl = transpile_we_frag_to_hlsl_with_combos(&fsrc, combos);
    let vs_blob = compile_hlsl(&vhlsl, "vs_main", "vs_5_0")?;
    let ps_blob = compile_hlsl(&fhlsl, "ps_main", "ps_5_0")?;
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

        let pos_name = b"POSITION\0";
        let uv_name = b"TEXCOORD\0";
        let bidx_name = b"BLENDINDICES\0";
        let bwgt_name = b"BLENDWEIGHT\0";
        let mut layout_desc = if enable_skinning {
            vec![
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(pos_name.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32B32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(uv_name.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 12,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(bidx_name.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32B32A32_UINT,
                    InputSlot: 0,
                    AlignedByteOffset: 20,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(bwgt_name.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 36,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
            ]
        } else {
            vec![
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(pos_name.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(uv_name.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 8,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
            ]
        };
        if !enable_skinning && vhlsl.contains("a_Sway : TEXCOORD1") {
            layout_desc.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(uv_name.as_ptr()),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        }
        let mut input_layout: Option<ID3D11InputLayout> = None;
        device.CreateInputLayout(&layout_desc, vs_slice, Some(&mut input_layout))?;
        Ok(CustomShaderPipeline {
            vs: vs.context("Custom VS None")?,
            ps: ps.context("Custom PS None")?,
            input_layout: input_layout.context("Custom InputLayout None")?,
        })
    }
}

fn combo_cache_key(name: &str, combos: &HashMap<String, i32>) -> String {
    if combos.is_empty() {
        return name.to_string();
    }
    let sorted: BTreeMap<&str, i32> = combos.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let mut key = String::from(name);
    for (k, v) in sorted {
        key.push('|');
        key.push_str(k);
        key.push('=');
        key.push_str(&v.to_string());
    }
    key
}

fn compute_custom_mvp(
    ortho: [f32; 2],
    target: [f32; 2],
    origin: [f32; 2],
    scale: [f32; 2],
    offset: [f32; 2],
    fit_mode: FitMode,
) -> [f32; 16] {
    let ow = ortho[0].max(1.0);
    let oh = ortho[1].max(1.0);
    let src_ar = ow / oh;
    let dst_ar = target[0].max(1.0) / target[1].max(1.0);
    let (ax, ay) = match fit_mode {
        FitMode::Fill => {
            if dst_ar > src_ar {
                (1.0, dst_ar / src_ar)
            } else {
                (src_ar / dst_ar, 1.0)
            }
        }
        FitMode::Fit => {
            if dst_ar > src_ar {
                (src_ar / dst_ar, 1.0)
            } else {
                (1.0, dst_ar / src_ar)
            }
        }
        FitMode::Stretch => (1.0, 1.0),
    };
    let sx = scale[0] * (2.0 / ow) * ax;
    let sy = scale[1] * (2.0 / oh) * ay;
    let tx = ((origin[0] + offset[0]) * (2.0 / ow) - 1.0) * ax;
    let ty = ((origin[1] + offset[1]) * (2.0 / oh) - 1.0) * ay;
    [
        sx, 0.0, 0.0, 0.0, // row 0
        0.0, sy, 0.0, 0.0, // row 1
        0.0, 0.0, 0.0, 0.0, // row 2
        tx, ty, 0.0, 1.0, // row 3
    ]
}

fn upload_texture_cached(
    device: &ID3D11Device,
    archive: &mut PkgArchive,
    tex_cache: &mut HashMap<String, CachedTex>,
    total_vram: &mut u64,
    tex_entry: &str,
    display_scale: f32,
) -> Result<CachedTex> {
    let key = tex_entry.to_ascii_lowercase();
    if let Some(existing) = tex_cache.get(&key) {
        return Ok(existing.clone());
    }
    let tex_scale = if key.ends_with("/s_blue.tex")
        || key.ends_with("/s_regolith.tex")
        || key.ends_with("/s_limb.tex")
        || key.ends_with("/s_contact.tex")
        || key.ends_with("/s_splinters.tex")
        || key.ends_with("/s_silver.tex")
    {
        1.0
    } else {
        display_scale
    };
    let (new_tex, bytes) = upload_texture(device, archive, tex_entry, tex_scale)?;
    *total_vram += bytes;
    tex_cache.insert(key, new_tex.clone());
    Ok(new_tex)
}

pub(super) struct LoadedPkgScene {
    pub(super) layers: Vec<GpuLayer>,
    pub(super) custom_shaders: HashMap<String, CustomShaderPipeline>,
    pub(super) particles: Option<PkgParticleSystem>,
    pub(super) ortho: [f32; 2],
    pub(super) clear_color: [f32; 3],
    pub(super) moon: Option<PkgMoonSpec>,
    pub(super) vram_bytes: u64,
    pub(super) layer_count: usize,
    pub(super) has_animated: bool,
}

pub(super) fn load_scene_gpu_layers(
    device: &ID3D11Device,
    pkg_path: &Path,
    target_w: u32,
    target_h: u32,
) -> Result<LoadedPkgScene> {
    let mut archive = PkgArchive::open(pkg_path)?;
    let spec = parse_scene_spec(&mut archive)?;
    let scale = compute_native_tex_scale(spec.ortho_w, spec.ortho_h, target_w, target_h);

    let mut tex_cache: HashMap<String, CachedTex> = HashMap::new();
    let mut sampler_cache: [Option<ID3D11SamplerState>; 4] = [None, None, None, None];
    let mut custom_shaders: HashMap<String, CustomShaderPipeline> = HashMap::new();
    let mut total_vram = 0u64;
    let mut layers = Vec::with_capacity(spec.layers.len());
    let mut has_animated = false;

    for layer in &spec.layers {
        let parsed_mesh = layer
            .mdl_entry
            .as_deref()
            .and_then(|mdl| archive.read_entry(mdl).ok())
            .and_then(|b| parse_mdl_rest_mesh(&b).ok());

        let mut custom_shader_key: Option<String> = None;
        let mut shader_short = String::new();
        let mut use_skinning = false;
        if let PkgShaderKind::Custom {
            name,
            vert_entry,
            frag_entry,
        } = &layer.shader_kind
        {
            let has_rig = parsed_mesh
                .as_ref()
                .is_some_and(|m| m.bones.len() > 1 && !m.skin_verts.is_empty());
            if has_rig {
                if let Ok(vbytes) = archive.read_entry(vert_entry) {
                    let vsrc = String::from_utf8_lossy(&vbytes);
                    use_skinning = shader_supports_vertex_skinning(&vsrc);
                }
            }
            let base_key = if use_skinning {
                format!("{name}:skin")
            } else {
                name.clone()
            };
            let ck = combo_cache_key(&base_key, &layer.combos);
            if !custom_shaders.contains_key(&ck) {
                match compile_custom_shader(
                    device,
                    &mut archive,
                    vert_entry,
                    frag_entry,
                    &layer.combos,
                    use_skinning,
                ) {
                    Ok(pipe) => {
                        custom_shaders.insert(ck.clone(), pipe);
                    }
                    Err(_) => continue,
                }
            }
            shader_short = name.clone();
            custom_shader_key = Some(ck);
            has_animated = true;
        }

        let mut srvs: [Option<ID3D11ShaderResourceView>; 4] = [None, None, None, None];
        let mut tex_flags = [2u32; 4]; // default clamp
        let mut tex0_size = [spec.ortho_w, spec.ortho_h];
        let mut first_ok = false;

        if custom_shader_key.is_some() {
            for (slot, tex_path) in layer.tex_entries.iter().take(4).enumerate() {
                if let Ok(tex) = upload_texture_cached(
                    device,
                    &mut archive,
                    &mut tex_cache,
                    &mut total_vram,
                    tex_path,
                    scale,
                ) {
                    if slot == 0 {
                        first_ok = true;
                        tex0_size = [tex.width as f32, tex.height as f32];
                    }
                    tex_flags[slot] = tex.flags;
                    srvs[slot] = Some(tex.srv);
                }
            }
        } else if let Ok(tex) = upload_texture_cached(
            device,
            &mut archive,
            &mut tex_cache,
            &mut total_vram,
            &layer.tex_entry,
            scale,
        ) {
            tex_flags[0] = tex.flags;
            tex0_size = [tex.width as f32, tex.height as f32];
            srvs[0] = Some(tex.srv);
            first_ok = true;
        }
        if !first_ok {
            continue;
        }

        let (vb, ib, index_count, vertex_stride, bone_rig) = if let Some(m) = parsed_mesh {
            let is_core_layer = layer.name.eq_ignore_ascii_case("s_core");
            if use_skinning {
                if let Some(rig) = if is_core_layer {
                    None
                } else {
                    BoneRigState::new(m.bones, [layer.origin_x, layer.origin_y])
                } {
                    let Ok((vb, ib)) = create_mesh_buffers_raw(device, &m.skin_verts, &m.indices)
                    else {
                        continue;
                    };
                    has_animated = true;
                    (
                        vb,
                        ib,
                        m.indices.len() as u32,
                        std::mem::size_of::<crate::pkg_engine::PkgSkinVertex>() as u32,
                        Some(rig),
                    )
                } else {
                    // Safe fallback: if a bone rig has cycles, >64 bones, or is a pinned core,
                    // render the layer with its static rest mesh instead of dropping it silently.
                    let Ok((vb, ib)) = create_mesh_buffers_raw(device, &m.vertices, &m.indices)
                    else {
                        continue;
                    };
                    custom_shader_key = None;
                    shader_short.clear();
                    (
                        vb,
                        ib,
                        m.indices.len() as u32,
                        std::mem::size_of::<PkgVertex>() as u32,
                        None,
                    )
                }
            } else {
                if m.vertices.iter().any(|v| v.sway > 0.01) {
                    has_animated = true;
                }
                let Ok((vb, ib)) = create_mesh_buffers_raw(device, &m.vertices, &m.indices) else {
                    continue;
                };
                (
                    vb,
                    ib,
                    m.indices.len() as u32,
                    std::mem::size_of::<PkgVertex>() as u32,
                    None,
                )
            }
        } else {
            let (verts, idxs) = make_quad(layer.width, layer.height);
            let Ok((vb, ib)) = create_mesh_buffers_raw(device, &verts, &idxs) else {
                continue;
            };
            (
                vb,
                ib,
                idxs.len() as u32,
                std::mem::size_of::<PkgVertex>() as u32,
                None,
            )
        };

        let samplers = make_layer_samplers(device, &tex_flags, &mut sampler_cache);
        layers.push(GpuLayer {
            vb,
            ib,
            vertex_stride,
            bone_rig,
            index_count,
            srvs,
            samplers,
            tex0_size,
            custom_shader_key,
            shader_short,
            origin: [layer.origin_x, layer.origin_y],
            scale: [layer.scale_x, layer.scale_y],
            parallax: [layer.parallax_x, layer.parallax_y],
            alpha: layer.alpha,
            blend: layer.blend,
            eclipse_fx: layer.eclipse_fx,
            is_core: layer.name.eq_ignore_ascii_case("s_core"),
            const_color4: layer.const_values.get("g_color4").copied().or_else(|| {
                layer.const_values.get("ui_color").copied()
            }),
        });
    }

    if layers.is_empty() {
        bail!("No renderable layers found inside scene.pkg.");
    }
    let particles = if !spec.particles.is_empty() {
        match PkgParticleSystem::new(device, &spec.particles, [spec.ortho_w, spec.ortho_h]) {
            Ok(ps) => {
                has_animated = true;
                Some(ps)
            }
            Err(_) => None,
        }
    } else {
        None
    };

    Ok(LoadedPkgScene {
        layers,
        custom_shaders,
        particles,
        ortho: [spec.ortho_w, spec.ortho_h],
        clear_color: spec.clear_color,
        moon: spec.moon,
        vram_bytes: total_vram,
        layer_count: spec.layers.len(),
        has_animated,
    })
}

fn make_quad(w: f32, h: f32) -> (Vec<PkgVertex>, Vec<u32>) {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let verts = vec![
        PkgVertex { x: -hw, y: hh, u: 0.0, v: 0.0, sway: 0.0 },
        PkgVertex { x: hw, y: hh, u: 1.0, v: 0.0, sway: 0.0 },
        PkgVertex { x: hw, y: -hh, u: 1.0, v: 1.0, sway: 0.0 },
        PkgVertex { x: -hw, y: -hh, u: 0.0, v: 1.0, sway: 0.0 },
    ];
    let idxs = vec![0, 1, 2, 0, 2, 3];
    (verts, idxs)
}

pub(super) struct DrawFrame<'a> {
    pub(super) rtv: &'a ID3D11RenderTargetView,
    pub(super) target_w: u32,
    pub(super) target_h: u32,
    pub(super) ortho: [f32; 2],
    pub(super) clear_color: [f32; 3],
    pub(super) fit_mode: FitMode,
    pub(super) mouse_offset: [f32; 2],
    pub(super) cursor_norm: [f32; 2],
    pub(super) cursor_scene: [f32; 2],
    pub(super) time: f32,
    pub(super) dt: f32,
    pub(super) sway_amp: f32,
    pub(super) physics: &'a PkgPhysics,
    pub(super) particles: Option<&'a PkgParticleSystem>,
}

#[inline]
pub(super) unsafe fn upload_dynamic_bytes(
    context: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    src: *const u8,
    byte_len: usize,
) {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if context
        .Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
        .is_ok()
        && !mapped.pData.is_null()
    {
        std::ptr::copy_nonoverlapping(src, mapped.pData as *mut u8, byte_len);
        context.Unmap(buf, 0);
    }
}

fn make_layer_samplers(
    device: &ID3D11Device,
    tex_flags: &[u32; 4],
    cache: &mut [Option<ID3D11SamplerState>; 4],
) -> [Option<ID3D11SamplerState>; 4] {
    let mut out: [Option<ID3D11SamplerState>; 4] = [None, None, None, None];
    for (slot, &flags) in tex_flags.iter().enumerate() {
        let point = (flags & 0x1) != 0;
        let wrap = flags != 0 && (flags & 0x2) == 0;
        let idx = (point as usize) * 2 + (wrap as usize);
        if cache[idx].is_none() {
            cache[idx] = make_sampler(device, point, wrap).ok();
        }
        out[slot] = cache[idx].clone();
    }
    out
}

pub(super) fn draw_layers(
    context: &ID3D11DeviceContext,
    assets: &PipelineAssets,
    custom_shaders: &HashMap<String, CustomShaderPipeline>,
    layers: &mut [GpuLayer],
    frame: DrawFrame<'_>,
) {
    let DrawFrame {
        rtv,
        target_w,
        target_h,
        ortho,
        clear_color,
        fit_mode,
        mouse_offset,
        cursor_norm,
        cursor_scene,
        time,
        dt,
        sway_amp,
        physics,
        particles,
    } = frame;
    let fit_f = match fit_mode {
        FitMode::Fill => 0.0,
        FitMode::Fit => 1.0,
        FitMode::Stretch => 2.0,
    };
    let vp = D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: target_w as f32,
        Height: target_h as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };
    let plucks = physics.plucks_cb(time);
    let mut last_blend: Option<PkgBlend> = None;
    let mut last_pipe_key: Option<&str> = None;
    let mut last_is_std = false;
    let mut bones_bound = false;
    let mut custom_cb_bound = false;
    let mut std_cb_bound = false;
    unsafe {
        context.ClearRenderTargetView(rtv, &[clear_color[0], clear_color[1], clear_color[2], 1.0]);
        context.RSSetViewports(Some(&[vp]));
        context.RSSetState(&assets.rasterizer);
        context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        let vb_off = 0u32;
        let first_add_idx = layers
            .iter()
            .position(|l| l.blend == PkgBlend::Additive)
            .unwrap_or(layers.len());
        let mut drew_alpha_p = false;
        let mut drew_add_p = false;
        for (layer_idx, layer) in layers.iter_mut().enumerate() {
            if let Some(ps) = particles {
                if !drew_alpha_p && layer_idx == 1 {
                    ps.draw_alpha(context, &assets.rasterizer, &assets.blend_alpha, target_w, target_h, fit_mode);
                    last_blend = None;
                    last_pipe_key = None;
                    last_is_std = false;
                    bones_bound = false;
                    custom_cb_bound = false;
                    std_cb_bound = false;
                    drew_alpha_p = true;
                }
                if !drew_add_p && layer_idx == first_add_idx && layer_idx > 0 {
                    ps.draw_additive(context, &assets.rasterizer, &assets.blend_add, target_w, target_h, fit_mode);
                    last_blend = None;
                    last_pipe_key = None;
                    last_is_std = false;
                    bones_bound = false;
                    custom_cb_bound = false;
                    std_cb_bound = false;
                    drew_add_p = true;
                }
            }
            let offset = [
                mouse_offset[0] * layer.parallax[0] * ortho[0] * 0.025,
                mouse_offset[1] * layer.parallax[1] * ortho[1] * 0.025,
            ];
            if last_blend != Some(layer.blend) {
                let bs = match layer.blend {
                    PkgBlend::Opaque => &assets.blend_opaque,
                    PkgBlend::Alpha => &assets.blend_alpha,
                    PkgBlend::Additive => &assets.blend_add,
                };
                context.OMSetBlendState(bs, None, 0xFFFF_FFFF);
                last_blend = Some(layer.blend);
            }
            let stride = layer.vertex_stride;
            context.IASetVertexBuffers(
                0,
                1,
                Some(&Some(layer.vb.clone())),
                Some(&stride),
                Some(&vb_off),
            );
            context.IASetIndexBuffer(&layer.ib, DXGI_FORMAT_R32_UINT, 0);

            if let Some((pkey, pipe)) = layer
                .custom_shader_key
                .as_deref()
                .and_then(|k| custom_shaders.get(k).map(|p| (k, p)))
            {
                let sh_name = layer.shader_short.as_str();
                let c4 = if !sh_name.starts_with("stm_") {
                    layer
                        .const_color4
                        .unwrap_or_else(|| physics.color4(sh_name, layer.is_core))
                } else {
                    physics.color4(sh_name, layer.is_core)
                };
                if layer.eclipse_fx && c4[1] <= 0.001 {
                    continue;
                }
                let arm_angle = 0.00965 * physics.contact_pressure;
                let (frame_v, core_v, layer_plucks) = match sh_name {
                    "stm_moon" => (
                        [arm_angle, physics.eclipse_t, physics.dip, physics.reignite],
                        [
                            if physics.eclipse_active { 1.0 } else { 0.0 },
                            0.0,
                            physics.contact_pressure,
                            0.0,
                        ],
                        [[0.0; 4]; MAX_PLUCK_SLOTS],
                    ),
                    "stm_touch" => (
                        [arm_angle, 0.0, 0.0, 0.0],
                        [0.0, 0.0, physics.contact_pressure, 0.0],
                        [[0.0; 4]; MAX_PLUCK_SLOTS],
                    ),
                    "stm_orbit" => ([arm_angle, 0.0, 0.0, 0.0], [0.0; 4], plucks),
                    _ => ([arm_angle, 0.0, 0.0, 0.0], [0.0; 4], [[0.0; 4]; MAX_PLUCK_SLOTS]),
                };
                let sway_scale = match sh_name {
                    "stm_lock" | "stm_gown" | "stm_plume" | "stm_linen" if !layer.is_core => {
                        sway_amp
                    }
                    "stm_still" | "stm_visage" | "stm_moon" | "stm_touch" | "stm_dust"
                    | "stm_inner" | "stm_orbit" | "stm_gather" | "stm_clock" => 0.0,
                    _ => sway_amp,
                };
                let ccb = PkgConstants {
                    mvp: compute_custom_mvp(
                        ortho,
                        [target_w as f32, target_h as f32],
                        layer.origin,
                        layer.scale,
                        offset,
                        fit_mode,
                    ),
                    color4: c4,
                    frame: frame_v,
                    core: core_v,
                    plucks: layer_plucks,
                    time_vec: [time, 0.0, cursor_norm[0], cursor_norm[1]],
                    audio: [
                        physics.bass,
                        physics.mid,
                        physics.treble,
                        (physics.bass + physics.mid + physics.treble) * 0.333,
                    ],
                    tex_res: [layer.tex0_size[0], layer.tex0_size[1], ortho[0], ortho[1]],
                    mouse_vel: [
                        cursor_scene[0],
                        cursor_scene[1],
                        physics.cursor_vel[0],
                        physics.cursor_vel[1],
                    ],
                    origin: [layer.origin[0], layer.origin[1], sway_scale, 0.0],
                };
                upload_dynamic_bytes(
                    context,
                    &assets.custom_cb,
                    &ccb as *const _ as *const u8,
                    std::mem::size_of::<PkgConstants>(),
                );
                if let Some(rig) = layer.bone_rig.as_mut() {
                    if !layer.is_core {
                        let bone_bytes = rig.bone_count() * 64;
                        let bcb = if sway_amp > 0.001 {
                            rig.step(
                                time,
                                dt,
                                layer.origin,
                                layer.scale,
                                ortho[1],
                                cursor_scene,
                                physics.cursor_vel,
                                physics.impulse,
                            )
                        } else {
                            const ID: BoneConstants = BoneConstants {
                                mats: [[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 0.0]]; 64],
                            };
                            &ID
                        };
                        upload_dynamic_bytes(
                            context,
                            &assets.bones_cb,
                            bcb as *const _ as *const u8,
                            bone_bytes,
                        );
                        if !bones_bound {
                            context.VSSetConstantBuffers(1, Some(&[Some(assets.bones_cb.clone())]));
                            bones_bound = true;
                        }
                    }
                }
                if last_pipe_key != Some(pkey) || last_is_std {
                    context.IASetInputLayout(&pipe.input_layout);
                    context.VSSetShader(&pipe.vs, None);
                    context.PSSetShader(&pipe.ps, None);
                    last_pipe_key = Some(pkey);
                    last_is_std = false;
                }
                if !custom_cb_bound {
                    context.VSSetConstantBuffers(0, Some(&[Some(assets.custom_cb.clone())]));
                    context.PSSetConstantBuffers(0, Some(&[Some(assets.custom_cb.clone())]));
                    custom_cb_bound = true;
                    std_cb_bound = false;
                }
                context.PSSetSamplers(0, Some(&layer.samplers));
                context.PSSetShaderResources(0, Some(&layer.srvs));
                context.DrawIndexed(layer.index_count, 0, 0);
            } else {
                let cb = LayerConstants {
                    ortho,
                    target: [target_w as f32, target_h as f32],
                    origin: layer.origin,
                    scale: layer.scale,
                    offset,
                    alpha: layer.alpha,
                    fit_mode: fit_f,
                    time,
                    sway_amp,
                    _pad: [0.0; 2],
                };
                upload_dynamic_bytes(
                    context,
                    &assets.cb,
                    &cb as *const _ as *const u8,
                    std::mem::size_of::<LayerConstants>(),
                );
                if !last_is_std {
                    context.IASetInputLayout(&assets.input_layout);
                    context.VSSetShader(&assets.vs, None);
                    context.PSSetShader(&assets.ps, None);
                    last_is_std = true;
                    last_pipe_key = None;
                }
                if !std_cb_bound {
                    context.VSSetConstantBuffers(0, Some(&[Some(assets.cb.clone())]));
                    context.PSSetConstantBuffers(0, Some(&[Some(assets.cb.clone())]));
                    std_cb_bound = true;
                    custom_cb_bound = false;
                }
                context.PSSetSamplers(0, Some(&layer.samplers[..1]));
                context.PSSetShaderResources(0, Some(&layer.srvs[..1]));
                context.DrawIndexed(layer.index_count, 0, 0);
            }
        }
        if let Some(ps) = particles {
            if !drew_alpha_p {
                ps.draw_alpha(context, &assets.rasterizer, &assets.blend_alpha, target_w, target_h, fit_mode);
            }
            if !drew_add_p {
                ps.draw_additive(context, &assets.rasterizer, &assets.blend_add, target_w, target_h, fit_mode);
            }
        }
    }
}

pub struct PkgWallpaperPlayer {
    source_path: PathBuf,
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    assets: PipelineAssets,
    layers: Vec<GpuLayer>,
    custom_shaders: HashMap<String, CustomShaderPipeline>,
    particles: Option<PkgParticleSystem>,
    audio: Option<PkgAudioPlayer>,
    ortho: [f32; 2],
    clear_color: [f32; 3],
    properties: Vec<PkgProperty>,
    physics: PkgPhysics,
    interactive: bool,
    audio_reactive: bool,
    vram_bytes: u64,
    layer_count: usize,
    has_animated: bool,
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
    tex_cap_w: u32,
    tex_cap_h: u32,
    fit_mode: FitMode,
    paused: bool,
    elapsed_secs: f32,
    mouse_smooth: [f32; 2],
    cursor_norm: [f32; 2],
    cursor_scene: [f32; 2],
    last_drawn_mouse: [f32; 2],
    last_hover_pt: (i32, i32),
    cached_hover_over_desktop: bool,
    cached_hover_at: Instant,
    last_tick: Instant,
    force_one_frame: bool,
}

impl PkgWallpaperPlayer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: DesktopHost,
        monitor: &MonitorInfo,
        pkg_path: &Path,
        fit_mode: FitMode,
        eco_cap_1080p: bool,
        muted: bool,
        volume: f32,
        interactive: bool,
        audio_reactive: bool,
    ) -> Result<Self> {
        let hwnd = OwnedHwnd(create_host_window(monitor)?);
        attach_to_desktop(hwnd.raw(), host, monitor)?;

        let target_w = monitor.width.max(1) as u32;
        let target_h = monitor.height.max(1) as u32;
        let (tex_cap_w, tex_cap_h) = if eco_cap_1080p && target_w > 1920 {
            (1920, 1080)
        } else {
            (target_w, target_h)
        };

        let d3d_device = create_d3d11_device()?;
        let context = unsafe { d3d_device.GetImmediateContext()? };
        let assets = create_pipeline(&d3d_device)?;
        let LoadedPkgScene {
            layers,
            custom_shaders,
            particles,
            ortho,
            clear_color,
            moon,
            vram_bytes,
            layer_count,
            has_animated,
        } = load_scene_gpu_layers(&d3d_device, pkg_path, tex_cap_w, tex_cap_h)?;

        let properties = parse_pkg_properties(pkg_path);
        let audio = PkgAudioPlayer::open_from_pkg(pkg_path, muted, volume)
            .ok()
            .flatten();

        let (swap_chain, waitable_handle, dcomp, render_mode) =
            create_swap_chain(&d3d_device, hwnd.raw(), target_w, target_h)?;

        Ok(Self {
            source_path: pkg_path.to_path_buf(),
            d3d_device,
            context,
            assets,
            layers,
            custom_shaders,
            particles,
            audio,
            ortho,
            clear_color,
            properties,
            physics: PkgPhysics::new(moon),
            interactive,
            audio_reactive,
            vram_bytes,
            layer_count,
            has_animated,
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
            tex_cap_w,
            tex_cap_h,
            fit_mode,
            paused: false,
            elapsed_secs: 0.0,
            mouse_smooth: [0.0, 0.0],
            cursor_norm: [0.5, 0.5],
            cursor_scene: [-9999.0, -9999.0],
            last_drawn_mouse: [99.0, 99.0],
            last_hover_pt: (i32::MIN, i32::MIN),
            cached_hover_over_desktop: false,
            cached_hover_at: Instant::now(),
            last_tick: Instant::now(),
            force_one_frame: true,
        })
    }

    pub fn render_mode(&self) -> &'static str {
        self.render_mode
    }

    pub fn vram_mb(&self) -> f32 {
        self.vram_bytes as f32 / (1024.0 * 1024.0)
    }

    pub fn layer_count(&self) -> usize {
        self.layer_count
    }

    pub fn tex_cap(&self) -> (u32, u32) {
        (self.tex_cap_w, self.tex_cap_h)
    }

    pub fn is_eco_capped(&self) -> bool {
        self.tex_cap_w < self.target_w || self.tex_cap_h < self.target_h
    }

    pub fn properties(&self) -> &[PkgProperty] {
        &self.properties
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    pub fn track_count(&self) -> usize {
        self.audio.as_ref().map(|a| a.track_count()).unwrap_or(0)
    }

    pub fn has_plucks(&self) -> bool {
        self.audio.as_ref().is_some_and(|a| a.pluck_count() > 0)
    }

    pub fn set_audio(&mut self, muted: bool, volume: f32) {
        if let Some(a) = &mut self.audio {
            a.set_audio(muted, volume);
        }
    }

    pub fn set_interactive(&mut self, interactive: bool) {
        if self.interactive != interactive {
            self.interactive = interactive;
            self.last_hover_pt = (i32::MIN, i32::MIN);
            self.cached_hover_over_desktop = false;
            self.cursor_scene = [-9999.0, -9999.0];
            self.cursor_norm = [0.5, 0.5];
            self.force_one_frame = true;
        }
    }

    pub fn set_audio_reactive(&mut self, enabled: bool) {
        self.audio_reactive = enabled;
    }

    pub fn cycle_track(&mut self) -> Result<String> {
        let Some(a) = &mut self.audio else {
            bail!("This package has no embedded audio tracks.");
        };
        a.cycle_track(&self.source_path)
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

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if let Some(a) = &mut self.audio {
            a.set_paused(paused);
        }
        self.last_tick = Instant::now();
    }

    pub fn tick_frame(&mut self) -> TickOutcome {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .min(0.1);
        self.last_tick = now;

        if self.paused && !self.force_one_frame {
            return TickOutcome::Idle;
        }
        if !self.paused {
            self.elapsed_secs += dt;
        }

        let mut target_m = [0.0f32, 0.0f32];
        let mut cursor_scene: Option<(f32, f32)> = None;
        let mut desktop_active = false;
        let mut hover_active = false;
        let mut lbutton_down = false;

        if !self.paused && self.interactive {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let (left, top, width, height) = self.monitor_bounds;
                if width > 0
                    && height > 0
                    && pt.x >= left
                    && pt.x < left + width
                    && pt.y >= top
                    && pt.y < top + height
                {
                    if (pt.x, pt.y) != self.last_hover_pt
                        || now.saturating_duration_since(self.cached_hover_at).as_millis() >= 150
                    {
                        self.last_hover_pt = (pt.x, pt.y);
                        self.cached_hover_over_desktop = is_cursor_over_desktop(pt);
                        self.cached_hover_at = now;
                    }
                    if self.cached_hover_over_desktop {
                        hover_active = true;
                        desktop_active = true;
                        lbutton_down = unsafe {
                            (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16) & 0x8000 != 0
                        };
                        let ux = (pt.x - left) as f32 / width as f32;
                        let uy = (pt.y - top) as f32 / height as f32;
                        self.cursor_norm = [ux.clamp(0.0, 1.0), uy.clamp(0.0, 1.0)];
                        target_m = [
                            (ux * 2.0 - 1.0).clamp(-1.0, 1.0),
                            (-(uy * 2.0 - 1.0)).clamp(-1.0, 1.0),
                        ];
                        cursor_scene = screen_to_scene_topdown(
                            pt,
                            self.monitor_bounds,
                            self.ortho,
                            self.fit_mode,
                        );
                    }
                }
            }
        }
        if !hover_active {
            self.cursor_norm = [0.5, 0.5];
            self.cursor_scene = [-9999.0, -9999.0];
        } else {
            self.cursor_scene = cursor_scene.map(|(x, y)| [x, y]).unwrap_or([-9999.0, -9999.0]);
        }
        let k = (1.0 - (-dt * 8.0).exp()).clamp(0.05, 1.0);
        self.mouse_smooth[0] += (target_m[0] - self.mouse_smooth[0]) * k;
        self.mouse_smooth[1] += (target_m[1] - self.mouse_smooth[1]) * k;

        if !self.paused {
            let plucked = self.physics.step(
                self.elapsed_secs,
                dt,
                cursor_scene,
                lbutton_down,
                desktop_active,
                hover_active,
                self.audio_reactive,
            );
            if plucked.len > 0 {
                if let Some(a) = &mut self.audio {
                    for &band_idx in plucked.as_slice() {
                        a.trigger_pluck(band_idx);
                    }
                }
            }
            if let Some(ps) = &mut self.particles {
                ps.step(dt, cursor_scene, lbutton_down, desktop_active, self.physics.bass);
            }
        }

        let moved = (self.mouse_smooth[0] - self.last_drawn_mouse[0]).abs() > 0.0015
            || (self.mouse_smooth[1] - self.last_drawn_mouse[1]).abs() > 0.0015;
        if !self.force_one_frame && !self.has_animated && !moved {
            return TickOutcome::Idle;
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
                self.cached_rtv = rtv;
            }
            let Some(rtv) = self.cached_rtv.as_ref() else {
                return TickOutcome::Skipped;
            };

            draw_layers(
                &self.context,
                &self.assets,
                &self.custom_shaders,
                &mut self.layers,
                DrawFrame {
                    rtv,
                    target_w: self.target_w,
                    target_h: self.target_h,
                    ortho: self.ortho,
                    clear_color: self.clear_color,
                    fit_mode: self.fit_mode,
                    mouse_offset: self.mouse_smooth,
                    cursor_norm: self.cursor_norm,
                    cursor_scene: self.cursor_scene,
                    time: self.elapsed_secs,
                    dt,
                    sway_amp: 1.0,
                    physics: &self.physics,
                    particles: self.particles.as_ref(),
                },
            );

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
                    return TickOutcome::DeviceLost(self.device_removed_reason_or(hr.0));
                }
                return TickOutcome::Skipped;
            }

            self.last_drawn_mouse = self.mouse_smooth;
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

#[cfg(test)]
mod tests {
    use super::super::pkg_preview::{render_pkg_thumbnail, render_pkg_to_jpeg};
    use super::*;

    #[test]
    fn renders_env_pkg_thumbnail_and_checks_vram_scaling() {
        let Ok(raw_path) = std::env::var("BLOOM_TEST_PKG") else {
            return;
        };
        let p = Path::new(&raw_path);
        if !p.is_file() {
            return;
        }
        let out = std::env::temp_dir().join("bloom_pkg_d3d11_test.jpg");
        render_pkg_thumbnail(p, &out).expect("render pkg thumbnail on D3D11");
        let meta = std::fs::metadata(&out).expect("preview file");
        assert!(meta.len() > 2000, "unexpectedly small preview: {}", meta.len());
        let _ = std::fs::remove_file(&out);
        if let Ok(dbg_out) = std::env::var("BLOOM_DEBUG_PKG_OUT") {
            render_pkg_to_jpeg(p, Path::new(&dbg_out), 1920, 1080)
                .expect("render 1080p debug pkg");
        }

        let device = create_d3d11_device().expect("d3d11");
        let s720 = load_scene_gpu_layers(&device, p, 1280, 720).unwrap();
        let s1080 = load_scene_gpu_layers(&device, p, 1920, 1080).unwrap();
        let s2560 = load_scene_gpu_layers(&device, p, 2560, 1600).unwrap();
        let mut s4k = load_scene_gpu_layers(&device, p, 3840, 2160).unwrap();
        let skinned_count = s4k.layers.iter().filter(|l| l.bone_rig.is_some()).count();
        eprintln!(
            "PKG_VRAM_MB: layers={} skinned={} 720p={:.1} 1080p={:.1} 2560x1600={:.1} 4K={:.1}",
            s4k.layer_count,
            skinned_count,
            s720.vram_bytes as f64 / 1048576.0,
            s1080.vram_bytes as f64 / 1048576.0,
            s2560.vram_bytes as f64 / 1048576.0,
            s4k.vram_bytes as f64 / 1048576.0
        );
        assert!(skinned_count >= 20, "expected rigged puppet cloth/hair layers, got {skinned_count}");
        // Step all rigs with breeze + mouse brush to verify finite motion and pinned roots.
        for step in 0..30 {
            let t = step as f32 * 0.016;
            for l in &mut s4k.layers {
                if let Some(rig) = l.bone_rig.as_mut() {
                    let cb = rig.step(t, 0.016, l.origin, l.scale, s4k.ortho[1], [1500.0, 1400.0], [0.85, 0.0], 0.3);
                    assert!(cb.mats[0][0][0].is_finite() && cb.mats[0][3][0].is_finite());
                }
            }
        }
        assert!(s720.vram_bytes < s1080.vram_bytes);
        assert!(s1080.vram_bytes < s2560.vram_bytes);
        assert!(s2560.vram_bytes < s4k.vram_bytes);
        assert!(s4k.moon.is_some());
    }

    #[test]
    fn pkg_physics_supports_drag_spin_eclipse_and_string_pluck() {
        let moon = PkgMoonSpec {
            center_x: 1697.0,
            center_y: 1215.0,
            radius: 314.0,
        };
        let mut phys = PkgPhysics::new(Some(moon));
        let (r0, t0) = (1450.0f32, 0.513f32);
        let tilt = t0 + 0.0046 * 0.62f32.sin();
        let (s, c) = tilt.sin_cos();
        let r0_eff = r0 * (1.0 + 0.0084 + 0.003);
        let sx = moon.center_x + c * r0_eff;
        let sy = moon.center_y + s * r0_eff;
        let _ = phys.step(0.48, 0.016, Some((sx - c * 80.0, sy - s * 80.0)), false, true, true, false);
        let p = phys.step(0.50, 0.016, Some((sx + c * 80.0, sy + s * 80.0)), false, true, true, false);
        assert!(p.len > 0, "expected exact 3D-ellipse orbital string pluck on sweep");

        phys.step(1.0, 0.016, Some((1697.0, 1215.0)), true, true, true, false);
        phys.step(1.05, 0.016, Some((1697.0, 1215.0)), false, true, true, false);
        phys.step(1.18, 0.016, Some((1697.0, 1215.0)), true, true, true, false);
        phys.step(1.23, 0.016, Some((1697.0, 1215.0)), false, true, true, false);
        phys.step(1.65, 0.016, None, false, true, false, false);
        let gather = phys.color4("stm_gather", false);
        assert!(gather[1] > 0.1);
        assert!(phys.eclipse_active);

        let lon0 = phys.longitude;
        phys.step(3.0, 0.016, Some((1697.0, 1215.0)), true, true, true, false);
        phys.step(3.016, 0.016, Some((1850.0, 1260.0)), true, true, true, false);
        assert_ne!(phys.longitude, lon0);
        assert!(phys.pitch.abs() > 0.01);
    }
}
