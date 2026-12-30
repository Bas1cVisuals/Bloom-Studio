use crate::config::FitMode;
use crate::pkg_engine::{
    compute_native_tex_scale, decode_tex_mip0, parse_mdl_rest_mesh, parse_scene_spec, PkgArchive,
    PkgBlend, PkgShaderKind, PkgVertex, TexFormat,
};
use crate::pkg_shader::{transpile_we_frag_to_hlsl, transpile_we_vert_to_hlsl};
use crate::platform::windows_backend::pkg_audio::PkgAudioPlayer;
use crate::platform::windows_backend::player::{
    consume_waitable_slot, create_d3d11_device, create_host_window, create_swap_chain,
    is_dxgi_device_lost_hr, DCompState, OwnedHwnd,
};
use crate::platform::windows_backend::{attach_to_desktop, DesktopHost, OwnedHandle};
use crate::platform::{MonitorInfo, TickOutcome};
use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageBuffer, Rgb};
use std::collections::HashMap;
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
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_READ,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC2_UNORM,
    DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_UINT,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGISwapChain1, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT, DXGI_PRESENT_DO_NOT_WAIT,
};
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
    // Zero-CPU GPU skeletal/cloth/hair breeze sway; root vertices (sway == 0) stay pinned at 0 px.
    float phase = u_origin.x * 0.0023 + u_origin.y * 0.0017 + inp.pos.x * 0.003 + inp.pos.y * 0.002;
    float gust = sin(u_time * 1.15 + phase) * 0.65 + sin(u_time * 2.1 + phase * 1.7) * 0.35;
    float drift_y = cos(u_time * 0.85 + phase * 1.3) * 0.45;
    float2 sway_vec = float2(gust * 9.0 + u_offset.x * 0.035, drift_y * 4.0 + u_offset.y * 0.02) * inp.sway * u_sway_amp;
    float2 world = u_origin + inp.pos * u_scale + u_offset + sway_vec;
    float2 norm = world / max(u_ortho, 1.0); // 0..1, Y up
    float2 p = norm * 2.0 - 1.0;

    float src_ar = u_ortho.x / max(u_ortho.y, 1.0);
    float dst_ar = u_target.x / max(u_target.y, 1.0);
    if (u_fit_mode < 0.5) {
        // Fill (cover)
        if (dst_ar > src_ar) p.y *= dst_ar / src_ar;
        else p.x *= src_ar / dst_ar;
    } else if (u_fit_mode < 1.5) {
        // Fit (contain)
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

struct CustomShaderPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
}

struct GpuLayer {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    index_count: u32,
    srvs: [Option<ID3D11ShaderResourceView>; 4],
    custom_shader: Option<String>,
    origin: [f32; 2],
    scale: [f32; 2],
    parallax: [f32; 2],
    alpha: f32,
    blend: PkgBlend,
}

struct PipelineAssets {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    cb: ID3D11Buffer,
    custom_cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    sampler_wrap: ID3D11SamplerState,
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

fn create_pipeline(device: &ID3D11Device) -> Result<PipelineAssets> {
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
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut cb: Option<ID3D11Buffer> = None;
        device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;

        let custom_cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<PkgConstants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut custom_cb: Option<ID3D11Buffer> = None;
        device.CreateBuffer(&custom_cb_desc, None, Some(&mut custom_cb))?;

        let samp_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler: Option<ID3D11SamplerState> = None;
        device.CreateSamplerState(&samp_desc, Some(&mut sampler))?;

        let wrap_desc = D3D11_SAMPLER_DESC {
            AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
            ..samp_desc
        };
        let mut sampler_wrap: Option<ID3D11SamplerState> = None;
        device.CreateSamplerState(&wrap_desc, Some(&mut sampler_wrap))?;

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
            sampler: sampler.context("Sampler None")?,
            sampler_wrap: sampler_wrap.context("SamplerWrap None")?,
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
) -> Result<(ID3D11ShaderResourceView, u64)> {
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
            (
                DXGI_FORMAT_BC2_UNORM,
                bw * 16,
                (bw as u64) * (bh as u64) * 16,
            )
        }
        TexFormat::Bc3 => {
            let bw = decoded.width.div_ceil(4).max(1);
            let bh = decoded.height.div_ceil(4).max(1);
            (
                DXGI_FORMAT_BC3_UNORM,
                bw * 16,
                (bw as u64) * (bh as u64) * 16,
            )
        }
    };

    let desc = D3D11_TEXTURE2D_DESC {
        Width: decoded.width,
        Height: decoded.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: dxgi_fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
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
    // `decoded.bytes` drops immediately here — zero CPU texture copy kept in RAM!
    Ok((srv.context("CreateSRV returned None")?, gpu_bytes))
}

