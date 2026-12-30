use crate::config::{AccentMode, ClockConfig, ClockStyle, ColonMode, ShaderParams};
use crate::platform::windows_backend::player::{
    create_d3d11_device, create_host_window, is_dxgi_device_lost_hr, OwnedHwnd,
};
use crate::platform::windows_backend::shader::{
    build_font_atlas, compile_hlsl, create_constant_buffer, local_clock_vec4, upload_shader_cb,
    FontAtlas, ShaderConstants, DEFAULT_FONT_ADV, HLSL_CLOCK_POST, HLSL_COMMON, VS_SRC,
};
use crate::platform::windows_backend::{attach_to_desktop, DesktopHost};
use crate::platform::{MonitorInfo, TickOutcome};
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11Texture2D, ID3D11VertexShader, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGISwapChain1, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT_DO_NOT_WAIT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOP, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

struct AlphaDComp {
    _device: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

fn overlay_ps_source() -> String {
    let clock_fn = HLSL_CLOCK_POST.replace(
        "float4 ps_main(VSOut inp) : SV_Target {\n    float4 bg = bloom_bg_main(inp);\n    return apply_sdf_clock(bg, inp.uv);\n}",
        r#"float4 ps_main(VSOut inp) : SV_Target {
    // Fast aspect-aware bounding-box early-out skips ~88-96% of pixels outside the clock & halo.
    if (u_clock_opt.x < 0.5 || u_clock_pos.w <= 0.001) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    float sz = max(u_clock_pos.z, 0.35);
    float aspect = u_res.x / max(u_res.y, 1.0);
    int face = (int)floor(u_clock_style.z + 0.5);
    bool show_sec = u_clock_opt.z > 0.5;
    float gap_scale = clamp(u_clock_tune.y, 0.7, 1.5);
    float2 d = abs(inp.uv - u_clock_pos.xy);
    float max_dy = (face == 3) ? (0.34 * sz) : (0.14 * sz + 0.06);
    float max_dx = (face == 3)
        ? (0.34 * sz / max(aspect, 0.5))
        : (((show_sec ? 0.36 : 0.25) * sz * (0.78 + 0.32 * gap_scale) + 0.08) / max(aspect * 0.58, 0.6));
    if (d.x > max_dx || d.y > max_dy) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    // Evaluate over black and white backgrounds so alpha + premultiplied glow extract identically
    // across all 5 Clock Studio faces (Quartz, Tube, Matrix 5x7, Analog, System Font).
    float3 c0 = apply_sdf_clock(float4(0.0, 0.0, 0.0, 0.0), inp.uv).rgb;
    float3 c1 = apply_sdf_clock(float4(1.0, 1.0, 1.0, 1.0), inp.uv).rgb;
    float3 diff = saturate(c1 - c0);
    float alpha = saturate(1.0 - max(diff.r, max(diff.g, diff.b)));
    float glow_a = max(c0.r, max(c0.g, c0.b));
    alpha = max(alpha, glow_a);
    return float4(saturate(c0), alpha);
}"#,
    );
    format!("{HLSL_COMMON}\n{clock_fn}")
}

fn create_alpha_dcomp_swapchain(
    device: &ID3D11Device,
    hwnd: windows::Win32::Foundation::HWND,
    width: u32,
    height: u32,
) -> Result<(IDXGISwapChain1, AlphaDComp)> {
    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter = unsafe { dxgi_device.GetAdapter()? };
    let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory2 = unsafe { adapter.GetParent()? };

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width.max(1),
        Height: height.max(1),
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        ..Default::default()
    };

    let swap_chain = unsafe { factory.CreateSwapChainForComposition(device, &desc, None)? };
    let dcomp_dev: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device)? };
    let target = unsafe { dcomp_dev.CreateTargetForHwnd(hwnd, true)? };
    let visual = unsafe { dcomp_dev.CreateVisual()? };
    unsafe {
        visual.SetContent(&swap_chain)?;
        target.SetRoot(&visual)?;
        dcomp_dev.Commit()?;
    }
    Ok((
        swap_chain,
        AlphaDComp {
            _device: dcomp_dev,
            _target: target,
            _visual: visual,
        },
    ))
}

