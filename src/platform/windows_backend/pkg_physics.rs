//! Interactive scene physics, desktop hit-testing, and exact 19-string catch/bow/release
//! damped-harmonic solver for native `.pkg` wallpapers. Kept decoupled from D3D11 rendering code.

use crate::config::FitMode;
use crate::pkg_engine::PkgMoonSpec;
use crate::platform::windows_backend::audio::sample_audio_bands;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetParent, WindowFromPoint};

pub(super) const MAX_PLUCK_SLOTS: usize = 19;

const SPIN_DELAY: f32 = 0.38;
const SPIN_DURATION: f32 = 3.60;
const BOW_END: f32 = 1.48;

/// Exact 19 orbital ribbon parameters matching `stm_orbit.vert`: `(radius, opening, tilt, width)`.
const ORBIT_STRINGS: [(f32, f32, f32, f32); MAX_PLUCK_SLOTS] = [
    (1450.0, 0.142, 0.513, 3.37),
    (1418.0, 0.155, 0.516, 1.53),
    (1522.0, 0.154, 0.530, 1.28),
    (1342.0, 0.136, 0.485, 1.52),
    (3170.0, 0.125, 0.551, 14.9),
    (2935.0, 0.147, 0.492, 1.79),
    (3480.0, 0.170, 0.545, 1.66),
    (3376.0, 0.171, 0.520, 1.13),
    (3160.0, 0.252, 0.569, 2.18),
    (866.0, 0.178, 0.623, 4.50),
    (1696.0, 0.201, 0.322, 2.42),
    (1565.0, 0.141, 0.530, 1.75),
    (1608.0, 0.186, 0.504, 1.06),
    (1263.0, 0.222, 0.483, 1.53),
    (3125.0, 0.192, 0.568, 1.95),
    (3222.0, 0.253, 0.545, 1.15),
    (3402.0, 0.270, 0.598, 1.05),
    (3048.0, 0.105, 0.514, 1.14),
    (3103.0, 0.119, 0.521, 1.43),
];

#[derive(Debug, Clone, Copy)]
struct ActiveString {
    stage: u8, // 1 = caught/bowed under cursor, 2 = released damped harmonic oscillation
    caught: f32,
    at: f32,
    dir: f32,
    hit: f32,
    target: f32,
    from: f32,
    q: f32,
    v: f32,
    was: bool,
    start: f32,
    speed: f32,
    nx: f32,
    ny: f32,
    x: f32,
    y: f32,
    sign: f32,
    limit: f32,
    peak: f32,
    fast: f32,
    returning: bool,
    home: f32,
    home_q: f32,
}

#[derive(Debug, Clone, Copy)]
struct StringDist {
    d: f32,
    a: f32,
    z: f32,
    nx: f32,
    ny: f32,
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct PluckBatch {
    pub(super) ids: [usize; MAX_PLUCK_SLOTS],
    pub(super) len: usize,
}

impl PluckBatch {
    #[inline]
    fn push(&mut self, id: usize) {
        if self.len < MAX_PLUCK_SLOTS {
            self.ids[self.len] = id;
            self.len += 1;
        }
    }

