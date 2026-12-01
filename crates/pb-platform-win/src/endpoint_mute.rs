//! The PC's own speakers: read and set the mute and master volume of one audio output (render) endpoint.
//!
//! "Play PC audio on the phone" keeps the PC quiet while it runs. Everything here works on one endpoint by its id,
//! never "the default", so a restore after a change of default device still reaches the endpoint that was muted.
#![allow(unsafe_code)]

use windows::{
    core::PCWSTR,
    Win32::{
        Media::Audio::{
            eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDevice, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
        },
    },
};

/// One output endpoint and the controls on it.
pub struct Endpoint {
    id: String,
    vol: IAudioEndpointVolume,
}

#[derive(Debug)]
pub struct EndpointError(pub String);

impl std::fmt::Display for EndpointError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "audio endpoint: {}", self.0)
    }
}

impl std::error::Error for EndpointError {}

fn err(what: &str, e: windows::core::Error) -> EndpointError {
    EndpointError(format!("{what}: {e}"))
}

fn enumerator() -> Result<IMMDeviceEnumerator, EndpointError> {
    // SAFETY: COM on the calling thread; a thread that is already initialised (even in another apartment model)
    // is fine, the error is ignored.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| err("enumerator", e))
    }
}

fn open(device: &IMMDevice) -> Result<Endpoint, EndpointError> {
    // SAFETY: plain COM calls on a live device; the id string is freed after copying.
    unsafe {
        let pw = device.GetId().map_err(|e| err("id", e))?;
        let id = pw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pw.0 as *const _));
        let vol = device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .map_err(|e| err("volume control", e))?;
        Ok(Endpoint { id, vol })
    }
}

impl Endpoint {
    /// The default output (what the person hears now).
    pub fn default_render() -> Result<Self, EndpointError> {
        let en = enumerator()?;
        // SAFETY: COM call on a live enumerator.
        let d = unsafe { en.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|e| err("default output", e))?;
        open(&d)
    }

    /// A specific output by the id an earlier [`Endpoint::id`] returned.
    pub fn by_id(id: &str) -> Result<Self, EndpointError> {
        let en = enumerator()?;
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let d = unsafe { en.GetDevice(PCWSTR(wide.as_ptr())) }.map_err(|e| err("device", e))?;
        open(&d)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn muted(&self) -> Result<bool, EndpointError> {
        // SAFETY: COM call on a live interface.
        unsafe { self.vol.GetMute() }
            .map(|b| b.as_bool())
            .map_err(|e| err("get mute", e))
    }

    pub fn set_muted(&self, mute: bool) -> Result<(), EndpointError> {
        // SAFETY: COM call on a live interface; no event context.
        unsafe { self.vol.SetMute(mute, std::ptr::null()) }.map_err(|e| err("set mute", e))
    }

    /// Master volume, 0.0 to 1.0.
    pub fn volume(&self) -> Result<f32, EndpointError> {
        // SAFETY: COM call on a live interface.
        unsafe { self.vol.GetMasterVolumeLevelScalar() }.map_err(|e| err("get volume", e))
    }

    pub fn set_volume(&self, level: f32) -> Result<(), EndpointError> {
        // SAFETY: COM call on a live interface; no event context.
        unsafe {
            self.vol
                .SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())
        }
        .map_err(|e| err("set volume", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_capture::AudioCapture;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Puts the endpoint's mute and volume back, whatever happens.
    struct Restore<'a>(&'a Endpoint, bool, f32);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = self.0.set_volume(self.2);
            let _ = self.0.set_muted(self.1);
        }
    }

    /// Plays a quiet tone on the default output and returns the stream (kept alive by the caller).
    fn tone() -> cpal::Stream {
        let dev = cpal::default_host()
            .default_output_device()
            .expect("output");
        let cfg = dev.default_output_config().expect("config");
        let (rate, ch) = (cfg.sample_rate().0 as f32, cfg.channels() as usize);
        let mut t = 0f32;
        let stream = dev
            .build_output_stream(
                &cfg.config(),
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(ch) {
                        let v = (t * 440.0 * std::f32::consts::TAU / rate).sin() * 0.3;
                        t += 1.0;
                        for s in frame {
                            *s = v;
                        }
                    }
                },
                |e| eprintln!("tone error: {e}"),
                None,
            )
            .expect("build tone");
        stream.play().expect("play");
        stream
    }

    /// Peak of what WASAPI loopback delivers for two seconds, and how many frames came.
    fn loopback_peak() -> (i32, usize) {
        let peak = Arc::new(AtomicI32::new(0));
        let frames = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (p, f) = (peak.clone(), frames.clone());
        let cap = AudioCapture::start(
            move |x| {
                f.fetch_add(1, Ordering::SeqCst);
                let m = x
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i32::from(i16::from_le_bytes(*b)).abs())
                    .max()
                    .unwrap_or(0);
                p.fetch_max(m, Ordering::SeqCst);
            },
            |e| eprintln!("capture ended: {e}"),
        )
        .expect("loopback");
        std::thread::sleep(Duration::from_secs(2));
        cap.stop();
        (peak.load(Ordering::SeqCst), frames.load(Ordering::SeqCst))
    }

    /// M1 (Part 6): does WASAPI loopback still carry the sound when the output is muted or turned down?
    /// Plays a quiet tone at 5% master volume. Restores the mute and volume afterwards.
    /// Run in the desktop session: `cargo test -p pb-platform-win loopback_under_mute -- --ignored --nocapture`.
    #[test]
    #[ignore = "plays a quiet tone on the default output; run by hand"]
    fn loopback_under_mute() {
        let ep = Endpoint::default_render().expect("endpoint");
        let _restore = Restore(&ep, ep.muted().unwrap(), ep.volume().unwrap());
        ep.set_muted(false).unwrap();
        ep.set_volume(0.05).unwrap();
        let _tone = tone();
        std::thread::sleep(Duration::from_millis(500));
        let normal = loopback_peak();
        ep.set_muted(true).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let muted = loopback_peak();
        ep.set_muted(false).unwrap();
        ep.set_volume(0.0).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let zero = loopback_peak();
        ep.set_volume(0.05).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let again = loopback_peak();
        println!("M1 endpoint {}", ep.id());
        println!("M1 normal (5%)     peak {} frames {}", normal.0, normal.1);
        println!("M1 muted           peak {} frames {}", muted.0, muted.1);
        println!("M1 volume 0        peak {} frames {}", zero.0, zero.1);
        println!("M1 normal again    peak {} frames {}", again.0, again.1);
    }
}
