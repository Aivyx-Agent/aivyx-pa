//! This machine's microphone (`cpal`) and speaker (`rodio`, on `cpal`).
//!
//! On Linux both go through ALSA; a PipeWire-only machine needs its ALSA
//! plugin (`pipewire-alsa`).

use std::num::NonZero;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::asr::{downmix_to_mono, resample_to_16k};
use crate::channel::VoiceChannelConfig;
use crate::session::{AudioDevices, Heard, Mic, Speaker};
use crate::silence_detector::{SilenceDetector, VoiceVadConfig};
use crate::tts::TtsAudio;

/// The devices named in `[voice]`, or the system's defaults.
pub struct SystemAudio<'a> {
    config: &'a VoiceChannelConfig,
}

impl<'a> SystemAudio<'a> {
    pub fn new(config: &'a VoiceChannelConfig) -> Self {
        SystemAudio { config }
    }
}

impl AudioDevices for SystemAudio<'_> {
    fn record(&self) -> Result<Box<dyn Mic>, String> {
        let host = cpal::default_host();
        let device = match self.config.input_device.as_deref() {
            Some(name) => named(name, host.input_devices().map_err(|e| e.to_string())?)?,
            None => host.default_input_device().ok_or("there is no default microphone")?,
        };
        Ok(Box::new(SystemMic::start(&device, &self.config.vad)?))
    }

    fn speaker(&self) -> Result<Box<dyn Speaker>, String> {
        let sink = match self.config.output_device.as_deref() {
            Some(name) => {
                let devices = cpal::default_host().output_devices().map_err(|e| e.to_string())?;
                rodio::DeviceSinkBuilder::from_device(named(name, devices)?)
                    .and_then(|builder| builder.open_stream())
            }
            None => rodio::DeviceSinkBuilder::open_default_sink(),
        };
        let mut sink = sink.map_err(|e| e.to_string())?;
        sink.log_on_drop(false);
        let player = rodio::Player::connect_new(sink.mixer());
        Ok(Box::new(SystemSpeaker { player, _sink: sink }))
    }
}

/// The device called `name`; when there is none, what there is instead.
fn named(name: &str, devices: impl Iterator<Item = cpal::Device>) -> Result<cpal::Device, String> {
    let named = devices.filter_map(|d| Some((d.description().ok()?.name().to_string(), d)));
    pick(name, named)
}

fn pick<D>(name: &str, devices: impl Iterator<Item = (String, D)>) -> Result<D, String> {
    let mut others = Vec::new();
    for (n, device) in devices {
        if n == name {
            return Ok(device);
        }
        if !others.contains(&n) {
            others.push(n);
        }
    }
    Err(format!("there is no device called {name:?}; there is: {}", others.join(", ")))
}

/// What the audio thread has heard: mono, at the device's rate.
struct Recording {
    samples: Vec<f32>,
    detector: SilenceDetector,
}

impl Recording {
    /// `data` is interleaved. It is mixed down first: counted as it comes, a
    /// stereo microphone's second would pass for two.
    fn add(&mut self, data: &[f32], channels: u16) {
        let mono = downmix_to_mono(data, channels);
        self.detector.observe(&mono);
        self.samples.extend(mono);
    }

    fn heard(&self) -> Heard {
        Heard {
            total: self.detector.total_recorded(),
            speech: self.detector.speech(),
            silence: self.detector.silence_dwell(),
        }
    }
}

struct SystemMic {
    stream: cpal::Stream,
    recording: Arc<Mutex<Recording>>,
    /// The device's own word for what stopped it (unplugged, taken).
    failure: Arc<Mutex<Option<String>>>,
    name: String,
    rate: u32,
}

