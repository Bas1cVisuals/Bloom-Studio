//! Zero-crate headless native `.ogg` / `.mp3` / `.wav` audio player powered by
//! Windows Media Foundation (`SHCreateMemStream` -> `MFCreateMFByteStreamOnStream` -> `IMFMediaEngine`).
//! Streams directly from `scene.pkg` bytes in RAM — zero temp extraction, zero Chromium/WebView2.

use crate::pkg_engine::PkgArchive;
use anyhow::{anyhow, Context, Result};
use std::path::Path;
use windows::core::{implement, BSTR};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaEngine, IMFMediaEngineClassFactory, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
    MFCreateAttributes, MFCreateMFByteStreamOnStream, MF_MEDIA_ENGINE_CALLBACK,
    MF_MEDIA_ENGINE_EVENT_CANPLAY, MF_MEDIA_ENGINE_EVENT_ENDED, MF_MEDIA_ENGINE_EVENT_ERROR,
};
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::SHCreateMemStream;

#[allow(non_upper_case_globals)]
const CLSID_MFMediaEngineClassFactory: windows::core::GUID =
    windows::core::GUID::from_u128(0xb44392da_499b_446b_a4cb_005fead0e6d5);

#[implement(IMFMediaEngineNotify)]
struct AudioNotify;

impl IMFMediaEngineNotify_Impl for AudioNotify_Impl {
    fn EventNotify(
        &self,
        event: u32,
        _param1: usize,
        _param2: u32,
    ) -> windows::core::Result<()> {
        let _ = (
            MF_MEDIA_ENGINE_EVENT_CANPLAY,
            MF_MEDIA_ENGINE_EVENT_ENDED,
            MF_MEDIA_ENGINE_EVENT_ERROR,
            event,
        );
        Ok(())
    }
}

pub struct PkgAudioPlayer {
    engine: IMFMediaEngine,
    _notify: IMFMediaEngineNotify,
    _mem_stream: IStream,
    tracks: Vec<String>,
    track_idx: usize,
    muted: bool,
    volume: f32,
    paused: bool,
}

impl PkgAudioPlayer {
    pub fn open_from_pkg(pkg_path: &Path, muted: bool, volume: f32) -> Result<Option<Self>> {
        let mut arch = PkgArchive::open(pkg_path)?;
        let tracks = arch.music_entries();
        if tracks.is_empty() {
            return Ok(None);
        }
        let first = &tracks[0];
        let bytes = arch.read_entry(first)?;
        let (engine, notify, mem_stream) = create_audio_engine_from_bytes(&bytes, first)?;
        let player = Self {
            engine,
            _notify: notify,
            _mem_stream: mem_stream,
            tracks,
            track_idx: 0,
            muted,
            volume: clamp_vol(volume),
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
        let (engine, notify, mem_stream) = create_audio_engine_from_bytes(&bytes, &name)?;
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

        // Headless audio-only engine (flags = 0x1 = audio only).
        let engine = factory
            .CreateInstance(1, &attrs)
            .context("Create audio IMFMediaEngine failed")?;
        let _ = engine.SetLoop(true);
        let url_bstr = BSTR::from(format!("bloom-pkg-audio://{entry_name}"));
        let engine_ex: windows::Win32::Media::MediaFoundation::IMFMediaEngineEx =
            windows::core::Interface::cast(&engine)?;
        engine_ex
            .SetSourceFromByteStream(&byte_stream, &url_bstr)
            .context("SetSourceFromByteStream (.ogg) failed")?;
        Ok((engine, notify, mem_stream))
    }
}