/// Transparent DirectComposition GPU Clock overlay for non-Shader wallpapers
/// (Static, Live Video, Native Packages, and optional HTML Pages).
/// Completely destroyed when Clock Studio is disabled (`0` VRAM, `0` CPU).
pub struct ClockOverlayPlayer {
    monitor_bounds: (i32, i32, i32, i32),
    target_w: u32,
    target_h: u32,
    d3d_device: ID3D11Device,
    context: ID3D11DeviceContext,
    _vs: ID3D11VertexShader,
    _ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    swap_chain: IDXGISwapChain1,
    cached_rtv: Option<ID3D11RenderTargetView>,
    _dcomp: AlphaDComp,
    hwnd: OwnedHwnd,
    accent: AccentMode,
    clock: ClockConfig,
    font_atlas: Option<FontAtlas>,
    atlas_dirty: bool,
    paused: bool,
    force_one_frame: bool,
    last_render_at: Instant,
    last_sec: u32,
}

impl ClockOverlayPlayer {
    pub fn new(
        host: DesktopHost,
        monitor: &MonitorInfo,
        accent: AccentMode,
        clock: &ClockConfig,
    ) -> Result<Self> {
        let hwnd = OwnedHwnd(create_host_window(monitor)?);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd.raw(), GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(
                hwnd.raw(),
                GWL_EXSTYLE,
                (ex | WS_EX_LAYERED.0
                    | WS_EX_TRANSPARENT.0
                    | WS_EX_NOACTIVATE.0
                    | WS_EX_TOOLWINDOW.0) as isize,
            );
        }
        attach_to_desktop(hwnd.raw(), host, monitor)?;

        let target_w = monitor.width.max(1) as u32;
        let target_h = monitor.height.max(1) as u32;
        let d3d_device = create_d3d11_device()?;
        let context = unsafe { d3d_device.GetImmediateContext()? };
        let vs_blob = compile_hlsl(VS_SRC, "vs_main", "vs_5_0")?;
        let ps_src = overlay_ps_source();
        let ps_blob = compile_hlsl(&ps_src, "ps_main", "ps_5_0")?;

        let (vs, ps) = unsafe {
            let vs_s = std::slice::from_raw_parts(
                vs_blob.GetBufferPointer() as *const u8,
                vs_blob.GetBufferSize(),
            );
            let ps_s = std::slice::from_raw_parts(
                ps_blob.GetBufferPointer() as *const u8,
                ps_blob.GetBufferSize(),
            );
            let mut vs: Option<ID3D11VertexShader> = None;
            let mut ps: Option<ID3D11PixelShader> = None;
            d3d_device.CreateVertexShader(vs_s, None, Some(&mut vs))?;
            d3d_device.CreatePixelShader(ps_s, None, Some(&mut ps))?;
            (vs.context("Clock overlay VS None")?, ps.context("Clock overlay PS None")?)
        };

        let clean_clock = clock.clone().clamped();
        let font_atlas = if clean_clock.style == ClockStyle::Font {
            build_font_atlas(&d3d_device, &clean_clock.font_family, clean_clock.font_weight).ok()
        } else {
            None
        };
        let adv = font_atlas.as_ref().map(|a| a.adv).unwrap_or(DEFAULT_FONT_ADV);
        let init_cb = ShaderConstants::from_state(
            [target_w as f32, target_h as f32],
            0.0,
            ShaderParams::default(),
            accent,
            local_clock_vec4(),
            &clean_clock,
            adv,
            [-1.0; 4],
            [0.0; 4],
        );
        let cb = create_constant_buffer(&d3d_device, &init_cb)?;
        let (swap_chain, dcomp) =
            create_alpha_dcomp_swapchain(&d3d_device, hwnd.raw(), target_w, target_h)?;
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
            context.PSSetShader(&ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
        }

