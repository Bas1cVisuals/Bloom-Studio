//! Zero-crate native audio engine for Wallpaper Engine `.pkg` archives:
//! - Background music loop streamed directly from RAM via `IMFMediaEngine`
//! - Short SFX / pluck entries (`< 50 KB`) pre-decoded once to 48 kHz stereo `f32` PCM
//!   via `IMFSourceReader` and mixed in ONE persistent WASAPI `IAudioRenderClient`
//!   ring-buffer thread (up to 12 simultaneous polyphonic voices, sleeps at 0% CPU when idle).

use crate::pkg_engine::PkgArchive;
use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{implement, BSTR};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaEngine, IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify,
    IMFMediaEngineNotify_Impl, IMFMediaType, IMFSourceReader, MFAudioFormat_Float,
    MFCreateAttributes, MFCreateMFByteStreamOnStream, MFCreateMediaType,
    MFCreateSourceReaderFromByteStream, MFMediaType_Audio, MF_MEDIA_ENGINE_CALLBACK,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READER_FIRST_AUDIO_STREAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IStream, CLSCTX_ALL,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Shell::SHCreateMemStream;

#[allow(non_upper_case_globals)]
const CLSID_MFMediaEngineClassFactory: windows::core::GUID =
    windows::core::GUID::from_u128(0xb44392da_499b_446b_a4cb_005fead0e6d5);

#[implement(IMFMediaEngineNotify)]
struct AudioNotify;

impl IMFMediaEngineNotify_Impl for AudioNotify_Impl {
    fn EventNotify(&self, _event: u32, _param1: usize, _param2: u32) -> windows::core::Result<()> {
        Ok(())
    }
}

const TARGET_SR: u32 = 48_000;
const MAX_PCM_VOICES: usize = 12;
const MAX_MF_FALLBACK_VOICES: usize = 3;
const MAX_DECODE_FRAMES: usize = (TARGET_SR as usize) * 8; // cap SFX samples at 8s

struct PcmSample {
    frames: Vec<[f32; 2]>, // stereo interleaved at TARGET_SR
}

struct ActiveVoice {
    sample_idx: usize,
    pos: f64,
    gain: f32,
}

struct MixerShared {
    samples: Vec<Arc<PcmSample>>,
    voices: Vec<ActiveVoice>,
    last_trigger: Vec<Instant>,
    muted: bool,
    volume: f32,
    paused: bool,
    shutdown: bool,
}

struct PcmMixerHandle {
    shared: Arc<(Mutex<MixerShared>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl PcmMixerHandle {
    fn start(samples: Vec<Arc<PcmSample>>, muted: bool, volume: f32) -> Self {
        let len = samples.len();
        let state = MixerShared {
            samples,
            voices: Vec::with_capacity(MAX_PCM_VOICES),
            last_trigger: vec![Instant::now() - Duration::from_secs(10); len],
            muted,
            volume,
            paused: false,
            shutdown: false,
        };
        let shared = Arc::new((Mutex::new(state), Condvar::new()));
        let shared_c = shared.clone();
        let thread = thread::Builder::new()
            .name("bloom-pkg-wasapi-sfx".into())
            .spawn(move || run_wasapi_mixer(shared_c))
            .ok();
        Self { shared, thread }
    }

    fn trigger(&self, idx: usize) {
        let (lock, cv) = &*self.shared;
        let Ok(mut st) = lock.lock() else { return };
        if st.muted || st.paused || st.volume <= 0.001 || st.samples.is_empty() {
            return;
        }
        let i = idx % st.samples.len();
        let now = Instant::now();
        if now.duration_since(st.last_trigger[i]) < Duration::from_millis(65) {
            return;
        }
        st.last_trigger[i] = now;
        if st.voices.len() >= MAX_PCM_VOICES {
            st.voices.remove(0);
        }
        st.voices.push(ActiveVoice {
            sample_idx: i,
            pos: 0.0,
            gain: 0.72,
        });
        cv.notify_one();
    }

    fn set_audio(&self, muted: bool, volume: f32) {
        let (lock, _) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.muted = muted;
            st.volume = volume;
        }
    }

    fn set_paused(&self, paused: bool) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.paused = paused;
            if !paused && !st.voices.is_empty() {
                cv.notify_one();
            }
        }
    }
}

impl Drop for PcmMixerHandle {
    fn drop(&mut self) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.shutdown = true;
            cv.notify_all();
        }
        if let Some(jh) = self.thread.take() {
            let _ = jh.join();
        }
    }
}

