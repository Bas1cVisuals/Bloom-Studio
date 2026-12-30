use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, IAudioCaptureClient, IAudioClient,
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::core::Interface;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

#[derive(Default)]
struct SharedBands {
    bass: AtomicU32,
    mid: AtomicU32,
    treble: AtomicU32,
    rms: AtomicU32,
}

impl SharedBands {
    fn store(&self, bands: [f32; 4]) {
        self.bass.store(bands[0].to_bits(), Ordering::Relaxed);
        self.mid.store(bands[1].to_bits(), Ordering::Relaxed);
        self.treble.store(bands[2].to_bits(), Ordering::Relaxed);
        self.rms.store(bands[3].to_bits(), Ordering::Relaxed);
    }

    fn load(&self) -> [f32; 4] {
        [
            f32::from_bits(self.bass.load(Ordering::Relaxed)),
            f32::from_bits(self.mid.load(Ordering::Relaxed)),
            f32::from_bits(self.treble.load(Ordering::Relaxed)),
            f32::from_bits(self.rms.load(Ordering::Relaxed)),
        ]
    }
}

/// Zero-allocation 3-band IIR energy splitter (bass < 220 Hz, mid 220–2400 Hz, treble > 2400 Hz, overall RMS).
struct BandSplitter {
    lp_low: f32,
    lp_mid: f32,
    a_low: f32,
    a_mid: f32,
}

impl BandSplitter {
    fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let tau = std::f32::consts::TAU;
        let a_low = (tau * 220.0 / sr).clamp(0.001, 0.99);
        let a_mid = (tau * 2400.0 / sr).clamp(0.01, 0.99);
        Self {
            lp_low: 0.0,
            lp_mid: 0.0,
            a_low,
            a_mid,
        }
    }

    fn analyze_mono(&mut self, samples: &[f32]) -> [f32; 4] {
        if samples.is_empty() {
            return [0.0; 4];
        }
        let mut s_low = 0.0f32;
        let mut s_mid = 0.0f32;
        let mut s_hi = 0.0f32;
        let mut s_all = 0.0f32;
        for &raw in samples {
            let x = if raw.is_finite() { raw } else { 0.0 };
            self.lp_low += self.a_low * (x - self.lp_low);
            self.lp_mid += self.a_mid * (x - self.lp_mid);
            let low = self.lp_low;
            let mid = self.lp_mid - self.lp_low;
            let hi = x - self.lp_mid;
            s_low += low * low;
            s_mid += mid * mid;
            s_hi += hi * hi;
            s_all += x * x;
        }
        let inv_n = 1.0 / (samples.len() as f32);
        [
            ((s_low * inv_n).sqrt() * 3.8).clamp(0.0, 1.0),
            ((s_mid * inv_n).sqrt() * 4.4).clamp(0.0, 1.0),
            ((s_hi * inv_n).sqrt() * 5.2).clamp(0.0, 1.0),
            ((s_all * inv_n).sqrt() * 3.2).clamp(0.0, 1.0),
        ]
    }
}

fn smooth_bands(prev: &mut [f32; 4], target: [f32; 4]) {
    for i in 0..4 {
        let rate = if target[i] > prev[i] { 0.42 } else { 0.14 };
        prev[i] += (target[i] - prev[i]) * rate;
        if prev[i] < 0.001 {
            prev[i] = 0.0;
        }
    }
}

struct AudioMonitorState {
    stop: Arc<AtomicBool>,
    bands: Arc<SharedBands>,
    worker: Option<JoinHandle<()>>,
}

static AUDIO_STATE: OnceLock<std::sync::Mutex<Option<AudioMonitorState>>> = OnceLock::new();

fn global_audio_slot() -> &'static std::sync::Mutex<Option<AudioMonitorState>> {
    AUDIO_STATE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Starts or stops the on-demand WASAPI loopback capture thread.