fn create_mesh_buffers(
    device: &ID3D11Device,
    vertices: &[PkgVertex],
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
) -> Result<CustomShaderPipeline> {
    let vsrc = String::from_utf8_lossy(&archive.read_entry(vert_entry)?).into_owned();
    let fsrc = String::from_utf8_lossy(&archive.read_entry(frag_entry)?).into_owned();
    let vhlsl = transpile_we_vert_to_hlsl(&vsrc);
    let fhlsl = transpile_we_frag_to_hlsl(&fsrc);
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
        ];
        let mut input_layout: Option<ID3D11InputLayout> = None;
        device.CreateInputLayout(&layout_desc, vs_slice, Some(&mut input_layout))?;
        Ok(CustomShaderPipeline {
            vs: vs.context("Custom VS None")?,
            ps: ps.context("Custom PS None")?,
            input_layout: input_layout.context("Custom InputLayout None")?,
        })
    }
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

fn compute_custom_color4(shader_name: &str, time: f32) -> [f32; 4] {
    match shader_name {
        "stm_moon" => [
            (time * 0.015).fract(),
            0.5,
            0.55 + 0.03 * (time * 0.1).cos(),
            0.814,
        ],
        "stm_dust" => [(time / 302.0).fract(), 0.704, 0.28, 1.0],
        "stm_inner" => [(time / 48.0).fract(), (time / 39.0).fract(), 0.69, 1.0],
        "stm_orbit" => [(time / 176.0).fract(), (time / 27.2).fract(), 0.65, 1.0],
        "stm_touch" => [0.58, 0.58, (0.5 - time * 0.015).rem_euclid(1.0), 1.0],
        _ => [(time * 0.02).fract(), 0.5, 0.65, 1.0],
    }
}

fn upload_texture_cached(
    device: &ID3D11Device,
    archive: &mut PkgArchive,
    tex_cache: &mut HashMap<String, ID3D11ShaderResourceView>,
    total_vram: &mut u64,
    tex_entry: &str,
    display_scale: f32,
) -> Result<ID3D11ShaderResourceView> {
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
    let (new_srv, bytes) = upload_texture(device, archive, tex_entry, tex_scale)?;
    *total_vram += bytes;
    tex_cache.insert(key, new_srv.clone());
    Ok(new_srv)
}

struct LoadedPkgScene {
    layers: Vec<GpuLayer>,
    custom_shaders: HashMap<String, CustomShaderPipeline>,
    ortho: [f32; 2],
    clear_color: [f32; 3],
    vram_bytes: u64,
    layer_count: usize,
    has_animated: bool,
}