unsafe fn mix_format_is_float(pwfx: *const WAVEFORMATEX) -> Option<(usize, u32, bool)> {
    if pwfx.is_null() {
        return None;
    }
    let wf = &*pwfx;
    let ch = wf.nChannels.max(1) as usize;
    let sr = wf.nSamplesPerSec.max(8_000);
    let bits = wf.wBitsPerSample;
    let is_f32 = if wf.wFormatTag == 3 && bits == 32 {
        true
    } else if wf.wFormatTag == 1 && bits == 16 {
        false
    } else if wf.wFormatTag == 0xFFFE && wf.cbSize >= 22 {
        let ext = &*(pwfx as *const WAVEFORMATEXTENSIBLE);
        if ext.SubFormat.data1 == 3 && bits == 32 {
            true
        } else if ext.SubFormat.data1 == 1 && bits == 16 {
            false
        } else {
            return None;
        }
    } else {
        return None;
    };
    Some((ch, sr, is_f32))
}

fn run_wasapi_mixer(shared: Arc<(Mutex<MixerShared>, Condvar)>) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let _ = wasapi_mixer_loop(&shared);
        if com_ok {
            CoUninitialize();
        }
    }
}

unsafe fn wasapi_mixer_loop(
    shared: &Arc<(Mutex<MixerShared>, Condvar)>,
) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let mix_fmt = client.GetMixFormat()?;
    let Some((channels, device_sr, is_float)) = mix_format_is_float(mix_fmt) else {
        CoTaskMemFree(Some(mix_fmt as *const _));
        return Ok(());
    };
    // 40 ms shared ring buffer (100ns units).
    let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 400_000, 0, mix_fmt, None);
    CoTaskMemFree(Some(mix_fmt as *const _));
    init?;
    let buf_frames = client.GetBufferSize()?;
    let render: IAudioRenderClient = client.GetService()?;
    let mut started = false;
    let step = TARGET_SR as f64 / device_sr as f64;
    let mut mix_buf = vec![[0.0f32; 2]; buf_frames as usize];

    let (lock, cv) = &**shared;
    loop {
        {
            let mut st = lock.lock().unwrap();
            while !st.shutdown && (st.voices.is_empty() || st.paused) {
                if started {
                    let _ = client.Stop();
                    started = false;
                }
                st = cv.wait(st).unwrap();
            }
            if st.shutdown {
                break;
            }
        }
        if !started {
            let _ = client.Reset();
            let _ = client.Start();
            started = true;
        }

        let padding = client.GetCurrentPadding().unwrap_or(0);
        let avail = buf_frames.saturating_sub(padding);
        if avail == 0 {
            thread::sleep(Duration::from_millis(4));
            continue;
        }

        let n = avail as usize;
        for f in &mut mix_buf[..n] {
            *f = [0.0, 0.0];
        }
        let active_any = {
            let mut st = lock.lock().unwrap();
            let master = if st.muted || st.paused { 0.0 } else { st.volume };
            let MixerShared {
                samples, voices, ..
            } = &mut *st;
            let mut vi = 0usize;
            while vi < voices.len() {
                let voice = &mut voices[vi];
                let smp = &samples[voice.sample_idx].frames;
                let max_p = smp.len() as f64;
                if smp.is_empty() || voice.pos >= max_p {
                    voices.swap_remove(vi);
                    continue;
                }
                let g = voice.gain * master;
                for frame in &mut mix_buf[..n] {
                    let idx0 = voice.pos as usize;
                    if idx0 >= smp.len() {
                        break;
                    }
                    let frac = (voice.pos - idx0 as f64) as f32;
                    let s0 = smp[idx0];
                    let s1 = smp[(idx0 + 1).min(smp.len() - 1)];
                    frame[0] += (s0[0] + (s1[0] - s0[0]) * frac) * g;
                    frame[1] += (s0[1] + (s1[1] - s0[1]) * frac) * g;
                    voice.pos += step;
                }
                if voice.pos >= max_p {
                    voices.swap_remove(vi);
                } else {
                    vi += 1;
                }
            }
            !voices.is_empty()
        };

        if let Ok(ptr) = render.GetBuffer(avail) {
            if is_float {
                let out = std::slice::from_raw_parts_mut(ptr as *mut f32, n * channels);
                for (i, lr) in mix_buf[..n].iter().enumerate() {
                    let l = lr[0].clamp(-0.98, 0.98);
                    let r = lr[1].clamp(-0.98, 0.98);
                    let base = i * channels;
                    if channels == 1 {
                        out[base] = (l + r) * 0.5;
                    } else {
                        out[base] = l;
                        out[base + 1] = r;
                        for ch in 2..channels {
                            out[base + ch] = 0.0;
                        }
                    }
                }
            } else {
                let out = std::slice::from_raw_parts_mut(ptr as *mut i16, n * channels);
                for (i, lr) in mix_buf[..n].iter().enumerate() {
                    let l = (lr[0].clamp(-0.98, 0.98) * 32767.0) as i16;
                    let r = (lr[1].clamp(-0.98, 0.98) * 32767.0) as i16;
                    let base = i * channels;
                    if channels == 1 {
                        out[base] = ((l as i32 + r as i32) / 2) as i16;
                    } else {
                        out[base] = l;
                        out[base + 1] = r;
                        for ch in 2..channels {
                            out[base + ch] = 0;
                        }
                    }
                }
            }
            let flags = if active_any {
                0
            } else {
                AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
            };
            let _ = render.ReleaseBuffer(avail, flags);
        }
        thread::sleep(Duration::from_millis(6));
    }

    if started {
        let _ = client.Stop();
    }
    Ok(())
}