    #[inline]
    pub(super) fn as_slice(&self) -> &[usize] {
        &self.ids[..self.len]
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct SweepEvent {
    at: f32,
    id: usize,
    hit: f32,
    nx: f32,
    ny: f32,
    x: f32,
    y: f32,
    sign: f32,
    speed: f32,
}

#[derive(Debug, Clone)]
pub(super) struct PkgPhysics {
    pub(super) moon: Option<PkgMoonSpec>,
    pub(super) longitude: f32,
    pub(super) pitch: f32,
    vx: f32,
    vy: f32,
    outer: f32,
    gimbal: f32,
    inner_flow: f32,
    wave: f32,
    flake_phase: f32,
    pub(super) impulse: f32,
    lead: f32,
    follow: f32,
    pub(super) contact_pressure: f32,
    shiver: f32,
    spin_fraction: f32,
    tap_pending: bool,
    tap_start: f32,
    spin_at: f32,
    echo_at: f32,
    shadow_at: f32,
    last_tap: f32,
    tap_x: f32,
    tap_y: f32,
    pressed: bool,
    grabbed: bool,
    dragging: bool,
    second_tap: bool,
    touch_at: f32,
    travel_sq: f32,
    origin_x: f32,
    origin_y: f32,
    px: f32,
    py: f32,
    prev_hover_x: f32,
    prev_hover_y: f32,
    last_hover_scene: Option<(f32, f32)>,
    pub(super) cursor_vel: [f32; 2],
    pub(super) bass: f32,
    pub(super) mid: f32,
    pub(super) treble: f32,
    pub(super) dip: f32,
    gather: f32,
    pub(super) reignite: f32,
    pub(super) eclipse_t: f32,
    pub(super) eclipse_active: bool,
    pub(super) solar: f32,
    strings: [Option<ActiveString>; MAX_PLUCK_SLOTS],
}

impl PkgPhysics {
    pub(super) fn new(moon: Option<PkgMoonSpec>) -> Self {
        Self {
            moon,
            longitude: 0.0,
            pitch: 0.0,
            vx: 0.0,
            vy: 0.0,
            outer: 0.0,
            gimbal: 0.0,
            inner_flow: 0.0,
            wave: 0.0,
            flake_phase: 0.0,
            impulse: 0.0,
            lead: 0.0,
            follow: 0.0,
            contact_pressure: 0.0,
            shiver: 0.0,
            spin_fraction: 1.0,
            tap_pending: false,
            tap_start: -90.0,
            spin_at: -90.0,
            echo_at: -90.0,
            shadow_at: -90.0,
            last_tap: -10.0,
            tap_x: 0.0,
            tap_y: 0.0,
            pressed: false,
            grabbed: false,
            dragging: false,
            second_tap: false,
            touch_at: -10.0,
            travel_sq: 0.0,
            origin_x: 0.0,
            origin_y: 0.0,
            px: 0.0,
            py: 0.0,
            prev_hover_x: -1.0,
            prev_hover_y: -1.0,
            last_hover_scene: None,
            cursor_vel: [0.0, 0.0],
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            dip: 0.0,
            gather: 0.0,
            reignite: 0.0,
            eclipse_t: 0.0,
            eclipse_active: false,
            solar: 0.55,
            strings: [None; MAX_PLUCK_SLOTS],
        }
    }

    fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
        let v = ((x - a) / (b - a)).clamp(0.0, 1.0);
        v * v * (3.0 - 2.0 * v)
    }

    fn relax(x: f32, aim: f32, rate: f32, dt: f32) -> f32 {
        x + (aim - x) * (1.0 - (-dt * rate).exp())
    }

    fn busy(&self, time: f32) -> bool {
        self.spin_fraction < 1.0 || time - self.tap_start < BOW_END
    }

    fn start_tap(&mut self, time: f32) {
        if self.busy(time) {
            self.tap_pending = true;
            return;
        }
        self.tap_pending = false;
        self.tap_start = time;
        self.spin_at = time + SPIN_DELAY;
        self.spin_fraction = 0.0;
    }

    fn wave_clock(a: &ActiveString, time: f32) -> f32 {
        let age = time - a.at;
        if a.dir == 0.0 || !(0.0..1.2).contains(&age) {
            return 0.0;
        }
        let weight = if a.stage == 2 {
            64.0
        } else {
            (64.0 * (1.0 - Self::smoothstep(0.0, 0.055, time - a.caught))).round()
        };
        if weight > 0.0 {
            a.dir * (2.0 * weight + 0.25 + age)
        } else {
            0.0
        }
    }

    fn offset_str(i: usize, a: &ActiveString, arc: f32, time: f32) -> f32 {
        let bell = 1.0 - Self::smoothstep(0.0, 410.0 + 3.0 * i as f32, arc);
        let t = Self::wave_clock(a, time);
        let level = (0.5 * t.abs()).floor();
        let age = t.abs() - 2.0 * level - 0.25;
        let x = (arc - 1250.0 * age) / 88.0;
        let env = Self::smoothstep(0.0, 0.075, age)
            * (-1.72 * age).exp()
            * (1.0 - Self::smoothstep(0.84, 1.2, age))
            * Self::smoothstep(0.0, 74.0, arc);
        a.q * bell + t.signum() * 4.30 * (level / 64.0) * env * (-x * x).exp() * (2.7 * x).cos()
    }

    fn release_str(a: &mut ActiveString, peak: f32, time: f32) {
        a.stage = 2;
        a.at = time;
        a.dir = if peak > 0.0 { 1.0 } else { -1.0 };
        a.q = peak;
        a.v = 0.0;
    }

    fn integrate(i: usize, a: &mut ActiveString, dt: f32) {
        let w = std::f32::consts::TAU * (3.72 + 0.034 * i as f32);
        let k = 0.214 * w;
        let phi = w * dt;
        let c = phi.cos();
        let s = phi.sin() / w;
        let e = (-k * dt).exp();
        let q = a.q;
        let v = a.v;
        a.q = e * ((c + k * s) * q + s * v);
        a.v = e * ((c - k * s) * v - (w * w + k * k) * s * q);
    }

    fn age_strings(&mut self, time: f32, dt: f32) {
        for (i, slot) in self.strings.iter_mut().enumerate() {
            if let Some(a) = slot {
                if a.stage == 2 {
                    if time - a.at >= 1.2 - 1e-6 {
                        *slot = None;
                    } else {
                        Self::integrate(i, a, dt);
                    }
                }
            }
        }
    }

    /// Packs all 19 string states as `float4(hit, stamp, q, 0)` matching `stm_orbit.vert`.
    pub(super) fn plucks_cb(&self, time: f32) -> [[f32; 4]; MAX_PLUCK_SLOTS] {
        let mut out = [[0.0f32; 4]; MAX_PLUCK_SLOTS];
        for (i, slot) in self.strings.iter().enumerate() {
            if let Some(a) = slot {
                out[i] = [a.hit, Self::wave_clock(a, time), a.q, 0.0];
            }
        }
        out
    }

    #[cfg(test)]
    pub(super) fn trigger_test_pluck(&mut self, id: usize, hit_01: f32, peak: f32, time: f32) {
        let i = id % MAX_PLUCK_SLOTS;
        self.strings[i] = Some(ActiveString {
            stage: 2,
            caught: time,
            at: time,
            dir: if peak >= 0.0 { 1.0 } else { -1.0 },
            hit: hit_01.rem_euclid(1.0),
            target: hit_01.rem_euclid(1.0),
            from: hit_01.rem_euclid(1.0),
            q: peak,
            v: 0.0,
            was: false,
            start: 0.0,
            speed: 0.0,
            nx: 0.0,
            ny: 1.0,
            x: 0.0,
            y: 0.0,
            sign: 1.0,
            limit: 27.0,
            peak: peak.abs(),
            fast: 0.0,
            returning: false,
            home: 0.0,
            home_q: 0.0,
        });
    }

    /// Exact projected-ellipse signed distance matching `stm_orbit.vert` top-down world coords
    /// (`major = (c, s)`, `minor = (-s*o, c*o)` -> `X = c*rx + s*ry`, `Y = c*ry - s*rx`).
    #[allow(clippy::too_many_arguments)]
    fn distance_on(
        &self,
        i: usize,
        x: f32,
        y: f32,
        dial: f32,
        c: f32,
        s: f32,
        time: f32,
    ) -> Option<StringDist> {
        let moon = self.moon?;
        let b = ORBIT_STRINGS[i];
        let rx = x - moon.center_x;
        let ry = y - moon.center_y;
        let lx = c * rx + s * ry;
        let ly = c * ry - s * rx;

        let fixed = b.1 + 0.0016 * (2.0 * dial).sin();
        let mut a = ly.atan2(b.1 * lx);
        let mut u = a - dial;
        let mut o = fixed + 0.00053 * (5.0 * u + 0.36 * i as f32).cos();
        a = ly.atan2(o * lx);
        u = a - dial;
        o = fixed + 0.00053 * (5.0 * u + 0.36 * i as f32).cos();

        let (sa, ca) = a.sin_cos();
        let r = b.0
            * (1.0
                + 0.0084 * (u + i as f32 * 0.41).cos()
                + 0.003 * (3.0 * u + i as f32 * 0.72).cos());
        let z_sq = (1.0 - o * o).max(0.0).sqrt();
        let z = r * sa * z_sq;
        let inv = if b.0 > 2700.0 { 0.000090 } else { 0.000033 };
        let lens = 1.0 / (1.0 - z * inv);
        let tx = -sa + inv * r * ca * ca * lens * z_sq;
        let ty = o * ca * lens;
        let inv_len = 1.0 / tx.hypot(ty).max(1e-5);
        let jitter = 0.29 * (44.0 * u + i as f32).sin()
            + 0.22 * (67.0 * u - i as f32).cos()
            + 0.14 * (102.0 * u + i as f32 * 0.29).cos();
        let mut d = ((ly - sa * o * r * lens) * tx - (lx - ca * r * lens) * ty) * inv_len
            - jitter
            - 0.435 * self.contact_pressure * (2.0 * a).cos();

        if let Some(v) = &self.strings[i] {
            let delta = a / std::f32::consts::TAU - v.hit;
            let arc = (delta - delta.round()).abs()
                * std::f32::consts::TAU
                * r
                * (lens / inv_len).clamp(0.39, 1.32);
            d -= Self::offset_str(i, v, arc, time);
        }
        Some(StringDist {
            d,
            a,
            z,
            nx: (-s * tx - c * ty) * inv_len,
            ny: (c * tx - s * ty) * inv_len,
        })
    }

    fn catch_string(&mut self, e: SweepEvent, time: f32) -> bool {
        let i = e.id;
        let old = self.strings[i];
        let width = ORBIT_STRINGS[i].3;
        let body = Self::smoothstep(1.05, 3.3, width);
        let limit = 25.0 + 5.0 * body;
        let fast = if e.speed >= 1050.0 {
            e.sign * (14.0 + body * 2.0 + (4.0 + 2.0 * body) * Self::smoothstep(1050.0, 3600.0, e.speed))
        } else {
            0.0
        };
        let mut a = ActiveString {
            stage: 1,
            caught: time,
            at: old.map_or(time, |o| o.at),
            dir: old.map_or(0.0, |o| o.dir),
            hit: old.map_or(e.hit, |o| o.hit),
            target: e.hit,
            from: old.map_or(e.hit, |o| o.hit),
            q: old.map_or(0.0, |o| o.q),
            v: old.map_or(0.0, |o| o.v),
            was: old.is_some(),
            start: old.map_or(0.0, |o| o.q),
            speed: old.map_or(0.0, |o| o.v),
            nx: e.nx,
            ny: e.ny,
            x: e.x,
            y: e.y,
            sign: e.sign,
            limit,
            peak: 16.7 + 4.7 * body,
            fast,
            returning: false,
            home: 0.0,
            home_q: 0.0,
        };
        let triggered = a.fast != 0.0 && old.is_none();
        if triggered {
            let fast = a.fast;
            Self::release_str(&mut a, fast, time);
        }
        self.strings[i] = Some(a);
        triggered
    }

    fn held_step(
        slot: &mut Option<ActiveString>,
        moon: PkgMoonSpec,
        x: f32,
        y: f32,
        allow: bool,
        time: f32,
    ) -> bool {
        let Some(a) = slot.as_mut() else {
            return false;
        };
        let dx = x - a.x;
        let dy = y - a.y;
        let dist = (dx * a.nx + dy * a.ny) * a.sign;
        let age = (time - a.caught).max(0.0);
        let u = (dist / a.limit).clamp(0.0, 1.0);
        if !allow && a.stage == 1 {
            a.fast = 0.0;
        }
        let in_moon = (x - moon.center_x).powi(2) + (y - moon.center_y).powi(2)
            < moon.radius * moon.radius;
        if a.fast == 0.0 && !a.returning {
            if !allow || dist < -0.6 || (dx * a.ny - dy * a.nx).abs() > 105.0 || in_moon {
                a.returning = true;
                a.home = time;
                a.home_q = a.q;
            } else if u >= 1.0 {
                a.fast = a.sign * a.peak;
            }
        }
        let blend = if a.was {
            Self::smoothstep(0.0, 0.055, age)
        } else {
            1.0
        };
        let delta = a.target - a.from;
        a.hit = (a.from + (delta - delta.round()) * blend).rem_euclid(1.0);
        if a.returning {
            let h = Self::smoothstep(0.0, 0.13, time - a.home);
            a.q = a.home_q * (1.0 - h);
            if h >= 1.0 {
                *slot = None;
            }
            return false;
        }
        let goal = if a.fast != 0.0 {
            a.fast
        } else {
            a.sign * a.peak * u * (1.42 - 0.42 * u)
        };
        let prior = a.start + a.speed * age / (1.0 + 45.0 * age);
        a.q = prior + (goal - prior) * blend;
        if a.fast != 0.0 && blend >= 1.0 {
            let fast = a.fast;
            Self::release_str(a, fast, time);
            return true;
        }
        false
    }

    fn sweep(&mut self, x: f32, y: f32, allow: bool, time: f32, dt: f32, out_plucks: &mut PluckBatch) {
        let Some(moon) = self.moon else {
            self.prev_hover_x = x;
            self.prev_hover_y = y;
            return;
        };
        let ox = self.prev_hover_x;
        let oy = self.prev_hover_y;
        self.prev_hover_x = x;
        self.prev_hover_y = y;

        for (i, slot) in self.strings.iter_mut().enumerate().take(MAX_PLUCK_SLOTS) {
            if slot.as_ref().is_some_and(|a| a.stage == 1)
                && Self::held_step(slot, moon, x, y, allow, time)
            {
                out_plucks.push(i);
            }
        }

        if !allow || !(0.0..=3840.0).contains(&ox) || !(0.0..=2160.0).contains(&oy) {
            return;
        }
        let dx = x - ox;
        let dy = y - oy;
        let len = dx.hypot(dy);
        if len < 0.005 {
            return;
        }

        let dial = self.outer * std::f32::consts::TAU;
        let steps = (len / 28.0).ceil().clamp(1.0, 64.0) as usize;
        let mut events = [SweepEvent::default(); MAX_PLUCK_SLOTS];
        let mut event_len = 0usize;
        let moon_r2 = moon.radius * moon.radius;

        for (i, b) in ORBIT_STRINGS.iter().enumerate() {
            if let Some(prior) = &self.strings[i] {
                if prior.stage == 1 || time - prior.at < 0.088 {
                    continue;
                }
            }
            let tilt = b.2 + 0.0046 * (dial + 0.62).sin();
            let (s, c) = tilt.sin_cos();
            let rx = ox - moon.center_x;
            let ry = oy - moon.center_y;
            let r = b.0;
            let factor = if r > 2700.0 { 1.52 } else { 1.083 };
            if (c * rx + s * ry).abs() > factor * r + len + 33.0
                || (c * ry - s * rx).abs() > factor * r * (b.1 + 0.003) + len + 33.0
            {
                continue;
            }

            let Some(mut l) = self.distance_on(i, ox, oy, dial, c, s, time) else {
                continue;
            };
            for j in 1..=steps {
                let frac = j as f32 / steps as f32;
                let Some(h) = self.distance_on(i, ox + dx * frac, oy + dy * frac, dial, c, s, time)
                else {
                    break;
                };
                let sign_cross = l.d * h.d <= 0.0;
                let edge = (b.3 * 0.83).max(0.72);
                if sign_cross || (h.d.abs() < edge && l.d.abs() >= edge) {
                    let mut f = if sign_cross {
                        let denom = l.d - h.d;
                        l.d / if denom.abs() > 1e-6 { denom } else { 1.0 }
                    } else {
                        let denom = l.d.abs() - h.d.abs();
                        ((l.d.abs() - edge) / if denom.abs() > 1e-6 { denom } else { 1.0 })
                            .clamp(0.0, 1.0)
                    };
                    let contact = f;
                    let mut m = h;
                    for it in 0..2 {
                        let a = (j as f32 - 1.0 + f) / steps as f32;
                        if let Some(nm) =
                            self.distance_on(i, ox + dx * a, oy + dy * a, dial, c, s, time)
                        {
                            m = nm;
                            let vn = dx * m.nx + dy * m.ny;
                            if it == 0 && vn.abs() > 0.001 {
                                f = (f - m.d * steps as f32 / vn).clamp(0.0, 1.0);
                            }
                        }
                    }
                    let a = (j as f32 - 1.0 + f) / steps as f32;
                    let ix = ox + dx * a - m.d * m.nx;
                    let iy = oy + dy * a - m.d * m.ny;
                    let vn = dx * m.nx + dy * m.ny;
                    let behind_moon = m.z < (moon_r2 - (ix - moon.center_x).powi(2) - (iy - moon.center_y).powi(2)).max(0.0).sqrt()
                        && (ix - moon.center_x).powi(2) + (iy - moon.center_y).powi(2) <= moon_r2;
                    let in_moon =
                        (ix - moon.center_x).powi(2) + (iy - moon.center_y).powi(2) < moon_r2;
                    if (0.0..3840.0).contains(&ix)
                        && (0.0..2160.0).contains(&iy)
                        && m.d.abs() <= b.3.max(0.88)
                        && vn.abs() > 0.003
                        && !behind_moon
                        && !in_moon
                    {
                        let ev_t = if sign_cross {
                            a
                        } else {
                            (j as f32 - 1.0 + contact) / steps as f32
                        };
                        if event_len < MAX_PLUCK_SLOTS {
                            events[event_len] = SweepEvent {
                                at: a,
                                id: i,
                                hit: (m.a / std::f32::consts::TAU).rem_euclid(1.0),
                                nx: m.nx,
                                ny: m.ny,
                                x: ox + dx * ev_t,
                                y: oy + dy * ev_t,
                                sign: if vn > 0.0 { 1.0 } else { -1.0 },
                                speed: vn.abs() / dt,
                            };
                            event_len += 1;
                        }
                        break;
                    }
                }
                l = h;
            }
        }

        events[..event_len].sort_by(|a, b| a.at.total_cmp(&b.at));
        for &ev in &events[..event_len] {
            let id = ev.id;
            if self.catch_string(ev, time) {
                out_plucks.push(id);
            }
            if self.strings[id].as_ref().is_some_and(|a| a.stage == 1)
                && Self::held_step(&mut self.strings[id], moon, x, y, allow, time)
            {
                out_plucks.push(id);
            }
        }
    }

    /// Updates drag/spin/inertia, double-tap lunar eclipse, exact 19-string catch/bow/release
    /// physics with `28 px` substepping, smoothed cursor velocity for GPU sway, and WASAPI audio.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(
        &mut self,
        time: f32,
        dt: f32,
        cursor_scene: Option<(f32, f32)>,
        down: bool,
        desktop_active: bool,
        hover_active: bool,
        audio_reactive: bool,
    ) -> PluckBatch {
        let mut plucked = PluckBatch::default();
        let pi2 = std::f32::consts::TAU;
        let dt = if dt.is_finite() {
            dt.clamp(0.0001, 0.066)
        } else {
            0.016
        };
        let cursor_scene = cursor_scene.filter(|(x, y)| x.is_finite() && y.is_finite());

        let mut target_vel = [0.0f32, 0.0f32];
        if hover_active {
            if let (Some((px, py)), Some((sx, sy))) = (self.last_hover_scene, cursor_scene) {
                let vx = ((sx - px) / dt / 2600.0).clamp(-1.0, 1.0);
                let vy = ((sy - py) / dt / 2600.0).clamp(-1.0, 1.0);
                target_vel = [vx, vy];
            }
            self.last_hover_scene = cursor_scene;
        } else {
            self.last_hover_scene = None;
        }
        self.cursor_vel[0] = Self::relax(self.cursor_vel[0], target_vel[0], 11.0, dt);
        self.cursor_vel[1] = Self::relax(self.cursor_vel[1], target_vel[1], 11.0, dt);

        if audio_reactive {
            let b = sample_audio_bands();
            self.bass = Self::relax(self.bass, b[0], 10.0, dt);
            self.mid = Self::relax(self.mid, b[1], 10.0, dt);
            self.treble = Self::relax(self.treble, b[2], 12.0, dt);
        } else {
            self.bass = Self::relax(self.bass, 0.0, 6.0, dt);
            self.mid = Self::relax(self.mid, 0.0, 6.0, dt);
            self.treble = Self::relax(self.treble, 0.0, 6.0, dt);
        }

        // Advance active damped harmonic oscillations and sweep cursor against all 19 strings.
        self.age_strings(time, dt);
        let allow_sweep = hover_active && !down && !self.pressed && !self.grabbed;
        if let Some((sx, sy)) = cursor_scene {
            self.sweep(sx, sy, allow_sweep, time, dt, &mut plucked);
        } else {
            self.sweep(-1.0, -1.0, false, time, dt, &mut plucked);
        }

        let moon_hit = if let (Some(moon), Some((sx, sy))) = (self.moon, cursor_scene) {
            let dx = sx - moon.center_x;
            let dy = sy - moon.center_y;
            dx * dx + dy * dy <= moon.radius * moon.radius
        } else {
            false
        };

        if self.second_tap && time - self.touch_at >= 0.28 {
            self.second_tap = false;
            self.last_tap = -10.0;
        }
        if !self.second_tap && time - self.last_tap > 0.36 {
            self.last_tap = -10.0;
        }

        if desktop_active && down && !self.pressed {
            if let Some((sx, sy)) = cursor_scene {
                self.grabbed = moon_hit;
                self.touch_at = time;
                self.travel_sq = 0.0;
                self.px = sx;
                self.py = sy;
                self.origin_x = sx;
                self.origin_y = sy;
                self.dragging = false;
                self.second_tap = moon_hit
                    && self.last_tap >= 0.0
                    && time - self.last_tap <= 0.36
                    && (sx - self.tap_x).powi(2) + (sy - self.tap_y).powi(2) <= 2500.0;
                if !self.second_tap {
                    self.last_tap = -10.0;
                }
            }
        }

        if self.grabbed && (!desktop_active || cursor_scene.is_none()) {
            self.grabbed = false;
            self.dragging = false;
            self.second_tap = false;
        }

        if self.grabbed && (down || self.pressed) {
            if let Some((sx, sy)) = cursor_scene {
                let tsx = sx - self.origin_x;
                let tsy = sy - self.origin_y;
                self.travel_sq = self.travel_sq.max(tsx * tsx + tsy * tsy);
                if self.travel_sq > 100.0 && !self.dragging {
                    self.dragging = true;
                    self.second_tap = false;
                    self.last_tap = -10.0;
                    self.vx = 0.0;
                    self.vy = 0.0;
                    self.tap_pending = false;
                    self.spin_fraction = 1.0;
                }
                if self.dragging {
                    let ax = sx - self.px;
                    let ay = sy - self.py;
                    if ax * ax + ay * ay > 376.0 * 376.0 || time - self.touch_at > 42.0 {
                        self.grabbed = false;
                        self.vx = 0.0;
                        self.vy = 0.0;
                    } else if let Some(moon) = self.moon {
                        let dx = sx - moon.center_x;
                        let dy = sy - moon.center_y;
                        let lev = 1.0 + 0.17 * ((dx * dx + dy * dy) / 98_796.0).clamp(0.0, 1.0);
                        let step_x = (ax * 0.00341 * lev).clamp(-0.258, 0.258);
                        let step_y = (ay * 0.00219 * lev).clamp(-0.156, 0.156);
                        self.longitude = (self.longitude + step_x / pi2).rem_euclid(1.0);
                        self.pitch = (self.pitch + step_y).clamp(-0.859, 0.859);
                        self.vx = Self::relax(self.vx, (step_x / dt).clamp(-3.82, 3.82), 23.0, dt);
                        self.vy = Self::relax(self.vy, (step_y / dt).clamp(-1.37, 1.37), 19.0, dt);
                    }
                    self.px = sx;
                    self.py = sy;
                }
            }
        }

        if !down && self.pressed {
            if self.grabbed
                && moon_hit
                && !self.dragging
                && self.travel_sq <= 100.0
                && time - self.touch_at < 0.28
            {
                if self.second_tap && self.last_tap >= 0.0 {
                    if time - self.shadow_at > 5.5 {
                        self.shadow_at = time;
                    }
                    self.tap_pending = false;
                    self.spin_fraction = 1.0;
                    self.last_tap = -10.0;
                } else {
                    self.start_tap(time);
                    self.last_tap = time;
                    if let Some((sx, sy)) = cursor_scene {
                        self.tap_x = sx;
                        self.tap_y = sy;
                    }
                }
            }
            self.grabbed = false;
            self.dragging = false;
            self.second_tap = false;
        }
        self.pressed = desktop_active && down;

        if !(self.grabbed && self.dragging) {
            let ax = (-1.36 * dt).exp();
            self.longitude =
                (self.longitude + (dt * 0.04 + self.vx * (1.0 - ax) / 1.36) / pi2).rem_euclid(1.0);
            self.vx *= ax;
            let m = self.vy + self.pitch * 1.46;
            let decay = (-1.46 * dt).exp();
            self.pitch = ((self.pitch + m * dt) * decay).clamp(-0.96, 0.96);
            self.vy = (self.vy - m * dt * 1.46) * decay;
        }

        let t_tap = time - self.tap_start;
        self.contact_pressure =
            Self::smoothstep(0.0, 0.46, t_tap) * (1.0 - Self::smoothstep(0.60, 1.38, t_tap));
        let mut turning = 0.0f32;
        if self.spin_fraction < 1.0 {
            let u = ((time - self.spin_at) / SPIN_DURATION).clamp(0.0, 1.0);
            if u > 0.0 && self.spin_fraction == 0.0 {
                self.echo_at = self.spin_at;
            }
            let a = u * u * (6.0 + u * (-8.0 + 3.0 * u));
            if a != self.spin_fraction {
                self.longitude = (self.longitude + (a - self.spin_fraction) * 0.92).rem_euclid(1.0);
            }
            self.spin_fraction = a;
            turning = 12.0 * u * (1.0 - u) * (1.0 - u);
        }
        let q = (time - self.echo_at).max(0.0);
        self.shiver = Self::smoothstep(0.0, 0.1, q)
            * (-3.35 * q).exp()
            * (14.0 * q).sin()
            * (1.0 - Self::smoothstep(1.1, 1.72, q));
        if self.tap_pending && !self.pressed && !self.busy(time) {
            self.start_tap(time);
        }

        let power =
            ((self.vx.abs() + 0.74 * self.vy.abs()) * 0.42 + 0.54 * turning).clamp(0.0, 1.0);
        self.impulse = Self::relax(
            self.impulse,
            power,
            if power > self.impulse { 8.9 } else { 2.28 },
            dt,
        );
        self.lead = Self::relax(self.lead, self.impulse, 4.5, dt);
        self.follow = Self::relax(self.follow, self.lead, 2.94, dt);

        // 5.0s lunar double-tap eclipse cycle: gather -> dip -> reignite.
        let te = time - self.shadow_at;
        self.eclipse_active = (0.0..5.0).contains(&te);
        self.eclipse_t = te.clamp(0.0, 5.0);
        self.gather = Self::smoothstep(0.0, 0.94, te) * (1.0 - Self::smoothstep(0.94, 1.27, te));
        self.dip = Self::smoothstep(0.55, 1.60, te) * (1.0 - Self::smoothstep(2.05, 3.25, te));
        self.reignite =
            Self::smoothstep(2.20, 3.15, te) * (1.0 - Self::smoothstep(3.15, 4.80, te));

        let phase = self.longitude * pi2;
        self.solar = ((0.546
            + 0.034 * (phase * 2.0 + 0.3).cos()
            + 0.022 * (time * 0.56).sin()
            + 0.087 * self.impulse
            + 0.043 * self.bass)
            * (1.0 - 0.14 * self.dip)
            + 0.161 * self.reignite)
            .clamp(0.012, 0.96);

        self.outer = (self.outer + dt * (1.0 + 0.43 * self.follow) / 176.0).rem_euclid(1.0);
        self.gimbal = (self.gimbal + dt * (1.0 + 0.37 * self.lead) / 48.0).rem_euclid(1.0);
        self.inner_flow = (self.inner_flow
            + dt * (1.0 + 0.32 * self.lead + 0.109 * self.mid) / 39.0)
            .rem_euclid(1.0);
        self.wave =
            (self.wave + dt * (1.0 + 0.58 * self.follow + 0.18 * self.mid) / 27.2).rem_euclid(1.0);
        self.flake_phase = (self.flake_phase + dt / 302.0).rem_euclid(1.0);
        plucked
    }

