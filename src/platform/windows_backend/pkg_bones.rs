//! Generic pure-Rust parent-child FK + damped spring-chain solver for any rigged `MDLS0004`
//! Wallpaper Engine puppet mesh. Zero hardcoded layer or bone names, zero external crates,
//! zero per-frame heap allocations.

use crate::pkg_engine::PkgBone;

pub(super) const MAX_BONES: usize = 64;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(super) struct BoneConstants {
    /// HLSL `row_major float4x3 g_Bones[64]`: 4 rows × 16 B = 64 B per bone (4,096 B total).
    pub(super) mats: [[[f32; 4]; 4]; MAX_BONES],
}

impl Default for BoneConstants {
    fn default() -> Self {
        Self {
            mats: [IDENTITY_4X3; MAX_BONES],
        }
    }
}

const IDENTITY_4X3: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 0.0],
];

struct BoneStatic {
    parent: i32,
    local_mat: [f32; 16],
    inv_bind: [f32; 16],
    bind_pos: [f32; 2],
    pinned: bool,
    d_rel: f32,
    t: f32,
    col_phase: f32,
    wind_amp: f32,
    stiffness: f32,
    damping: f32,
}

pub(super) struct BoneRigState {
    bones: Vec<BoneStatic>,
    topo_order: Vec<usize>,
    is_grid_root: bool,
    inv_sqrt_span: f32,
    angles: Vec<f32>,
    vels: Vec<f32>,
    world_scratch: Vec<[f32; 16]>,
    cb: BoneConstants,
}

impl BoneRigState {
    pub(super) fn new(bones: Vec<PkgBone>, origin: [f32; 2]) -> Option<Self> {
        let n = bones.len();
        if n <= 1 || n > MAX_BONES {
            return None;
        }
        // Build safe topological order so parent transforms always precede children.
        let mut depth = vec![0u32; n];
        let mut resolved = vec![false; n];
        let mut topo_order = Vec::with_capacity(n);
        for _ in 0..n {
            let prev_len = topo_order.len();
            for i in 0..n {
                if resolved[i] {
                    continue;
                }
                let p = bones[i].parent;
                if p < 0 || (p as usize) < n && resolved[p as usize] {
                    depth[i] = if p < 0 { 0 } else { depth[p as usize] + 1 };
                    resolved[i] = true;
                    topo_order.push(i);
                }
            }
            if topo_order.len() == prev_len {
                break;
            }
        }
        if topo_order.len() != n {
            return None;
        }

        // Compute rest world matrices, inverse bind matrices, and bone 2D positions.
        let mut world_bind = vec![mat4_identity(); n];
        let mut inv_bind = vec![mat4_identity(); n];
        let mut bind_pos = vec![[0.0f32; 2]; n];
        let mut root_children = 0usize;
        for &i in &topo_order {
            let p = bones[i].parent;
            if p < 0 {
                world_bind[i] = bones[i].local_mat;
            } else {
                if depth[i] == 1 {
                    root_children += 1;
                }
                world_bind[i] = mat4_mul(&world_bind[p as usize], &bones[i].local_mat);
            }
            let inv = mat4_inverse_affine(&world_bind[i])?;
            if !world_bind[i][12].is_finite() || !world_bind[i][13].is_finite() {
                return None;
            }
            inv_bind[i] = inv;
            bind_pos[i] = [world_bind[i][12], world_bind[i][13]];
        }

        // Generic garment vs strand detection:
        // - Multi-column cloth/skirt/sleeve/cape grids have a Frame root with >= 2 direct child
        //   columns; pin both depth 0 (Frame) and depth 1 (waist/shoulder seam) strictly to 0.
        // - Single hair/feather/ribbon chains have 1 root bone; pin depth 0 strictly to 0.
        let is_grid_root = root_children >= 2;
        let max_depth = depth.iter().copied().max().unwrap_or(0);
        let pin_depth = if is_grid_root && max_depth >= 2 { 1 } else { 0 };
        if max_depth <= pin_depth {
            return None;
        }

        let span = (max_depth - pin_depth).max(1) as f32;
        let inv_sqrt_span = 1.0 / span.sqrt();
        let phase = (origin[0] * 0.0029 + origin[1] * 0.0017 + bind_pos[0][0] * 0.0041)
            .rem_euclid(std::f32::consts::TAU);

        let mut statics = Vec::with_capacity(n);
        for i in 0..n {
            let pinned = depth[i] <= pin_depth;
            let d_rel = if pinned {
                0.0
            } else {
                (depth[i] - pin_depth) as f32
            };
            let t = (d_rel / span).clamp(0.0, 1.0);
            let wind_amp = if is_grid_root {
                0.024 + 0.020 * t
            } else {
                0.032 + 0.026 * t
            };
            statics.push(BoneStatic {
                parent: bones[i].parent,
                local_mat: bones[i].local_mat,
                inv_bind: inv_bind[i],
                bind_pos: bind_pos[i],
                pinned,
                d_rel,
                t,
                col_phase: phase + bind_pos[i][0] * 0.0022,
                wind_amp,
                stiffness: (30.0 - 11.0 * t).max(12.0),
                damping: (6.8 - 1.4 * t).max(3.6),
            });
        }

        Some(Self {
            bones: statics,
            topo_order,
            is_grid_root,
            inv_sqrt_span,
            angles: vec![0.0; n],
            vels: vec![0.0; n],
            world_scratch: world_bind,
            cb: BoneConstants::default(),
        })
    }