/// Decodes a short embedded `.ogg`/`.mp3`/`.wav` buffer once into stereo `f32` PCM at `TARGET_SR`
/// using Windows Media Foundation `IMFSourceReader` (zero external crates).
fn decode_sfx_to_pcm(bytes: &[u8]) -> Result<PcmSample> {
    unsafe {
        let mem_stream: IStream =
            SHCreateMemStream(Some(bytes)).ok_or_else(|| anyhow!("SHCreateMemStream failed"))?;
        let byte_stream = MFCreateMFByteStreamOnStream(&mem_stream)?;
        let reader: IMFSourceReader = MFCreateSourceReaderFromByteStream(&byte_stream, None)?;
        let stream_idx = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

        let out_type: IMFMediaType = MFCreateMediaType()?;
        out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        out_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
        out_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
        out_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        out_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, TARGET_SR)?;
        reader.SetCurrentMediaType(stream_idx, None, &out_type)?;

        let mut frames: Vec<[f32; 2]> = Vec::new();
        while frames.len() < MAX_DECODE_FRAMES {
            let mut flags = 0u32;
            let mut sample = None;
            reader.ReadSample(stream_idx, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                break;
            }
            let Some(sample) = sample else { continue };
            let buf = sample.ConvertToContiguousBuffer()?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len = 0u32;
            buf.Lock(&mut ptr, None, Some(&mut len))?;
            let f_count = (len as usize) / 8; // stereo f32
            if f_count > 0 && !ptr.is_null() {
                let slice = std::slice::from_raw_parts(ptr as *const f32, f_count * 2);
                let take = f_count.min(MAX_DECODE_FRAMES - frames.len());
                for pair in slice[..take * 2].as_chunks::<2>().0 {
                    frames.push(*pair);
                }
            }
            let _ = buf.Unlock();
        }
        if frames.is_empty() {
            return Err(anyhow!("Decoded 0 PCM frames"));
        }
        Ok(PcmSample { frames })
    }
}

// Fallback off-thread IMFMediaEngine SFX pool used only if a codec declines IMFSourceReader.
struct FallbackVoice {
    engine: IMFMediaEngine,
    _notify: IMFMediaEngineNotify,
    _mem_stream: IStream,
    started_at: Instant,
}

enum FallbackCmd {
    Play(usize),
    SetAudio { muted: bool, volume: f32 },
    SetPaused(bool),
    Shutdown,
}