/// When inactive, zero audio handles or threads exist.
pub fn set_audio_reactive_active(active: bool) {
    let mut guard = match global_audio_slot().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if active {
        if guard.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let bands = Arc::new(SharedBands::default());
        let stop_c = stop.clone();
        let bands_c = bands.clone();
        let handle = thread::Builder::new()
            .name("bloom-wasapi-loopback".into())
            .spawn(move || run_capture_loop(stop_c, bands_c))
            .ok();
        *guard = Some(AudioMonitorState {
            stop,
            bands,
            worker: handle,
        });
    } else if let Some(mut state) = guard.take() {
        state.stop.store(true, Ordering::Relaxed);
        state.bands.store([0.0; 4]);
        if let Some(h) = state.worker.take() {
            let _ = h.join();
        }
    }
}

/// Lock-free read of smoothed `[bass, mid, treble, rms]` bands (0.0..=1.0).
pub fn sample_audio_bands() -> [f32; 4] {
    let guard = match global_audio_slot().try_lock() {
        Ok(g) => g,
        Err(_) => return [0.0; 4],
    };
    guard.as_ref().map(|s| s.bands.load()).unwrap_or([0.0; 4])
}

#[derive(Clone, Copy)]
enum SampleFmt {
    Float32,
    Int16,
    Unsupported,
}

unsafe fn detect_format(pwfx: *const WAVEFORMATEX) -> (SampleFmt, usize, f32) {
    if pwfx.is_null() {
        return (SampleFmt::Unsupported, 0, 48_000.0);
    }
    let wf = &*pwfx;
    let ch = wf.nChannels.max(1) as usize;
    let sr = wf.nSamplesPerSec.max(8_000) as f32;
    let bits = wf.wBitsPerSample;
    let tag = wf.wFormatTag;
    let fmt = if tag == 3 && bits == 32 {
        SampleFmt::Float32
    } else if tag == 1 && bits == 16 {
        SampleFmt::Int16
    } else if tag == 0xFFFE && wf.cbSize >= 22 {
        let ext = &*(pwfx as *const WAVEFORMATEXTENSIBLE);
        let sub_data1 = ext.SubFormat.data1;
        if sub_data1 == 3 && bits == 32 {
            SampleFmt::Float32
        } else if sub_data1 == 1 && bits == 16 {
            SampleFmt::Int16
        } else {
            SampleFmt::Unsupported
        }
    } else {
        SampleFmt::Unsupported
    };
    (fmt, ch, sr)
}

fn run_capture_loop(stop: Arc<AtomicBool>, bands: Arc<SharedBands>) {
    unsafe {
        let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let need_uninit = com_hr.is_ok();

        let _ = capture_session(&stop, &bands);

        bands.store([0.0; 4]);
        if need_uninit {
            CoUninitialize();
        }
    }
}

unsafe fn capture_session(stop: &AtomicBool, bands: &SharedBands) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let mix_fmt = audio_client.GetMixFormat()?;
    let (sample_fmt, channels, sample_rate) = detect_format(mix_fmt);

    if matches!(sample_fmt, SampleFmt::Unsupported) || channels == 0 {
        CoTaskMemFree(Some(mix_fmt as *const _));
        return Ok(());
    }

    // 100 ms ring buffer (100ns units).
    let init_res = audio_client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK,
        1_000_000,
        0,
        mix_fmt,
        None,
    );
    CoTaskMemFree(Some(mix_fmt as *const _));
    init_res?;

    let capture: IAudioCaptureClient = audio_client.GetService()?;
    audio_client.Start()?;

    let mut splitter = BandSplitter::new(sample_rate);
    let mut mono_buf = Vec::<f32>::with_capacity(2048);
    let mut smoothed = [0.0f32; 4];

    while !stop.load(Ordering::Relaxed) {
        let mut saw_data = false;
        while let Ok(packet_frames) = capture.GetNextPacketSize() {
            if packet_frames == 0 || stop.load(Ordering::Relaxed) {
                break;
            }
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut frames_avail = 0u32;
            let mut flags = 0u32;
            if capture
                .GetBuffer(
                    &mut data_ptr,
                    &mut frames_avail,
                    &mut flags,
                    None,
                    None,
                )
                .is_err()
            {
                break;
            }

            saw_data = true;
            mono_buf.clear();
            let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();
            let n = frames_avail as usize;
            if !silent && n > 0 {
                let inv_ch = 1.0 / (channels as f32);
                match sample_fmt {
                    SampleFmt::Float32 => {
                        let slice = std::slice::from_raw_parts(
                            data_ptr as *const f32,
                            n.saturating_mul(channels),
                        );
                        for frame in slice.chunks_exact(channels) {
                            let mut sum = 0.0f32;
                            for &s in frame {
                                sum += s;
                            }
                            mono_buf.push(sum * inv_ch);
                        }
                    }
                    SampleFmt::Int16 => {
                        let slice = std::slice::from_raw_parts(
                            data_ptr as *const i16,
                            n.saturating_mul(channels),
                        );
                        for frame in slice.chunks_exact(channels) {
                            let mut sum = 0.0f32;
                            for &s in frame {
                                sum += s as f32 / 32768.0;
                            }
                            mono_buf.push(sum * inv_ch);
                        }
                    }
                    SampleFmt::Unsupported => {}
                }
            }

            let _ = capture.ReleaseBuffer(frames_avail);
            let target = if silent || mono_buf.is_empty() {
                [0.0; 4]
            } else {
                splitter.analyze_mono(&mono_buf)
            };
            smooth_bands(&mut smoothed, target);
            bands.store(smoothed);
        }

        if !saw_data {
            smooth_bands(&mut smoothed, [0.0; 4]);
            bands.store(smoothed);
        }
        thread::sleep(Duration::from_millis(16));
    }

    let _ = audio_client.Stop();
    Ok(())
}