    pub(super) fn bone_count(&self) -> usize {
        self.bones.len()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(
        &mut self,
        time: f32,
        dt: f32,
        origin: [f32; 2],
        scale: [f32; 2],
        ortho_h: f32,
        cursor_scene: [f32; 2],
        cursor_vel: [f32; 2],
        gust_impulse: f32,
    ) -> &BoneConstants {
        let dt = if dt.is_finite() {
            dt.clamp(0.0001, 0.05)
        } else {
            0.016
        };
        let substeps = if dt > 0.02 { 2 } else { 1 };
        let sdt = dt / substeps as f32;
        let brush_radius = if self.is_grid_root { 460.0f32 } else { 320.0f32 };
        let brush_radius_sq = brush_radius * brush_radius;
        let brush_cutoff_sq = brush_radius_sq * 4.0;
        let inv_brush_radius = 1.0 / brush_radius;
        let brush_vel_gain = if self.is_grid_root { 0.095 } else { 0.135 };
        let speed = cursor_vel[0].hypot(cursor_vel[1]).min(1.5);
        let cursor_valid = cursor_scene[0] > -1000.0 && cursor_scene[1] > -1000.0;
        let gust = 1.0 + 0.85 * gust_impulse;
        let chain_scale = self.inv_sqrt_span;
        let t1 = time * 1.15;
        let t2 = time * 2.08;

        for (i, b) in self.bones.iter().enumerate() {
            if b.pinned {
                self.angles[i] = 0.0;
                self.vels[i] = 0.0;
                continue;
            }
            let wave1 = (t1 + b.col_phase - b.d_rel * 0.52).sin();
            let wave2 = (t2 + b.col_phase * 1.37 + b.d_rel * 0.34).sin();
            let mut target = (wave1 * 0.68 + wave2 * 0.32) * b.wind_amp * gust * chain_scale;

            if cursor_valid {
                let wx = origin[0] + b.bind_pos[0] * scale[0];
                let wy = ortho_h - (origin[1] + b.bind_pos[1] * scale[1]);
                let dx = wx - cursor_scene[0];
                let dy = wy - cursor_scene[1];
                let dist_sq = dx * dx + dy * dy;
                if dist_sq < brush_cutoff_sq {
                    let falloff = (-dist_sq / brush_radius_sq).exp();
                    let push = cursor_vel[0] * brush_vel_gain
                        + (dx * inv_brush_radius) * 0.042 * (speed + 0.25);
                    target += push * falloff * (0.35 + 0.65 * b.t) * chain_scale;
                }
            }

            let mut a = self.angles[i];
            let mut v = self.vels[i];
            for _ in 0..substeps {
                let acc = (target - a) * b.stiffness - v * b.damping;
                v += acc * sdt;
                a = (a + v * sdt).clamp(-0.18, 0.18);
            }
            self.angles[i] = a;
            self.vels[i] = v;
        }

        // Forward kinematics + skin matrix pack using pre-allocated scratch buffer (0 heap allocs).
        for &i in &self.topo_order {
            let b = &self.bones[i];
            let p = b.parent;
            let angle = self.angles[i];
            let local = if !b.pinned && angle.abs() > 1e-6 {
                let rz = mat4_rot_z(angle);
                mat4_mul(&b.local_mat, &rz)
            } else {
                b.local_mat
            };
            let world = if p < 0 {
                local
            } else {
                mat4_mul(&self.world_scratch[p as usize], &local)
            };
            self.world_scratch[i] = world;
            self.cb.mats[i] = if b.pinned {
                IDENTITY_4X3
            } else {
                let skin = mat4_mul(&world, &b.inv_bind);
                pack_col_major_to_hlsl_row_major_4x3(&skin)
            };
        }
        &self.cb
    }

    #[cfg(test)]
    pub(super) fn max_tip_angle(&self) -> f32 {
        self.angles
            .iter()
            .copied()
            .fold(0.0f32, |m, a| m.max(a.abs()))
    }
}

fn mat4_identity() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

fn mat4_rot_z(angle: f32) -> [f32; 16] {
    let (s, c) = angle.sin_cos();
    [
        c, s, 0.0, 0.0,
        -s, c, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

#[inline]
fn mat4_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        let b0 = b[col * 4];
        let b1 = b[col * 4 + 1];
        let b2 = b[col * 4 + 2];
        let b3 = b[col * 4 + 3];
        out[col * 4] = a[0] * b0 + a[4] * b1 + a[8] * b2 + a[12] * b3;
        out[col * 4 + 1] = a[1] * b0 + a[5] * b1 + a[9] * b2 + a[13] * b3;
        out[col * 4 + 2] = a[2] * b0 + a[6] * b1 + a[10] * b2 + a[14] * b3;
        out[col * 4 + 3] = a[3] * b0 + a[7] * b1 + a[11] * b2 + a[15] * b3;
    }
    out
}

/// Inverts a 4×4 affine matrix (column-major). Returns `None` if singular.
fn mat4_inverse_affine(m: &[f32; 16]) -> Option<[f32; 16]> {
    let a00 = m[0];
    let a10 = m[1];
    let a20 = m[2];
    let a01 = m[4];
    let a11 = m[5];
    let a21 = m[6];
    let a02 = m[8];
    let a12 = m[9];
    let a22 = m[10];

    let c00 = a11 * a22 - a12 * a21;
    let c01 = a12 * a20 - a10 * a22;
    let c02 = a10 * a21 - a11 * a20;
    let det = a00 * c00 + a01 * c01 + a02 * c02;
    if !det.is_finite() || det.abs() < 1e-8 {
        return None;
    }
    let inv_det = 1.0 / det;
    let r00 = c00 * inv_det;
    let r01 = (a02 * a21 - a01 * a22) * inv_det;
    let r02 = (a01 * a12 - a02 * a11) * inv_det;
    let r10 = c01 * inv_det;
    let r11 = (a00 * a22 - a02 * a20) * inv_det;
    let r12 = (a02 * a10 - a00 * a12) * inv_det;
    let r20 = c02 * inv_det;
    let r21 = (a01 * a20 - a00 * a21) * inv_det;
    let r22 = (a00 * a11 - a01 * a10) * inv_det;

    let tx = m[12];
    let ty = m[13];
    let tz = m[14];
    let itx = -(r00 * tx + r01 * ty + r02 * tz);
    let ity = -(r10 * tx + r11 * ty + r12 * tz);
    let itz = -(r20 * tx + r21 * ty + r22 * tz);
    Some([
        r00, r10, r20, 0.0,
        r01, r11, r21, 0.0,
        r02, r12, r22, 0.0,
        itx, ity, itz, 1.0,
    ])
}

/// Converts column-major affine matrix `M` (`M * v`) into HLSL `row_major float4x3` layout
/// so `mul(float4(p, 1.0), M_hlsl)` reproduces `M * float4(p, 1.0)` exactly.
#[inline]
fn pack_col_major_to_hlsl_row_major_4x3(m: &[f32; 16]) -> [[f32; 4]; 4] {
    [
        [m[0], m[1], m[2], 0.0],
        [m[4], m[5], m[6], 0.0],
        [m[8], m[9], m[10], 0.0],
        [m[12], m[13], m[14], 0.0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bone(parent: i32, tx: f32, ty: f32) -> PkgBone {
        let mut m = mat4_identity();
        m[12] = tx;
        m[13] = ty;
        PkgBone {
            parent,
            local_mat: m,
        }
    }

    #[test]
    fn grid_rig_pins_waist_and_waves_hem_and_reacts_to_brush() {
        let bones = vec![
            mk_bone(-1, 0.0, 0.0),    // Frame (depth 0)
            mk_bone(0, -100.0, 20.0), // col0 waist (depth 1 -> pinned!)
            mk_bone(1, 0.0, -100.0),  // col0 mid
            mk_bone(2, 0.0, -100.0),  // col0 hem
            mk_bone(0, 100.0, 20.0),  // col1 waist (depth 1 -> pinned!)
            mk_bone(4, 0.0, -100.0),  // col1 mid
            mk_bone(5, 0.0, -100.0),  // col1 hem
        ];
        let mut rig = BoneRigState::new(bones, [1920.0, 1080.0]).expect("rig");
        assert!(rig.is_grid_root && rig.bone_count() == 7);
        for step in 0..40 {
            let t = step as f32 * 0.016;
            rig.step(t, 0.016, [1920.0, 1080.0], [1.0, 1.0], 2160.0, [1820.0, 1260.0], [0.9, 0.0], 0.2);
        }
        // Frame and waist anchors stay strictly at identity matrix (zero seam tearing).
        assert!((rig.cb.mats[0][0][0] - 1.0).abs() < 1e-6);
        assert!((rig.cb.mats[1][3][0]).abs() < 1e-5 && (rig.cb.mats[1][3][1]).abs() < 1e-5);
        assert!((rig.cb.mats[4][3][0]).abs() < 1e-5 && (rig.cb.mats[4][3][1]).abs() < 1e-5);
        // Hem bones visibly rotate and translate.
        assert!(rig.max_tip_angle() > 0.01);
        assert!(rig.cb.mats[3][3][0].abs() > 0.5 || rig.cb.mats[3][3][1].abs() > 0.5);
    }

    #[test]
    fn malformed_bone_cycle_returns_none_safely() {
        let bones = vec![mk_bone(1, 0.0, 0.0), mk_bone(0, 10.0, 0.0)];
        assert!(BoneRigState::new(bones, [0.0, 0.0]).is_none());
    }
}