    /// Computes shader-specific `g_Color4` lighting & phase uniforms (including lock, plume, linen, visage, clock).
    pub(super) fn color4(&self, shader_name: &str, is_core: bool) -> [f32; 4] {
        let lustre = 0.655
            * (1.0 + 0.113 * self.mid + 0.06 * self.follow)
            * (1.0 - 0.68 * self.dip + 0.11 * self.reignite);
        let bounce = ((self.solar * 1.12 + 0.14 * self.impulse + 0.08 * self.bass)
            * (1.0 - 0.55 * self.dip + 0.18 * self.reignite))
            .clamp(0.0, 1.0);
        match shader_name {
            "stm_gown" => [self.solar, self.impulse, if is_core { 1.0 } else { 0.0 }, 1.0],
            "stm_lock" => [
                self.inner_flow,
                (0.45 + 0.40 * self.solar + 0.15 * self.impulse).clamp(0.0, 1.0),
                (self.mid + 0.5 * self.follow).clamp(0.0, 1.0),
                1.0,
            ],
            "stm_plume" => [self.solar, bounce, self.wave, 1.0],
            "stm_linen" => [
                bounce,
                (self.solar * 0.8 + self.reignite * 0.2).clamp(0.0, 1.0),
                0.0,
                1.0,
            ],
            "stm_visage" => [
                bounce,
                (0.48 * self.solar + 0.24 * lustre + 0.14 * self.reignite).clamp(0.0, 1.0),
                0.0,
                1.0,
            ],
            "stm_clock" => {
                let st = unsafe { GetLocalTime() };
                [
                    st.wHour as f32 / 24.0,
                    st.wMinute as f32 / 60.0,
                    st.wSecond as f32 / 60.0,
                    1.0,
                ]
            }
            "stm_moon" => [self.longitude, 0.5 + self.pitch / 2.74, self.solar, 0.814],
            "stm_dust" => [
                self.flake_phase,
                0.704,
                (self.treble + self.impulse * 0.45).clamp(0.0, 1.0),
                1.0,
            ],
            "stm_inner" => [
                (self.gimbal + 0.00049 * self.shiver).rem_euclid(1.0),
                self.inner_flow,
                (lustre * 1.062).clamp(0.0, 1.0),
                1.0,
            ],
            "stm_orbit" => [
                (self.outer + 0.00048 * self.shiver).rem_euclid(1.0),
                self.wave,
                lustre.clamp(0.0, 1.0),
                (1.0 - 0.5 * self.contact_pressure).clamp(0.0, 1.0),
            ],
            "stm_touch" => {
                let l = (0.58 + 0.34 * self.impulse + 0.16 * self.bass)
                    * (1.0 - 0.65 * self.dip + 0.25 * self.reignite);
                [
                    l.clamp(0.0, 1.0),
                    l.clamp(0.0, 1.0),
                    (0.5 - self.longitude).rem_euclid(1.0),
                    1.0,
                ]
            }
            "stm_gather" => {
                let flare = (0.94 * self.gather + 0.47 * self.reignite).clamp(0.0, 1.0);
                let ember = ((self.eclipse_t - 2.20) / 2.60).clamp(0.0, 1.0);
                [(self.eclipse_t * 0.8).clamp(0.0, 1.0), flare, ember, 1.0]
            }
            _ => [self.longitude, 0.5, self.solar, 1.0],
        }
    }
}

#[cfg(test)]
pub(super) fn is_desktop_foreground() -> bool {
    unsafe {
        let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut buf) as usize;
        let cls = String::from_utf16_lossy(&buf[..len]);
        matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
        )
    }
}