fn spawn_mf_fallback_worker(
    pluck_data: Vec<(String, Vec<u8>)>,
    initial_muted: bool,
    initial_volume: f32,
) -> (Sender<FallbackCmd>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<FallbackCmd>();
    let handle = thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let mut voices: Vec<FallbackVoice> = Vec::with_capacity(MAX_MF_FALLBACK_VOICES);
        let mut last_at = vec![Instant::now() - Duration::from_secs(10); pluck_data.len()];
        let mut muted = initial_muted;
        let mut volume = initial_volume;
        let mut paused = false;

        while let Ok(cmd) = rx.recv() {
            match cmd {
                FallbackCmd::Shutdown => break,
                FallbackCmd::SetAudio {
                    muted: m,
                    volume: v,
                } => {
                    muted = m;
                    volume = v;
                    let gain = if muted {
                        0.0
                    } else {
                        (volume * 0.72).clamp(0.0, 1.0) as f64
                    };
                    unsafe {
                        for voice in &voices {
                            let _ = voice.engine.SetMuted(muted);
                            let _ = voice.engine.SetVolume(gain);
                        }
                    }
                }
                FallbackCmd::SetPaused(p) => {
                    paused = p;
                    if paused {
                        unsafe {
                            for voice in &voices {
                                let _ = voice.engine.Pause();
                            }
                        }
                    }
                }
                FallbackCmd::Play(idx) => {
                    if muted || paused || volume <= 0.001 || pluck_data.is_empty() {
                        continue;
                    }
                    let i = idx % pluck_data.len();
                    let now = Instant::now();
                    if now.duration_since(last_at[i]) < Duration::from_millis(180) {
                        continue;
                    }
                    last_at[i] = now;
                    voices.retain(|v| {
                        let keep = now.duration_since(v.started_at) < Duration::from_millis(2400);
                        if !keep {
                            unsafe {
                                let _ = v.engine.Shutdown();
                            }
                        }
                        keep
                    });
                    if voices.len() >= MAX_MF_FALLBACK_VOICES {
                        let oldest = voices.remove(0);
                        unsafe {
                            let _ = oldest.engine.Shutdown();
                        }
                    }
                    let (ref name, ref bytes) = pluck_data[i];
                    if let Ok((engine, notify, mem_stream)) =
                        create_audio_engine_from_bytes(bytes, name, false)
                    {
                        unsafe {
                            let _ = engine.SetMuted(false);
                            let _ = engine.SetVolume((volume * 0.72).clamp(0.0, 1.0) as f64);
                            let _ = engine.Play();
                        }
                        voices.push(FallbackVoice {
                            engine,
                            _notify: notify,
                            _mem_stream: mem_stream,
                            started_at: now,
                        });
                    }
                }
            }
        }
        unsafe {
            for v in voices.drain(..) {
                let _ = v.engine.Shutdown();
            }
            CoUninitialize();
        }
    });
    (tx, handle)
}

enum SfxBackend {
    None,
    WasapiPcm(PcmMixerHandle),
    MfFallback {
        tx: Sender<FallbackCmd>,
        thread: Option<JoinHandle<()>>,
    },
}

pub struct PkgAudioPlayer {
    engine: IMFMediaEngine,
    _notify: IMFMediaEngineNotify,
    _mem_stream: IStream,
    tracks: Vec<String>,
    track_idx: usize,
    pluck_count: usize,
    sfx: SfxBackend,
    muted: bool,
    volume: f32,
    paused: bool,
}

