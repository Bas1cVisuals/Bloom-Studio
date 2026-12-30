//! Offscreen D3D11 thumbnail / debug frame renderer for native `.pkg` archives.
//! Zero temp extraction, zero Chromium / WebView2.

use super::pkg_physics::PkgPhysics;
use super::pkg_player::{create_pipeline, draw_layers, load_scene_gpu_layers, DrawFrame, LoadedPkgScene};
use super::player::create_d3d11_device;
use crate::config::FitMode;
use anyhow::{Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageBuffer, Rgb};
use std::path::Path;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11RenderTargetView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

/// Renders a crisp 480x270 JPEG preview directly from a `.pkg` archive on D3D11.
pub fn render_pkg_thumbnail(pkg_path: &Path, out_path: &Path) -> Result<()> {
    render_pkg_to_jpeg(pkg_path, out_path, 480, 270)
}

pub(super) fn render_pkg_to_jpeg(
    pkg_path: &Path,
    out_path: &Path,
    width: u32,
    height: u32,
) -> Result<()> {
    let device = create_d3d11_device()?;
    let context = unsafe { device.GetImmediateContext()? };
    let assets = create_pipeline(&device)?;
    let LoadedPkgScene {
        mut layers,
        custom_shaders,
        mut particles,
        ortho,
        clear_color,
        moon,
        ..
    } = load_scene_gpu_layers(&device, pkg_path, width, height)?;
    let preview_phys = PkgPhysics::new(moon);

    let rt_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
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

        let live_sway = if width >= 1920 {
            for step in 0..45 {
                let t = step as f32 * 0.032;
                for l in &mut layers {
                    if let Some(rig) = l.bone_rig.as_mut() {
                        rig.step(t, 0.032, l.origin, l.scale, ortho[1], [1450.0, 1500.0], [0.85, 0.0], 0.45);
                    }
                }
            }
            1.0
        } else {
            0.0
        };
        if let Some(ps) = particles.as_mut() {
            for _ in 0..12 {
                ps.step(1.0 / 30.0, None, false, false, 0.0);
            }
            if width >= 1920 && ps.has_trail() && std::env::var("BLOOM_DEBUG_BURST").is_ok() {
                ps.spawn_burst(ortho[0] * 0.5, ortho[1] * 0.5, 10);
                for _ in 0..3 {
                    ps.step(1.0 / 30.0, None, false, false, 0.0);
                }
            }
        }
        draw_layers(
            &context,
            &assets,
            &custom_shaders,
            &mut layers,
            DrawFrame {
                rtv: &rtv,
                target_w: width,
                target_h: height,
                ortho,
                clear_color,
                fit_mode: FitMode::Fill,
                mouse_offset: [0.0, 0.0],
                cursor_norm: [0.5, 0.5],
                cursor_scene: if live_sway > 0.0 { [1450.0, 1500.0] } else { [-9999.0, -9999.0] },
                time: 1.5,
                dt: 0.016,
                sway_amp: live_sway,
                physics: &preview_phys,
                particles: particles.as_ref(),
            },
        );
        context.CopyResource(&staging, &rt_tex);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let mut rgb = vec![0u8; (width * height * 3) as usize];
        let src_ptr = mapped.pData as *const u8;
        let pitch = mapped.RowPitch as usize;
        for y in 0..height as usize {
            let row = std::slice::from_raw_parts(src_ptr.add(y * pitch), (width * 4) as usize);
            let dst_row = &mut rgb[y * (width as usize * 3)..(y + 1) * (width as usize * 3)];
            for x in 0..width as usize {
                let s = x * 4;
                let d = x * 3;
                dst_row[d] = row[s + 2];
                dst_row[d + 1] = row[s + 1];
                dst_row[d + 2] = row[s];
            }
        }
        context.Unmap(&staging, 0);

        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_raw(width, height, rgb).context("ImageBuffer creation failed")?;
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
