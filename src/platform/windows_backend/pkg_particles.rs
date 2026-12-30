//! Native D3D11 instanced GPU particle & persistent mouse-trail system for `.pkg` scenes.
//! Parses generic `scene.json` particle emitters (flames, embers, ash, smoke, sparks, rope trails)
//! with zero Chromium/WebView2 and zero scene-specific names.

use super::pkg_player::upload_dynamic_bytes;
use crate::config::FitMode;
use crate::pkg_engine::{PkgParticleEmitter, PkgParticleKind};
use anyhow::{bail, Context, Result};
use windows::core::PCSTR;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_SUBRESOURCE_DATA, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32_FLOAT,
};

const MAX_INSTANCES: usize = 1600;
const MAX_SLASHES: usize = 96;

const PARTICLE_HLSL: &str = r#"
cbuffer PartCB : register(b0) {
    float2 u_ortho;
    float2 u_aspect;
};

struct VSIn {
    float2 quad     : TEXCOORD0;
    float4 pos_size : TEXCOORD1;
    float4 color    : TEXCOORD2;
    float2 meta     : TEXCOORD3; // x=rotRad, y=kind (0=ember/spark, 1=flame, 2=ash, 3=smoke, 4=slash)
};

struct VSOut {
    float4 pos  : SV_Position;
    float2 q    : TEXCOORD0;
    float4 col  : TEXCOORD1;
    float  kind : TEXCOORD2;
};

VSOut vs_main(VSIn inp) {
    VSOut o;
    float c = cos(inp.meta.x);
    float s = sin(inp.meta.x);
    float2 scaled = inp.quad * inp.pos_size.zw * 0.5;
    float2 rot = float2(scaled.x * c - scaled.y * s, scaled.x * s + scaled.y * c);
    float2 wp = inp.pos_size.xy + rot;
    float2 ndc = (wp / max(u_ortho, 1.0) * 2.0 - 1.0) * u_aspect;
    o.pos = float4(ndc, 0.0, 1.0);
    o.q = inp.quad;
    o.col = inp.color;
    o.kind = inp.meta.y;
    return o;
}

