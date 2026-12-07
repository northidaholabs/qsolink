//! Speaker and microphone at EchoLink's 8 kHz mono, through GStreamer (PipeWire, PulseAudio
//! or ALSA, whichever the desktop uses). The microphone only runs while transmitting.

use gst::prelude::*;
use std::sync::{Arc, Mutex};

const CAPS: &str = "audio/x-raw,format=S16LE,rate=8000,channels=1,layout=interleaved";

pub struct AudioIo {
    playback: Option<(gst::Pipeline, gst_app::AppSrc)>,
    capture: Option<(gst::Pipeline, Arc<Mutex<CaptureState>>)>,
    last_play: std::time::Instant,
}

struct CaptureState {
    pending: Vec<i16>,
    on_block: Box<dyn Fn(Vec<i16>) + Send>,
}

fn peak(samples: &[i16]) -> f32 {
    samples.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0) as f32 / 32768.0
}

impl AudioIo {
    pub fn new() -> AudioIo {
        AudioIo { playback: None, capture: None, last_play: std::time::Instant::now() }
    }

    fn start_playback(&mut self) -> Option<()> {
        if self.playback.is_some() {
            return Some(());
        }
        let desc = format!(
            "appsrc name=src is-live=true do-timestamp=true format=time caps={CAPS} ! queue ! audioconvert ! audioresample ! autoaudiosink"
        );
        let pipeline = gst::parse::launch(&desc).ok()?.downcast::<gst::Pipeline>().ok()?;
        let src = pipeline.by_name("src")?.downcast::<gst_app::AppSrc>().ok()?;
        pipeline.set_state(gst::State::Playing).ok()?;
        self.playback = Some((pipeline, src));
        Some(())
    }

    /// Play received audio. Returns its peak level, 0...1.
    pub fn play(&mut self, samples: &[i16]) -> f32 {
        if self.start_playback().is_none() {
            return 0.0;
        }
        let Some((_, src)) = &self.playback else { return 0.0 };
        let push = |s: &[i16]| {
            let bytes: Vec<u8> = s.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = src.push_buffer(gst::Buffer::from_slice(bytes));
        };
        if self.last_play.elapsed().as_millis() > 300 {
            // Start of an over: a short cushion so network jitter does not chop the audio.
            push(&[0i16; 960]);
        }
        self.last_play = std::time::Instant::now();
        push(samples);
        peak(samples)
    }

    pub fn stop_playback(&mut self) {
        if let Some((pipeline, _)) = self.playback.take() {
            let _ = pipeline.set_state(gst::State::Null);
        }
    }

    /// Start the microphone and deliver 640-sample blocks (one voice packet each) plus their
    /// peak level, on a GStreamer thread.
    pub fn start_capture(&mut self, on_block: impl Fn(Vec<i16>) + Send + 'static, on_level: impl Fn(f32) + Send + 'static) -> Result<(), String> {
        self.stop_capture();
        let desc = format!("autoaudiosrc ! audioconvert ! audioresample ! {CAPS} ! appsink name=sink max-buffers=50 drop=true");
        let pipeline = gst::parse::launch(&desc)
            .map_err(|e| e.to_string())?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "not a pipeline".to_string())?;
        let sink = pipeline
            .by_name("sink")
            .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
            .ok_or("no appsink")?;
        let state = Arc::new(Mutex::new(CaptureState { pending: Vec::new(), on_block: Box::new(on_block) }));
        let shared = state.clone();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let map = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                    let samples: Vec<i16> = map.as_slice().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                    on_level(peak(&samples));
                    let mut st = shared.lock().unwrap();
                    st.pending.extend_from_slice(&samples);
                    while st.pending.len() >= 640 {
                        let block: Vec<i16> = st.pending.drain(..640).collect();
                        (st.on_block)(block);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        self.capture = Some((pipeline, state));
        Ok(())
    }

    /// Stop the microphone and send whatever is left, padded with silence.
    pub fn stop_capture(&mut self) {
        if let Some((pipeline, state)) = self.capture.take() {
            let _ = pipeline.set_state(gst::State::Null);
            let mut st = state.lock().unwrap();
            if !st.pending.is_empty() {
                let mut block = std::mem::take(&mut st.pending);
                block.resize(640, 0);
                (st.on_block)(block);
            }
        }
    }
}