/// Checks via `IAudioSessionManager2` + `IAudioMeterInformation` whether any other process
/// (e.g. Spotify, browser video, game) is actively outputting audio on the default render device.
pub fn is_other_app_playing_audio() -> bool {
    let self_pid = std::process::id();
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return false;
        };
        let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return false;
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return false;
        };
        let count = sessions.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else {
                continue;
            };
            if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                continue;
            }
            if let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() {
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                if pid == 0 || pid == self_pid {
                    continue;
                }
            }
            if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() {
                if meter.GetPeakValue().unwrap_or(0.0) > 0.015 {
                    return true;
                }
            }
        }
        false
    }
}

/// Computes smoothed wallpaper gain multiplier for automatic media ducking.
pub fn step_duck_gain(current: f32, other_playing: bool, dt_secs: f32) -> f32 {
    let target = if other_playing { 0.18 } else { 1.0 };
    let rate = if other_playing { 6.5 } else { 2.2 };
    let k = (1.0 - (-dt_secs.clamp(0.0, 0.25) * rate).exp()).clamp(0.0, 1.0);
    (current + (target - current) * k).clamp(0.18, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duck_gain_fades_down_fast_and_recovers_smoothly() {
        let mut g = 1.0f32;
        for _ in 0..10 {
            g = step_duck_gain(g, true, 0.1);
        }
        assert!(g < 0.25, "expected ducked gain near 0.18, got {g}");
        for _ in 0..20 {
            g = step_duck_gain(g, false, 0.1);
        }
        assert!(g > 0.95, "expected recovered gain near 1.0, got {g}");
    }

    #[test]
    fn band_splitter_separates_low_and_high_sine_waves() {
        let sr = 48_000.0f32;
        let low_wave: Vec<f32> = (0..4096)
            .map(|i| (std::f32::consts::TAU * 60.0 * (i as f32) / sr).sin() * 0.6)
            .collect();
        let hi_wave: Vec<f32> = (0..4096)
            .map(|i| (std::f32::consts::TAU * 6000.0 * (i as f32) / sr).sin() * 0.6)
            .collect();

        let mut sp_low = BandSplitter::new(sr);
        let b_low = sp_low.analyze_mono(&low_wave);
        assert!(b_low[0] > b_low[2] * 3.0, "expected bass dominance: {b_low:?}");

        let mut sp_hi = BandSplitter::new(sr);
        let b_hi = sp_hi.analyze_mono(&hi_wave);
        assert!(b_hi[2] > b_hi[0] * 3.0, "expected treble dominance: {b_hi:?}");
    }
}