/// Returns true when the cursor is hovering bare desktop icons/wallpaper (even if another
/// non-overlapping window happens to hold keyboard focus), enabling natural hover brush & plucks.
pub(super) fn is_cursor_over_desktop(pt: POINT) -> bool {
    unsafe {
        let mut cur = WindowFromPoint(pt);
        for _ in 0..5 {
            if cur.0.is_null() {
                return false;
            }
            let mut buf = [0u16; 64];
            let len = GetClassNameW(cur, &mut buf) as usize;
            let cls = String::from_utf16_lossy(&buf[..len]);
            if matches!(
                cls.as_str(),
                "Progman"
                    | "WorkerW"
                    | "SHELLDLL_DefView"
                    | "SysListView32"
                    | "FolderView"
                    | "BloomStudioWallpaperHost"
            ) {
                return true;
            }
            match GetParent(cur) {
                Ok(p) if !p.0.is_null() && p != cur => cur = p,
                _ => break,
            }
        }
        false
    }
}

pub(super) fn screen_to_scene_topdown(
    pt: POINT,
    bounds: (i32, i32, i32, i32),
    ortho: [f32; 2],
    fit_mode: FitMode,
) -> Option<(f32, f32)> {
    let (left, top, width, height) = bounds;
    if width <= 0 || height <= 0 {
        return None;
    }
    if pt.x < left || pt.x >= left + width || pt.y < top || pt.y >= top + height {
        return None;
    }
    let ux = (pt.x - left) as f32 / width as f32;
    let uy = (pt.y - top) as f32 / height as f32;
    let src_ar = ortho[0].max(1.0) / ortho[1].max(1.0);
    let dst_ar = width as f32 / height as f32;
    let (nx, ny) = match fit_mode {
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
    Some((nx * ortho[0], ny * ortho[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_19_string_distance_sweep_bow_and_spring_oscillator() {
        let moon = PkgMoonSpec {
            center_x: 1697.05,
            center_y: 1215.44,
            radius: 314.03,
        };
        let mut phys = PkgPhysics::new(Some(moon));

        // Check exact stm_orbit.vert projection for string 0 AND string 18 (previously missing).
        for sid in [0usize, 9, 18] {
            let (base_r, base_o, base_tilt, _) = ORBIT_STRINGS[sid];
            let tilt = base_tilt + 0.0046 * 0.62f32.sin();
            let (s, c) = tilt.sin_cos();
            let angle = 0.25f32;
            let (sa, ca) = angle.sin_cos();
            let o = base_o + 0.00053 * (5.0 * angle + 0.36 * sid as f32).cos();
            let r = base_r
                * (1.0
                    + 0.0084 * (angle + sid as f32 * 0.41).cos()
                    + 0.003 * (3.0 * angle + sid as f32 * 0.72).cos());
            let z = r * sa * (1.0 - o * o).sqrt();
            let inv = if base_r > 2700.0 { 0.000090 } else { 0.000033 };
            let lens = 1.0 / (1.0 - z * inv);
            let wx = moon.center_x + (c * ca - s * o * sa) * r * lens;
            let wy = moon.center_y + (s * ca + c * o * sa) * r * lens;
            let d = phys.distance_on(sid, wx, wy, 0.0, c, s, 0.0).unwrap();
            assert!(
                d.d.abs() < 2.0,
                "string {sid} projected point missed curve: d={}",
                d.d
            );
        }

        // Fast 300 px flick across string 0's radial normal MUST be caught by 28 px substepping.
        // At angle = 0 the ellipse tangent is `(-s*o, c*o)` and the outward normal is `(c, s)`.
        let (r0, _, t0, _) = ORBIT_STRINGS[0];
        let tilt = t0 + 0.0046 * 0.62f32.sin();
        let (s, c) = tilt.sin_cos();
        let r0_eff = r0 * (1.0 + 0.0084 * 0.0f32.cos() + 0.003 * 0.0f32.cos());
        let sx = moon.center_x + c * r0_eff;
        let sy = moon.center_y + s * r0_eff;
        let nx = c;
        let ny = s;
        let _ = phys.step(0.10, 0.016, Some((sx - nx * 150.0, sy - ny * 150.0)), false, true, true, false);
        let plucked = phys.step(0.116, 0.016, Some((sx + nx * 150.0, sy + ny * 150.0)), false, true, true, false);
        assert!(plucked.as_slice().contains(&0), "fast sweep failed to pluck string 0: {:?}", plucked.as_slice());

        let cb0 = phys.plucks_cb(0.116);
        assert!(cb0[0][1].abs() > 1.0 && cb0[0][2].abs() > 5.0);
        // Spring damper oscillates and decays cleanly by t + 0.5 s.
        phys.age_strings(0.616, 0.05);
        let cb1 = phys.plucks_cb(0.616);
        assert!(cb1[0][2].abs() < cb0[0][2].abs());

        // Slow pull catches string 0 in stage=1 (bow), then snaps free at >= limit (stage=2).
        let mut slow_phys = PkgPhysics::new(Some(moon));
        let _ = slow_phys.step(0.0, 0.05, Some((sx - nx * 6.0, sy - ny * 6.0)), false, true, true, false);
        let p_catch = slow_phys.step(0.05, 0.05, Some((sx + nx * 6.0, sy + ny * 6.0)), false, true, true, false);
        assert!(p_catch.len == 0, "slow touch should catch & bow before release");
        assert!(slow_phys.strings[0].as_ref().is_some_and(|a| a.stage == 1 && a.q.abs() > 0.5));
        let p_rel = slow_phys.step(0.10, 0.05, Some((sx + nx * 42.0, sy + ny * 42.0)), false, true, true, false);
        assert!(p_rel.as_slice().contains(&0), "pulling past limit must snap-release string 0");
        assert!(slow_phys.strings[0].as_ref().is_some_and(|a| a.stage == 2));

        // Multi-string concurrent slots + shader color4 uniforms.
        for i in 1..6 {
            phys.trigger_test_pluck(i, (i as f32) * 0.12, 16.0, 1.0);
        }
        let multi = phys.plucks_cb(1.05);
        assert!(multi.iter().filter(|p| p[2].abs() > 0.5).count() >= 5);
        let lock_c = phys.color4("stm_lock", false);
        let visage_c = phys.color4("stm_visage", false);
        let clock_c = phys.color4("stm_clock", false);
        let orbit_c = phys.color4("stm_orbit", false);
        assert!(lock_c[1] > 0.3 && visage_c[0] > 0.3 && clock_c[3] == 1.0 && orbit_c[3] <= 1.0);
        let _ = is_desktop_foreground;
    }
}