float4 ps_main(VSOut inp) : SV_Target {
    float2 v = inp.q;
    float d2 = dot(v, v);
    float a = 0.0;
    float3 c = inp.col.rgb;
    if (inp.kind < 0.5) {
        if (d2 > 1.0) discard;
        float core = exp(-d2 * 14.0);
        float halo = exp(-d2 * 3.4) * 0.45;
        a = (core + halo) * inp.col.a;
        c = lerp(c, float3(1.0, 0.96, 0.85), core * 0.72);
    } else if (inp.kind < 1.5) {
        float2 p = float2(v.x * (1.0 + v.y * 0.55), v.y * 0.85);
        float r2 = dot(p, p);
        if (r2 > 1.0) discard;
        float shape = pow(max(0.0, 1.0 - r2), 1.8) * smoothstep(-1.0, -0.15, v.y);
        float inner = exp(-r2 * 6.5);
        a = shape * inp.col.a;
        c = lerp(float3(1.0, 0.25, 0.05), float3(1.0, 0.88, 0.45), saturate(inner * 1.15));
    } else if (inp.kind < 2.5) {
        float edge = 1.0 - smoothstep(0.35, 0.95, abs(v.x) * 0.85 + abs(v.y) * 1.15);
        a = edge * inp.col.a;
    } else if (inp.kind < 3.5) {
        if (d2 > 1.0) discard;
        a = exp(-d2 * 2.8) * (1.0 - d2) * inp.col.a;
    } else {
        float x = v.x;
        float y = v.y - 0.14 * (1.0 - x * x);
        float end_fade = pow(max(0.0, 1.0 - x * x), 0.7);
        float blade = exp(-abs(y) * 26.0 / max(0.2, end_fade));
        float halo = exp(-abs(y) * 7.5) * 0.55;
        a = (blade * 1.2 + halo) * end_fade * inp.col.a;
        c = lerp(float3(1.0, 0.12, 0.08), float3(1.0, 0.96, 0.92), saturate(blade * 1.1));
    }
    if (a <= 0.002) discard;
    return float4(c, saturate(a));
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PartInstance {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    rot: f32,
    kind: f32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct PartCB {
    ortho: [f32; 2],
    aspect: [f32; 2],
}

#[derive(Clone, Copy)]
struct FlameP {
    bx: f32,
    by: f32,
    spread: f32,
    alpha: f32,
    age: f32,
    life: f32,
    ox: f32,
    vx: f32,
    vy: f32,
    w: f32,
    h: f32,
    rot: f32,
}

#[derive(Clone, Copy)]
struct EmberP {
    bx: f32,
    by: f32,
    spread: f32,
    ambient: bool,
    age: f32,
    life: f32,
    ox: f32,
    oy: f32,
    vx: f32,
    vy: f32,
    sz: f32,
    ph: f32,
    alpha: f32,
}

#[derive(Clone, Copy)]
struct AshP {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    sz: f32,
    rot: f32,
    vr: f32,
    a: f32,
}

#[derive(Clone, Copy)]
struct SmokeP {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    sz: f32,
    a: f32,
}

#[derive(Clone, Copy)]
struct SparkP {
    bx: f32,
    by: f32,
    age: f32,
    life: f32,
    ox: f32,
    oy: f32,
    vx: f32,
    vy: f32,
    sz: f32,
    alpha: f32,
}

#[derive(Clone, Copy)]
struct SlashP {
    x: f32,
    y: f32,
    ang: f32,
    len: f32,
    thick: f32,
    age: f32,
    life: f32,
}

struct Rng(u32);
impl Rng {
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x.max(1);
        (x as f32) / (u32::MAX as f32)
    }
}

fn compile(entry: &str, target: &str) -> Result<ID3DBlob> {
    let ec = std::ffi::CString::new(entry)?;
    let tc = std::ffi::CString::new(target)?;
    let mut code: Option<ID3DBlob> = None;
    let mut errs: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            PARTICLE_HLSL.as_ptr() as *const _,
            PARTICLE_HLSL.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(ec.as_ptr() as *const u8),
            PCSTR(tc.as_ptr() as *const u8),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errs),
        )
    };
    if let Err(e) = hr {
        let msg = errs
            .map(|b| unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    b.GetBufferPointer() as *const u8,
                    b.GetBufferSize(),
                ))
                .into_owned()
            })
            .unwrap_or_default();
        bail!("Particle HLSL ({entry}) failed: {e}: {msg}");
    }
    code.context("Particle shader empty")
}

pub(super) struct PkgParticleSystem {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    quad_vb: ID3D11Buffer,
    inst_vb: ID3D11Buffer,
    cb: ID3D11Buffer,
    ortho: [f32; 2],
    rng: Rng,
    flames: Vec<FlameP>,
    embers: Vec<EmberP>,
    ash: Vec<AshP>,
    smoke: Vec<SmokeP>,
    sparks: Vec<SparkP>,
    slashes: Vec<SlashP>,
    has_trail: bool,
    last_cursor: Option<(f32, f32)>,
    prev_down: bool,
    alpha_cpu: Vec<PartInstance>,
    add_cpu: Vec<PartInstance>,
    time: f32,
    bass: f32,
}