fn load_scene_gpu_layers(
    device: &ID3D11Device,
    pkg_path: &Path,
    target_w: u32,
    target_h: u32,
) -> Result<LoadedPkgScene> {
    let mut archive = PkgArchive::open(pkg_path)?;
    let spec = parse_scene_spec(&mut archive)?;
    let scale = compute_native_tex_scale(spec.ortho_w, spec.ortho_h, target_w, target_h);

    let mut tex_cache: HashMap<String, ID3D11ShaderResourceView> = HashMap::new();
    let mut custom_shaders: HashMap<String, CustomShaderPipeline> = HashMap::new();
    let mut total_vram = 0u64;
    let mut layers = Vec::with_capacity(spec.layers.len());
    let mut has_animated = false;

    for layer in &spec.layers {
        let mut custom_shader_key: Option<String> = None;
        if let PkgShaderKind::Custom {
            name,
            vert_entry,
            frag_entry,
        } = &layer.shader_kind
        {
            if !custom_shaders.contains_key(name) {
                match compile_custom_shader(device, &mut archive, vert_entry, frag_entry) {
                    Ok(pipe) => {
                        custom_shaders.insert(name.clone(), pipe);
                    }
                    Err(_) => continue,
                }
            }
            custom_shader_key = Some(name.clone());
            has_animated = true;
        }

        let mut srvs: [Option<ID3D11ShaderResourceView>; 4] = [None, None, None, None];
        let mut first_ok = false;
        if custom_shader_key.is_some() {
            for (slot, tex_path) in layer.tex_entries.iter().take(4).enumerate() {
                if let Ok(srv) = upload_texture_cached(
                    device,
                    &mut archive,
                    &mut tex_cache,
                    &mut total_vram,
                    tex_path,
                    scale,
                ) {
                    if slot == 0 {
                        first_ok = true;
                    }
                    srvs[slot] = Some(srv);
                }
            }
        } else if let Ok(srv) = upload_texture_cached(
            device,
            &mut archive,
            &mut tex_cache,
            &mut total_vram,
            &layer.tex_entry,
            scale,
        ) {
            srvs[0] = Some(srv);
            first_ok = true;
        }
        if !first_ok {
            continue;
        }

        let (verts, idxs) = if let Some(mdl) = &layer.mdl_entry {
            match archive.read_entry(mdl).and_then(|b| parse_mdl_rest_mesh(&b)) {
                Ok(m) => {
                    if m.vertices.iter().any(|v| v.sway > 0.01) {
                        has_animated = true;
                    }
                    (m.vertices, m.indices)
                }
                Err(_) => make_quad(layer.width, layer.height),
            }
        } else {
            make_quad(layer.width, layer.height)
        };

        let Ok((vb, ib)) = create_mesh_buffers(device, &verts, &idxs) else {
            continue;
        };

        layers.push(GpuLayer {
            vb,
            ib,
            index_count: idxs.len() as u32,
            srvs,
            custom_shader: custom_shader_key,
            origin: [layer.origin_x, layer.origin_y],
            scale: [layer.scale_x, layer.scale_y],
            parallax: [layer.parallax_x, layer.parallax_y],
            alpha: layer.alpha,
            blend: layer.blend,
        });
    }

    if layers.is_empty() {
        bail!("No renderable layers found inside scene.pkg.");
    }
    Ok(LoadedPkgScene {
        layers,
        custom_shaders,
        ortho: [spec.ortho_w, spec.ortho_h],
        clear_color: spec.clear_color,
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

struct DrawFrame<'a> {
    rtv: &'a ID3D11RenderTargetView,
    target_w: u32,
    target_h: u32,
    ortho: [f32; 2],
    clear_color: [f32; 3],
    fit_mode: FitMode,
    mouse_offset: [f32; 2],
    time: f32,
    sway_amp: f32,
}

fn draw_layers(
    context: &ID3D11DeviceContext,
    assets: &PipelineAssets,
    custom_shaders: &HashMap<String, CustomShaderPipeline>,
    layers: &[GpuLayer],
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
        time,
        sway_amp,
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
    unsafe {
        context.ClearRenderTargetView(
            rtv,
            &[clear_color[0], clear_color[1], clear_color[2], 1.0],
        );
        context.RSSetViewports(Some(&[vp]));
        context.RSSetState(&assets.rasterizer);
        context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        let stride = std::mem::size_of::<PkgVertex>() as u32;
        let vb_off = 0u32;
        for layer in layers {
            let offset = [
                mouse_offset[0] * layer.parallax[0] * ortho[0] * 0.025,
                mouse_offset[1] * layer.parallax[1] * ortho[1] * 0.025,
            ];
            let bs = match layer.blend {
                PkgBlend::Opaque => &assets.blend_opaque,
                PkgBlend::Alpha => &assets.blend_alpha,
                PkgBlend::Additive => &assets.blend_add,
            };
            context.OMSetBlendState(bs, None, 0xFFFF_FFFF);
            context.IASetVertexBuffers(
                0,
                1,
                Some(&Some(layer.vb.clone())),
                Some(&stride),
                Some(&vb_off),
            );
            context.IASetIndexBuffer(&layer.ib, DXGI_FORMAT_R32_UINT, 0);

            if let Some(pipe) = layer
                .custom_shader
                .as_deref()
                .and_then(|k| custom_shaders.get(k))
            {
                let sh_name = layer.custom_shader.as_deref().unwrap_or("");
                let ccb = PkgConstants {
                    mvp: compute_custom_mvp(
                        ortho,
                        [target_w as f32, target_h as f32],
                        layer.origin,
                        layer.scale,
                        offset,
                        fit_mode,
                    ),
                    color4: compute_custom_color4(sh_name, time),
                    frame: [0.0; 4],
                    core: [0.0; 4],
                };
                context.UpdateSubresource(
                    &assets.custom_cb,
                    0,
                    None,
                    &ccb as *const _ as *const _,
                    0,
                    0,
                );
                context.IASetInputLayout(&pipe.input_layout);
                context.VSSetShader(&pipe.vs, None);
                context.PSSetShader(&pipe.ps, None);
                context.VSSetConstantBuffers(0, Some(&[Some(assets.custom_cb.clone())]));
                context.PSSetConstantBuffers(0, Some(&[Some(assets.custom_cb.clone())]));
                context.PSSetSamplers(0, Some(&[Some(assets.sampler_wrap.clone())]));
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
                context.UpdateSubresource(&assets.cb, 0, None, &cb as *const _ as *const _, 0, 0);
                context.IASetInputLayout(&assets.input_layout);
                context.VSSetShader(&assets.vs, None);
                context.PSSetShader(&assets.ps, None);
                context.VSSetConstantBuffers(0, Some(&[Some(assets.cb.clone())]));
                context.PSSetConstantBuffers(0, Some(&[Some(assets.cb.clone())]));
                context.PSSetSamplers(0, Some(&[Some(assets.sampler.clone())]));
                context.PSSetShaderResources(0, Some(&[layer.srvs[0].clone()]));
                context.DrawIndexed(layer.index_count, 0, 0);
            }
        }
    }
}

/// Pure-Rust + D3D11 native renderer for Wallpaper Engine `PKGV00xx` scene packages.
/// Zero Chromium / WebView2, zero disk extraction, display-native GPU texture scaling,
/// transpiled WE shaders, GPU cloth/hair sway, and native in-memory `.ogg` audio.
pub struct PkgWallpaperPlayer {
    source_path: PathBuf,
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    assets: PipelineAssets,
    layers: Vec<GpuLayer>,
    custom_shaders: HashMap<String, CustomShaderPipeline>,
    audio: Option<PkgAudioPlayer>,
    ortho: [f32; 2],
    clear_color: [f32; 3],
    vram_bytes: u64,
    layer_count: usize,
    has_animated: bool,
    waitable_handle: Option<OwnedHandle>,
    _dcomp: Option<DCompState>,
    swap_chain: IDXGISwapChain1,
    hwnd: OwnedHwnd,
    frame_slot_ready: bool,
    render_mode: &'static str,
    monitor_bounds: (i32, i32, i32, i32),
    target_w: u32,
    target_h: u32,
    fit_mode: FitMode,
    paused: bool,
    elapsed_secs: f32,
    mouse_smooth: [f32; 2],
    last_drawn_mouse: [f32; 2],
    last_tick: Instant,
    force_one_frame: bool,
}

impl PkgWallpaperPlayer {
    pub fn new(
        host: DesktopHost,
        monitor: &MonitorInfo,
        pkg_path: &Path,
        fit_mode: FitMode,
        eco_cap_1080p: bool,
        muted: bool,
        volume: f32,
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
            ortho,
            clear_color,
            vram_bytes,
            layer_count,
            has_animated,
        } = load_scene_gpu_layers(&d3d_device, pkg_path, tex_cap_w, tex_cap_h)?;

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
            audio,
            ortho,
            clear_color,
            vram_bytes,
            layer_count,
            has_animated,
            waitable_handle,
            _dcomp: dcomp,
            swap_chain,
            hwnd,
            frame_slot_ready: false,
            render_mode,
            monitor_bounds: (monitor.left, monitor.top, monitor.width, monitor.height),
            target_w,
            target_h,
            fit_mode,
            paused: false,
            elapsed_secs: 0.0,
            mouse_smooth: [0.0, 0.0],
            last_drawn_mouse: [99.0, 99.0],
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

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    pub fn track_count(&self) -> usize {
        self.audio.as_ref().map(|a| a.track_count()).unwrap_or(0)
    }

    pub fn set_audio(&mut self, muted: bool, volume: f32) {
        if let Some(a) = &mut self.audio {
            a.set_audio(muted, volume);
        }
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

        // Smooth mouse parallax target in [-1, 1]; skips GPU redraw completely when idle on static pkgs!
        let mut target_m = [0.0f32, 0.0f32];
        let mut pt = POINT::default();
        if !self.paused && unsafe { GetCursorPos(&mut pt) }.is_ok() {
            let (left, top, width, height) = self.monitor_bounds;
            if width > 0
                && height > 0
                && pt.x >= left
                && pt.x < left + width
                && pt.y >= top
                && pt.y < top + height
            {
                let nx = ((pt.x - left) as f32 / width as f32) * 2.0 - 1.0;
                let ny = -(((pt.y - top) as f32 / height as f32) * 2.0 - 1.0);
                target_m = [nx.clamp(-1.0, 1.0), ny.clamp(-1.0, 1.0)];
            }
        }
        let k = (1.0 - (-dt * 8.0).exp()).clamp(0.05, 1.0);
        self.mouse_smooth[0] += (target_m[0] - self.mouse_smooth[0]) * k;
        self.mouse_smooth[1] += (target_m[1] - self.mouse_smooth[1]) * k;

        let moved = (self.mouse_smooth[0] - self.last_drawn_mouse[0]).abs() > 0.0015
            || (self.mouse_smooth[1] - self.last_drawn_mouse[1]).abs() > 0.0015;
        if !self.force_one_frame && !self.has_animated && !moved {
            return TickOutcome::Idle;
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

            draw_layers(
                &self.context,
                &self.assets,
                &self.custom_shaders,
                &self.layers,
                DrawFrame {
                    rtv: &rtv,
                    target_w: self.target_w,
                    target_h: self.target_h,
                    ortho: self.ortho,
                    clear_color: self.clear_color,
                    fit_mode: self.fit_mode,
                    mouse_offset: self.mouse_smooth,
                    time: self.elapsed_secs,
                    sway_amp: 1.0,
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

/// Renders a crisp 480x270 JPEG preview directly from a `.pkg` archive on D3D11 (zero temp disk extraction).
pub fn render_pkg_thumbnail(pkg_path: &Path, out_path: &Path) -> Result<()> {
    const W: u32 = 480;
    const H: u32 = 270;

    let device = create_d3d11_device()?;
    let context = unsafe { device.GetImmediateContext()? };
    let assets = create_pipeline(&device)?;
    let LoadedPkgScene {
        layers,
        custom_shaders,
        ortho,
        clear_color,
        ..
    } = load_scene_gpu_layers(&device, pkg_path, W, H)?;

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
        let rt_tex = rt_tex.context("RT tex None")?;
        let mut staging: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
        let staging = staging.context("staging tex None")?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        device.CreateRenderTargetView(&rt_tex, None, Some(&mut rtv))?;
        let rtv = rtv.context("RTV None")?;

        draw_layers(
            &context,
            &assets,
            &custom_shaders,
            &layers,
            DrawFrame {
                rtv: &rtv,
                target_w: W,
                target_h: H,
                ortho,
                clear_color,
                fit_mode: FitMode::Fill,
                mouse_offset: [0.0, 0.0],
                time: 1.5,
                sway_amp: 0.0,
            },
        );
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
            let mut enc = JpegEncoder::new_with_quality(&mut file, 86);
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

        // Verify display-native VRAM calculation at 720p, 1080p, 2.5K, 4K.
        let device = create_d3d11_device().expect("d3d11");
        let s720 = load_scene_gpu_layers(&device, p, 1280, 720).unwrap();
        let s1080 = load_scene_gpu_layers(&device, p, 1920, 1080).unwrap();
        let s2560 = load_scene_gpu_layers(&device, p, 2560, 1600).unwrap();
        let s4k = load_scene_gpu_layers(&device, p, 3840, 2160).unwrap();
        eprintln!(
            "PKG_VRAM_MB: layers={} 720p={:.1} 1080p={:.1} 2560x1600={:.1} 4K={:.1}",
            s4k.layer_count,
            s720.vram_bytes as f64 / 1048576.0,
            s1080.vram_bytes as f64 / 1048576.0,
            s2560.vram_bytes as f64 / 1048576.0,
            s4k.vram_bytes as f64 / 1048576.0
        );
        assert!(s720.vram_bytes < s1080.vram_bytes);
        assert!(s1080.vram_bytes < s2560.vram_bytes);
        assert!(s2560.vram_bytes < s4k.vram_bytes);
    }
}