impl SystemMic {
    fn start(device: &cpal::Device, vad: &VoiceVadConfig) -> Result<Self, String> {
        let config = device.default_input_config().map_err(|e| e.to_string())?;
        let rate = config.sample_rate();
        let recording = Arc::new(Mutex::new(Recording {
            samples: Vec::new(),
            detector: SilenceDetector::new(vad.to_silence_detector_config(rate)),
        }));
        let failure = Arc::new(Mutex::new(None));
        let format = config.sample_format();
        let config: cpal::StreamConfig = config.into();
        let (into, failed) = (Arc::clone(&recording), Arc::clone(&failure));
        let stream = match format {
            SampleFormat::I8 => stream::<i8>(device, config, into, failed),
            SampleFormat::I16 => stream::<i16>(device, config, into, failed),
            SampleFormat::I24 => stream::<cpal::I24>(device, config, into, failed),
            SampleFormat::I32 => stream::<i32>(device, config, into, failed),
            SampleFormat::U8 => stream::<u8>(device, config, into, failed),
            SampleFormat::U16 => stream::<u16>(device, config, into, failed),
            SampleFormat::U32 => stream::<u32>(device, config, into, failed),
            SampleFormat::F32 => stream::<f32>(device, config, into, failed),
            SampleFormat::F64 => stream::<f64>(device, config, into, failed),
            other => return Err(format!("its sample format ({other}) isn't supported")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        let name = device.description().map(|d| d.name().to_string()).unwrap_or_default();
        Ok(SystemMic { stream, recording, failure, name, rate })
    }
}

fn stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    recording: Arc<Mutex<Recording>>,
    failure: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels;
    device
        .build_input_stream(
            &config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let data: Vec<f32> = data.iter().map(|&s| f32::from_sample_(s)).collect();
                if let Ok(mut recording) = recording.lock() {
                    recording.add(&data, channels);
                }
            },
            move |e| {
                if let Ok(mut failure) = failure.lock() {
                    failure.get_or_insert(e.to_string());
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

impl Mic for SystemMic {
    fn describe(&self) -> String {
        format!("{} ({} Hz)", self.name, self.rate)
    }

    fn heard(&self) -> Heard {
        self.recording.lock().map(|r| r.heard()).unwrap_or_default()
    }

    fn finish(self: Box<Self>) -> Result<Vec<f32>, String> {
        let SystemMic { stream, recording, failure, rate, .. } = *self;
        drop(stream);
        let samples = recording.lock().map(|mut r| std::mem::take(&mut r.samples)).unwrap_or_default();
        match failure.lock().ok().and_then(|mut f| f.take()) {
            Some(why) if samples.is_empty() => Err(why),
            _ => Ok(resample_to_16k(&samples, rate)),
        }
    }
}

struct SystemSpeaker {
    player: rodio::Player,
    /// Keeps the device open; dropping it silences it.
    _sink: rodio::MixerDeviceSink,
}

impl Speaker for SystemSpeaker {
    fn play(&self, audio: &TtsAudio) -> Result<(), String> {
        let rate = NonZero::new(audio.sample_rate).ok_or("the speech has no sample rate")?;
        self.player.append(rodio::buffer::SamplesBuffer::new(NonZero::<u16>::MIN, rate, audio.samples.clone()));
        Ok(())
    }

    fn is_idle(&self) -> bool {
        self.player.empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stereo_microphone_is_not_timed_twice_as_fast() {
        let detector = SilenceDetector::new(VoiceVadConfig::default().to_silence_detector_config(48_000));
        let mut recording = Recording { samples: Vec::new(), detector };
        // One second of loud stereo, then one of silence.
        recording.add(&vec![0.5; 96_000], 2);
        recording.add(&vec![0.0; 96_000], 2);
        let heard = recording.heard();
        for (what, time) in [("total", heard.total.as_secs_f32() / 2.0), ("speech", heard.speech.as_secs_f32()), ("silence", heard.silence.as_secs_f32())] {
            assert!((time - 1.0).abs() < 0.05, "{what}: {heard:?}");
        }
        assert_eq!(recording.samples.len(), 96_000);
    }

    #[test]
    fn a_device_is_found_by_name_and_a_wrong_name_lists_them() {
        let devices = || [("Mic", 1), ("USB", 2), ("USB", 3)].into_iter().map(|(n, d)| (n.to_string(), d));
        assert_eq!(pick("USB", devices()), Ok(2));
        assert_eq!(pick("usb", devices()).unwrap_err(), "there is no device called \"usb\"; there is: Mic, USB");
    }
}