impl PkgParticleSystem {
    pub(super) fn new(
        device: &ID3D11Device,
        emitters: &[PkgParticleEmitter],
        ortho: [f32; 2],
    ) -> Result<Self> {
        let ow = ortho[0].max(1.0);
        let oh = ortho[1].max(1.0);
        let mut rng = Rng(0x5A17_C9E3);

        let mut flames = Vec::new();
        let mut embers = Vec::new();
        let mut ash = Vec::new();
        let mut smoke = Vec::new();
        let mut sparks = Vec::new();
        let mut has_trail = false;
        let mut has_ember_emitter = false;
        let mut has_ash_emitter = false;
        let mut has_fog_emitter = false;

        for e in emitters {
            match e.kind {
                PkgParticleKind::Wildfire => {
                    let spread = (340.0 * e.scale_x).clamp(130.0, 440.0);
                    let a = (e.alpha * 0.78).clamp(0.18, 0.42);
                    for _ in 0..16 {
                        flames.push(FlameP {
                            bx: e.origin_x,
                            by: e.origin_y,
                            spread,
                            alpha: a,
                            age: rng.next_f32() * 2.2,
                            life: 1.4 + rng.next_f32() * 1.4,
                            ox: (rng.next_f32() - 0.5) * spread,
                            vx: (rng.next_f32() - 0.5) * 45.0,
                            vy: 110.0 + rng.next_f32() * 140.0,
                            w: (95.0 + rng.next_f32() * 90.0) * e.scale_x.clamp(0.26, 1.3),
                            h: (185.0 + rng.next_f32() * 180.0) * e.scale_y.clamp(0.4, 1.3),
                            rot: (rng.next_f32() - 0.5) * 0.35,
                        });
                    }
                }
                PkgParticleKind::Ember => {
                    has_ember_emitter = true;
                    let spread = (280.0 * e.scale_x.clamp(0.6, 2.0)).clamp(220.0, 560.0);
                    let sz_mul = e.scale_x.clamp(0.65, 1.0) * e.size_mul.clamp(0.6, 1.3);
                    for _ in 0..34 {
                        embers.push(EmberP {
                            bx: e.origin_x,
                            by: e.origin_y.max(0.0),
                            spread,
                            ambient: false,
                            age: rng.next_f32() * 4.5,
                            life: 2.8 + rng.next_f32() * 3.2,
                            ox: (rng.next_f32() - 0.5) * spread,
                            oy: (rng.next_f32() - 0.5) * 140.0,
                            vx: -30.0 + rng.next_f32() * 100.0,
                            vy: 90.0 + rng.next_f32() * 170.0,
                            sz: (12.0 + rng.next_f32() * 18.0) * sz_mul,
                            ph: rng.next_f32() * std::f32::consts::TAU,
                            alpha: 0.92,
                        });
                    }
                }
                PkgParticleKind::Ash => has_ash_emitter = true,
                PkgParticleKind::Fog => has_fog_emitter = true,
                PkgParticleKind::Dust => {
                    for _ in 0..24 {
                        embers.push(EmberP {
                            bx: ow * 0.5,
                            by: 0.0,
                            spread: ow,
                            ambient: true,
                            age: rng.next_f32() * 6.0,
                            life: 5.0 + rng.next_f32() * 4.0,
                            ox: (rng.next_f32() - 0.5) * ow,
                            oy: rng.next_f32() * oh,
                            vx: 14.0 + rng.next_f32() * 30.0,
                            vy: 18.0 + rng.next_f32() * 40.0,
                            sz: 6.0 + rng.next_f32() * 10.0,
                            ph: rng.next_f32() * std::f32::consts::TAU,
                            alpha: 0.28,
                        });
                    }
                }
                PkgParticleKind::Spark => {
                    for _ in 0..16 {
                        sparks.push(SparkP {
                            bx: e.origin_x,
                            by: e.origin_y,
                            age: rng.next_f32() * 1.8,
                            life: 0.9 + rng.next_f32() * 1.1,
                            ox: (rng.next_f32() - 0.5) * 160.0,
                            oy: (rng.next_f32() - 0.5) * 120.0,
                            vx: (rng.next_f32() - 0.5) * 180.0,
                            vy: 60.0 + rng.next_f32() * 190.0,
                            sz: 8.0 + rng.next_f32() * 10.0,
                            alpha: e.alpha.clamp(0.3, 0.9),
                        });
                    }
                }
                PkgParticleKind::SlashTrail => has_trail = true,
            }
        }
        if has_ember_emitter {
            for _ in 0..110 {
                embers.push(EmberP {
                    bx: ow * 0.5,
                    by: 0.0,
                    spread: ow,
                    ambient: true,
                    age: rng.next_f32() * 6.0,
                    life: 4.5 + rng.next_f32() * 4.0,
                    ox: (rng.next_f32() - 0.5) * ow,
                    oy: rng.next_f32() * (oh * 0.85),
                    vx: 25.0 + rng.next_f32() * 85.0,
                    vy: 65.0 + rng.next_f32() * 150.0,
                    sz: 9.0 + rng.next_f32() * 16.0,
                    ph: rng.next_f32() * std::f32::consts::TAU,
                    alpha: 0.92,
                });
            }
        }
        if has_ash_emitter {
            for _ in 0..120 {
                ash.push(AshP {
                    x: rng.next_f32() * ow,
                    y: rng.next_f32() * oh,
                    vx: 18.0 + rng.next_f32() * 55.0,
                    vy: -35.0 - rng.next_f32() * 60.0,
                    sz: 8.0 + rng.next_f32() * 18.0,
                    rot: rng.next_f32() * std::f32::consts::TAU,
                    vr: (rng.next_f32() - 0.5) * 2.2,
                    a: 0.25 + rng.next_f32() * 0.45,
                });
            }
        }
        if has_fog_emitter {
            for _ in 0..24 {
                smoke.push(SmokeP {
                    x: rng.next_f32() * ow,
                    y: oh * 0.55 + (rng.next_f32() - 0.5) * (oh * 0.4),
                    vx: 22.0 + rng.next_f32() * 42.0,
                    vy: 8.0 + rng.next_f32() * 18.0,
                    sz: 520.0 + rng.next_f32() * 520.0,
                    a: 0.045 + rng.next_f32() * 0.05,
                });
            }
        }

        let vs_blob = compile("vs_main", "vs_5_0")?;
        let ps_blob = compile("ps_main", "ps_5_0")?;
        unsafe {
            let vs_bytes = std::slice::from_raw_parts(
                vs_blob.GetBufferPointer() as *const u8,
                vs_blob.GetBufferSize(),
            );
            let ps_bytes = std::slice::from_raw_parts(
                ps_blob.GetBufferPointer() as *const u8,
                ps_blob.GetBufferSize(),
            );
            let mut vs: Option<ID3D11VertexShader> = None;
            let mut ps: Option<ID3D11PixelShader> = None;
            device.CreateVertexShader(vs_bytes, None, Some(&mut vs))?;
            device.CreatePixelShader(ps_bytes, None, Some(&mut ps))?;

            let tc = b"TEXCOORD\0";
            let layout_desc = [
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(tc.as_ptr()),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(tc.as_ptr()),
                    SemanticIndex: 1,
                    Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                    InputSlot: 1,
                    AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                    InstanceDataStepRate: 1,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(tc.as_ptr()),
                    SemanticIndex: 2,
                    Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                    InputSlot: 1,
                    AlignedByteOffset: 16,
                    InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                    InstanceDataStepRate: 1,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(tc.as_ptr()),
                    SemanticIndex: 3,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 1,
                    AlignedByteOffset: 32,
                    InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                    InstanceDataStepRate: 1,
                },
            ];
            let mut layout: Option<ID3D11InputLayout> = None;
            device.CreateInputLayout(&layout_desc, vs_bytes, Some(&mut layout))?;

            let quad: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
            let qd = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of_val(&quad) as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                ..Default::default()
            };
            let qsd = D3D11_SUBRESOURCE_DATA {
                pSysMem: quad.as_ptr() as *const _,
                ..Default::default()
            };
            let mut quad_vb: Option<ID3D11Buffer> = None;
            device.CreateBuffer(&qd, Some(&qsd), Some(&mut quad_vb))?;