        Ok(Self {
            monitor_bounds: (monitor.left, monitor.top, monitor.width, monitor.height),
            target_w,
            target_h,
            d3d_device,
            context,
            _vs: vs,
            _ps: ps,
            cb,
            swap_chain,
            cached_rtv: None,
            _dcomp: dcomp,
            hwnd,
            accent,
            clock: clean_clock,
            font_atlas,
            atlas_dirty: true,
            paused: false,
            force_one_frame: true,
            last_render_at: Instant::now() - Duration::from_secs(10),
            last_sec: 999,
        })
    }

    pub fn monitor_bounds(&self) -> (i32, i32, i32, i32) {
        self.monitor_bounds
    }

    pub fn raise_to_top(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd.raw(),
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn set_state(&mut self, accent: AccentMode, clock: &ClockConfig) {
        let clean = clock.clone().clamped();
        if self.accent != accent || self.clock != clean {
            let need_atlas = clean.style == ClockStyle::Font
                && self
                    .font_atlas
                    .as_ref()
                    .map(|a| a.key.0 != clean.font_family || a.key.1 != clean.font_weight)
                    .unwrap_or(true);
            if need_atlas {
                self.font_atlas =
                    build_font_atlas(&self.d3d_device, &clean.font_family, clean.font_weight).ok();
                self.atlas_dirty = true;
            } else if clean.style != ClockStyle::Font && self.font_atlas.is_some() {
                self.font_atlas = None;
                self.atlas_dirty = true;
            }
            self.accent = accent;
            self.clock = clean;
            self.force_one_frame = true;
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn tick_frame(&mut self) -> TickOutcome {
        if self.paused && !self.force_one_frame {
            return TickOutcome::Idle;
        }
        let clock_vec = local_clock_vec4();
        let cur_sec = (clock_vec[0] as u32) * 3600 + (clock_vec[1] as u32) * 60 + (clock_vec[2] as u32);
        let smooth_analog = self.clock.style == ClockStyle::Analog && self.clock.smooth_sweep;
        let pulse_colon = self.clock.colon_mode == ColonMode::Pulse && self.clock.blink_colon;
        let needs_subsecond = smooth_analog || pulse_colon;

        if !self.force_one_frame {
            if needs_subsecond {
                let min_gap = if smooth_analog {
                    Duration::from_millis(33)
                } else {
                    Duration::from_millis(83)
                };
                if self.last_render_at.elapsed() < min_gap {
                    return TickOutcome::Idle;
                }
            } else if cur_sec == self.last_sec {
                return TickOutcome::Idle;
            }
        }

        unsafe {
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

            let adv = self
                .font_atlas
                .as_ref()
                .map(|a| a.adv)
                .unwrap_or(DEFAULT_FONT_ADV);
            let constants = ShaderConstants::from_state(
                [self.target_w as f32, self.target_h as f32],
                0.0,
                ShaderParams::default(),
                self.accent,
                clock_vec,
                &self.clock,
                adv,
                [-1.0; 4],
                [0.0; 4],
            );
            upload_shader_cb(&self.context, &self.cb, &constants);

            self.context
                .ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.context
                .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            if self.atlas_dirty {
                if let Some(atlas) = &self.font_atlas {
                    self.context
                        .PSSetShaderResources(0, Some(&[Some(atlas.srv.clone())]));
                    self.context
                        .PSSetSamplers(0, Some(&[Some(atlas.sampler.clone())]));
                } else {
                    self.context.PSSetShaderResources(0, Some(&[None]));
                }
                self.atlas_dirty = false;
            }
            self.context.Draw(3, 0);

            let hr = self.swap_chain.Present(0, DXGI_PRESENT_DO_NOT_WAIT);
            if hr.is_err() && hr != DXGI_ERROR_WAS_STILL_DRAWING {
                self.cached_rtv = None;
                if is_dxgi_device_lost_hr(hr.0) {
                    return TickOutcome::DeviceLost(hr.0);
                }
                return TickOutcome::Skipped;
            }
            self.last_render_at = Instant::now();
            self.last_sec = cur_sec;
            self.force_one_frame = false;
            TickOutcome::Presented
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_clock_overlay_shader_compiles_cleanly() {
        let src = overlay_ps_source();
        assert!(src.contains("float3 c0 = apply_sdf_clock"));
        let res = compile_hlsl(&src, "ps_main", "ps_5_0");
        assert!(res.is_ok(), "Clock overlay HLSL failed: {:?}", res.err());
    }
}