impl PkgAudioPlayer {
    pub fn open_from_pkg(pkg_path: &Path, muted: bool, volume: f32) -> Result<Option<Self>> {
        let mut arch = PkgArchive::open(pkg_path)?;
        let tracks = arch.music_entries();
        let pluck_entries = arch.pluck_entries();
        if tracks.is_empty() {
            return Ok(None);
        }
        let first = &tracks[0];
        let bytes = arch.read_entry(first)?;
        let (engine, notify, mem_stream) = create_audio_engine_from_bytes(&bytes, first, true)?;
        let mut raw_plucks = Vec::with_capacity(pluck_entries.len().min(32));
        for pe in pluck_entries.into_iter().take(32) {
            if let Ok(b) = arch.read_entry(&pe) {
                raw_plucks.push((pe, b));
            }
        }
        let clean_vol = clamp_vol(volume);
        let pluck_count = raw_plucks.len();
        let sfx = if pluck_count == 0 {
            SfxBackend::None
        } else {
            let mut decoded = Vec::with_capacity(pluck_count);
            for (_, b) in &raw_plucks {
                if let Ok(pcm) = decode_sfx_to_pcm(b) {
                    decoded.push(Arc::new(pcm));
                }
            }
            if decoded.len() == pluck_count || decoded.len() * 2 >= pluck_count {
                SfxBackend::WasapiPcm(PcmMixerHandle::start(decoded, muted, clean_vol))
            } else {
                let (tx, jh) = spawn_mf_fallback_worker(raw_plucks, muted, clean_vol);
                SfxBackend::MfFallback {
                    tx,
                    thread: Some(jh),
                }
            }
        };
        let player = Self {
            engine,
            _notify: notify,
            _mem_stream: mem_stream,
            tracks,
            track_idx: 0,
            pluck_count,
            sfx,
            muted,
            volume: clean_vol,
            paused: false,
        };
        player.apply_audio();
        unsafe {
            let _ = player.engine.Play();
        }
        Ok(Some(player))
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    pub fn pluck_count(&self) -> usize {
        self.pluck_count
    }

    /// Triggers an instant polyphonic `.pkg` SFX voice (WASAPI PCM ring buffer when decoded).
    pub fn trigger_pluck(&mut self, index: usize) {
        if self.muted || self.paused || self.volume <= 0.001 || self.pluck_count == 0 {
            return;
        }
        match &self.sfx {
            SfxBackend::WasapiPcm(m) => m.trigger(index),
            SfxBackend::MfFallback { tx, .. } => {
                let _ = tx.send(FallbackCmd::Play(index));
            }
            SfxBackend::None => {}
        }
    }

    pub fn set_audio(&mut self, muted: bool, volume: f32) {
        self.muted = muted;
        self.volume = clamp_vol(volume);
        self.apply_audio();
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        match &self.sfx {
            SfxBackend::WasapiPcm(m) => m.set_paused(paused),
            SfxBackend::MfFallback { tx, .. } => {
                let _ = tx.send(FallbackCmd::SetPaused(paused));
            }
            SfxBackend::None => {}
        }
        unsafe {
            if paused {
                let _ = self.engine.Pause();
            } else {
                let _ = self.engine.Play();
            }
        }
    }

    pub fn cycle_track(&mut self, pkg_path: &Path) -> Result<String> {
        if self.tracks.is_empty() {
            return Err(anyhow!("No audio tracks in package."));
        }
        let next = (self.track_idx + 1) % self.tracks.len();
        let mut arch = PkgArchive::open(pkg_path)?;
        let name = self.tracks[next].clone();
        let bytes = arch.read_entry(&name)?;
        let (engine, notify, mem_stream) = create_audio_engine_from_bytes(&bytes, &name, true)?;
        unsafe {
            let _ = self.engine.Shutdown();
        }
        self.engine = engine;
        self._notify = notify;
        self._mem_stream = mem_stream;
        self.track_idx = next;
        self.apply_audio();
        if !self.paused {
            unsafe {
                let _ = self.engine.Play();
            }
        }
        Ok(name)
    }

    fn apply_audio(&self) {
        match &self.sfx {
            SfxBackend::WasapiPcm(m) => m.set_audio(self.muted, self.volume),
            SfxBackend::MfFallback { tx, .. } => {
                let _ = tx.send(FallbackCmd::SetAudio {
                    muted: self.muted,
                    volume: self.volume,
                });
            }
            SfxBackend::None => {}
        }
        unsafe {
            let _ = self.engine.SetMuted(self.muted);
            let _ = self
                .engine
                .SetVolume(if self.muted { 0.0 } else { self.volume as f64 });
        }
    }
}

impl Drop for PkgAudioPlayer {
    fn drop(&mut self) {
        if let SfxBackend::MfFallback { tx, thread } = &mut self.sfx {
            let _ = tx.send(FallbackCmd::Shutdown);
            if let Some(jh) = thread.take() {
                let _ = jh.join();
            }
        }
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}

fn clamp_vol(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.4
    }
}

fn create_audio_engine_from_bytes(
    bytes: &[u8],
    entry_name: &str,
    loop_track: bool,
) -> Result<(IMFMediaEngine, IMFMediaEngineNotify, IStream)> {
    unsafe {
        let mem_stream: IStream = SHCreateMemStream(Some(bytes))
            .ok_or_else(|| anyhow!("SHCreateMemStream failed for {entry_name}"))?;
        let byte_stream = MFCreateMFByteStreamOnStream(&mem_stream)
            .context("MFCreateMFByteStreamOnStream failed")?;
        let factory: IMFMediaEngineClassFactory =
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
                .context("Create MFMediaEngineClassFactory failed")?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.context("MFCreateAttributes returned None")?;
        let notify: IMFMediaEngineNotify = AudioNotify.into();
        attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;

        let engine = factory
            .CreateInstance(1, &attrs)
            .context("Create audio IMFMediaEngine failed")?;
        let _ = engine.SetLoop(loop_track);
        let url_bstr = BSTR::from(format!("bloom-pkg-audio://{entry_name}"));
        let engine_ex: IMFMediaEngineEx = windows::core::Interface::cast(&engine)?;
        engine_ex
            .SetSourceFromByteStream(&byte_stream, &url_bstr)
            .context("SetSourceFromByteStream (.ogg) failed")?;
        Ok((engine, notify, mem_stream))
    }
}