            let id = D3D11_BUFFER_DESC {
                ByteWidth: (MAX_INSTANCES * std::mem::size_of::<PartInstance>()) as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut inst_vb: Option<ID3D11Buffer> = None;
            device.CreateBuffer(&id, None, Some(&mut inst_vb))?;

            let cd = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<PartCB>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut cb: Option<ID3D11Buffer> = None;
            device.CreateBuffer(&cd, None, Some(&mut cb))?;

            let mut sys = Self {
                vs: vs.context("Part VS None")?,
                ps: ps.context("Part PS None")?,
                layout: layout.context("Part layout None")?,
                quad_vb: quad_vb.context("Part quad_vb None")?,
                inst_vb: inst_vb.context("Part inst_vb None")?,
                cb: cb.context("Part cb None")?,
                ortho: [ow, oh],
                rng,
                flames,
                embers,
                ash,
                smoke,
                sparks,
                slashes: Vec::with_capacity(MAX_SLASHES),
                has_trail,
                last_cursor: None,
                prev_down: false,
                alpha_cpu: Vec::with_capacity(256),
                add_cpu: Vec::with_capacity(512),
                time: 0.0,
                bass: 0.0,
            };
            // Pre-warm slightly so frame 0 opens alive with fully developed plumes & embers.
            for _ in 0..16 {
                sys.step(1.0 / 30.0, None, false, false, 0.0);
            }
            Ok(sys)
        }
    }

    pub(super) fn has_trail(&self) -> bool {
        self.has_trail
    }

    fn spawn_slash(&mut self, x: f32, y: f32, ang: f32, len: f32, thick: f32) {
        if self.slashes.len() >= MAX_SLASHES {
            self.slashes.remove(0);
        }
        let life = 0.28 + self.rng.next_f32() * 0.16;
        self.slashes.push(SlashP {
            x,
            y,
            ang,
            len,
            thick,
            age: 0.0,
            life,
        });
    }

    pub(super) fn spawn_burst(&mut self, cx: f32, cy: f32, count: usize) {
        for _ in 0..count {
            let x = cx + (self.rng.next_f32() - 0.5) * 160.0;
            let y = cy + (self.rng.next_f32() - 0.5) * 160.0;
            let ang = (self.rng.next_f32() - 0.5) * std::f32::consts::PI;
            let len = 260.0 + self.rng.next_f32() * 240.0;
            let thick = 34.0 + self.rng.next_f32() * 24.0;
            self.spawn_slash(x, y, ang, len, thick);
        }
    }

    /// Advances all particles and persistent cursor slash trails.
    /// `cursor_scene_topdown` uses Bloom Studio's top-down `[0..ortho_w, 0..ortho_h]` pixels.
    pub(super) fn step(
        &mut self,
        dt: f32,
        cursor_scene_topdown: Option<(f32, f32)>,
        lbutton_down: bool,
        desktop_active: bool,
        bass: f32,
    ) {
        let dt = dt.clamp(0.0001, 0.05);
        self.time += dt;
        self.bass = bass.clamp(0.0, 1.0);
        let ow = self.ortho[0];
        let oh = self.ortho[1];

        for f in &mut self.flames {
            f.age += dt;
            if f.age >= f.life {
                f.age = 0.0;
                f.ox = (self.rng.next_f32() - 0.5) * f.spread;
                f.vx = (self.rng.next_f32() - 0.5) * 45.0;
            }
        }
        for e in &mut self.embers {
            e.age += dt;
            if e.age >= e.life {
                e.age = 0.0;
                e.ox = (self.rng.next_f32() - 0.5) * e.spread;
                e.oy = if e.ambient {
                    self.rng.next_f32() * 520.0
                } else {
                    (self.rng.next_f32() - 0.5) * 140.0
                };
            }
        }
        let t = self.time;
        for a in &mut self.ash {
            a.x += (a.vx + (t * 0.9 + a.rot).sin() * 28.0) * dt;
            a.y += a.vy * dt;
            a.rot += a.vr * dt;
            if a.x > ow + 40.0 {
                a.x = -40.0;
            }
            if a.y < -40.0 {
                a.y = oh + 40.0;
            }
        }
        for s in &mut self.smoke {
            s.x += s.vx * dt;
            s.y += (s.vy * 0.25 + (t * 0.4 + s.x * 0.002).sin() * 8.0) * dt;
            if s.y > oh + s.sz * 0.5 {
                s.y = oh * 0.35;
            }
            if s.x > ow + s.sz * 0.6 {
                s.x = -s.sz * 0.6;
            }
        }
        for sp in &mut self.sparks {
            sp.age += dt;
            if sp.age >= sp.life {
                sp.age = 0.0;
                sp.ox = (self.rng.next_f32() - 0.5) * 160.0;
                sp.oy = (self.rng.next_f32() - 0.5) * 120.0;
            }
        }
        let mut i = 0;
        while i < self.slashes.len() {
            self.slashes[i].age += dt;
            if self.slashes[i].age >= self.slashes[i].life {
                self.slashes.swap_remove(i);
            } else {
                i += 1;
            }
        }

        if self.has_trail {
            if let Some((cx_td, cy_td)) = cursor_scene_topdown {
                let sx = cx_td;
                let sy = oh - cy_td;
                if let Some((px, py)) = self.last_cursor {
                    let dx = sx - px;
                    let dy = sy - py;
                    let d = dx.hypot(dy);
                    if d > 22.0 && d < 900.0 {
                        let ang = dy.atan2(dx);
                        let len = 150.0 + (d * 2.4).min(280.0);
                        let thick = 30.0 + (d * 0.25).min(34.0);
                        self.spawn_slash(sx, sy, ang, len, thick);
                    }
                }
                if desktop_active && lbutton_down && !self.prev_down {
                    self.spawn_burst(sx, sy, 6);
                }
                self.last_cursor = Some((sx, sy));
            } else {
                self.last_cursor = None;
            }
        }
        self.prev_down = desktop_active && lbutton_down;

        // Rebuild CPU instance buffers
        self.alpha_cpu.clear();
        for s in &self.smoke {
            self.alpha_cpu.push(PartInstance {
                x: s.x,
                y: s.y,
                w: s.sz,
                h: s.sz * 0.72,
                r: 0.14,
                g: 0.09,
                b: 0.08,
                a: s.a,
                rot: 0.0,
                kind: 3.0,
            });
        }
        for a in &self.ash {
            self.alpha_cpu.push(PartInstance {
                x: a.x,
                y: a.y,
                w: a.sz,
                h: a.sz * 0.65,
                r: 0.12,
                g: 0.09,
                b: 0.08,
                a: a.a,
                rot: a.rot,
                kind: 2.0,
            });
        }

        self.add_cpu.clear();
        for f in &self.flames {
            let u = (f.age / f.life).clamp(0.0, 1.0);
            let fade = (u * std::f32::consts::PI).sin();
            let x = f.bx + f.ox + f.vx * f.age + (t * 3.5 + f.ox).sin() * 18.0;
            let y = f.by + f.vy * f.age;
            let a = f.alpha * fade * (1.0 + self.bass * 0.6);
            if a > 0.002 && self.add_cpu.len() < MAX_INSTANCES {
                self.add_cpu.push(PartInstance {
                    x,
                    y,
                    w: f.w * (1.0 - u * 0.3),
                    h: f.h * (0.85 + u * 0.4),
                    r: 1.0,
                    g: 0.5,
                    b: 0.15,
                    a,
                    rot: f.rot + (t * 4.0 + f.ox).sin() * 0.12,
                    kind: 1.0,
                });
            }
        }
        for e in &self.embers {
            let u = (e.age / e.life).clamp(0.0, 1.0);
            let fade = (u * std::f32::consts::PI).sin() * (0.65 + 0.35 * (t * 9.0 + e.ph).sin());
            let x = e.bx + e.ox + e.vx * e.age + (t * 1.8 + e.ph).sin() * 42.0;
            let y = e.by + e.oy + e.vy * e.age;
            let a = fade * e.alpha;
            if a > 0.002 && self.add_cpu.len() < MAX_INSTANCES {
                let sz = e.sz * (1.0 - u * 0.25);
                self.add_cpu.push(PartInstance {
                    x,
                    y,
                    w: sz,
                    h: sz,
                    r: 1.0,
                    g: 0.48 + 0.22 * (1.0 - u),
                    b: 0.12,
                    a,
                    rot: 0.0,
                    kind: 0.0,
                });
            }
        }
        for sp in &self.sparks {
            let u = (sp.age / sp.life).clamp(0.0, 1.0);
            let a = (1.0 - u) * sp.alpha;
            if a > 0.002 && self.add_cpu.len() < MAX_INSTANCES {
                self.add_cpu.push(PartInstance {
                    x: sp.bx + sp.ox + sp.vx * sp.age,
                    y: sp.by + sp.oy + sp.vy * sp.age,
                    w: sp.sz,
                    h: sp.sz * 1.6,
                    r: 1.0,
                    g: 0.78,
                    b: 0.35,
                    a,
                    rot: -0.3,
                    kind: 0.0,
                });
            }
        }
        for sl in &self.slashes {
            let u = (sl.age / sl.life).clamp(0.0, 1.0);
            let env = if u < 0.15 {
                u / 0.15
            } else {
                1.0 - (u - 0.15) / 0.85
            };
            if env > 0.002 && self.add_cpu.len() < MAX_INSTANCES {
                self.add_cpu.push(PartInstance {
                    x: sl.x,
                    y: sl.y,
                    w: sl.len * (0.75 + u * 0.55),
                    h: sl.thick * (1.0 - u * 0.45),
                    r: 1.0,
                    g: 0.25,
                    b: 0.15,
                    a: env,
                    rot: sl.ang,
                    kind: 4.0,
                });
            }
        }
    }

    fn aspect_for_fit(ortho: [f32; 2], target_w: u32, target_h: u32, fit_mode: FitMode) -> [f32; 2] {
        let src_ar = ortho[0].max(1.0) / ortho[1].max(1.0);
        let dst_ar = (target_w.max(1) as f32) / (target_h.max(1) as f32);
        match fit_mode {
            FitMode::Fill => {
                if dst_ar > src_ar {
                    [1.0, dst_ar / src_ar]
                } else {
                    [src_ar / dst_ar, 1.0]
                }
            }
            FitMode::Fit => {
                if dst_ar > src_ar {
                    [src_ar / dst_ar, 1.0]
                } else {
                    [1.0, dst_ar / src_ar]
                }
            }
            FitMode::Stretch => [1.0, 1.0],
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_batch(
        &self,
        context: &ID3D11DeviceContext,
        rasterizer: &ID3D11RasterizerState,
        blend: &ID3D11BlendState,
        instances: &[PartInstance],
        target_w: u32,
        target_h: u32,
        fit_mode: FitMode,
    ) {
        if instances.is_empty() {
            return;
        }
        let count = instances.len().min(MAX_INSTANCES);
        let cb = PartCB {
            ortho: self.ortho,
            aspect: Self::aspect_for_fit(self.ortho, target_w, target_h, fit_mode),
        };
        upload_dynamic_bytes(
            context,
            &self.cb,
            &cb as *const _ as *const u8,
            std::mem::size_of::<PartCB>(),
        );
        upload_dynamic_bytes(
            context,
            &self.inst_vb,
            instances.as_ptr() as *const u8,
            count * std::mem::size_of::<PartInstance>(),
        );
        let bufs = [Some(self.quad_vb.clone()), Some(self.inst_vb.clone())];
        let strides = [8u32, std::mem::size_of::<PartInstance>() as u32];
        let offsets = [0u32, 0u32];
        context.RSSetState(rasterizer);
        context.OMSetBlendState(blend, None, 0xFFFF_FFFF);
        context.IASetInputLayout(&self.layout);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        context.IASetVertexBuffers(0, 2, Some(bufs.as_ptr()), Some(strides.as_ptr()), Some(offsets.as_ptr()));
        context.VSSetShader(&self.vs, None);
        context.PSSetShader(&self.ps, None);
        context.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        context.DrawInstanced(4, count as u32, 0, 0);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    }

    pub(super) unsafe fn draw_alpha(
        &self,
        context: &ID3D11DeviceContext,
        rasterizer: &ID3D11RasterizerState,
        blend_alpha: &ID3D11BlendState,
        target_w: u32,
        target_h: u32,
        fit_mode: FitMode,
    ) {
        self.draw_batch(context, rasterizer, blend_alpha, &self.alpha_cpu, target_w, target_h, fit_mode);
    }

    pub(super) unsafe fn draw_additive(
        &self,
        context: &ID3D11DeviceContext,
        rasterizer: &ID3D11RasterizerState,
        blend_add: &ID3D11BlendState,
        target_w: u32,
        target_h: u32,
        fit_mode: FitMode,
    ) {
        self.draw_batch(context, rasterizer, blend_add, &self.add_cpu, target_w, target_h, fit_mode);
    }
}
