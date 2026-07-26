use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::env;
use std::error::Error;
use std::ffi::{c_char, c_void, CString};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

#[repr(C)]
struct VitsConfig {
    model: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}

#[repr(C)]
struct MatchaConfig {
    acoustic_model: *const c_char,
    vocoder: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}

#[repr(C)]
struct KokoroConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
    dict_dir: *const c_char,
    lexicon: *const c_char,
    lang: *const c_char,
}

#[repr(C)]
struct KittenConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
}

#[repr(C)]
struct ZipvoiceConfig {
    tokens: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    vocoder: *const c_char,
    data_dir: *const c_char,
    lexicon: *const c_char,
    feat_scale: f32,
    t_shift: f32,
    target_rms: f32,
    guidance_scale: f32,
}

#[repr(C)]
struct PocketConfig {
    lm_flow: *const c_char,
    lm_main: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    text_conditioner: *const c_char,
    vocab_json: *const c_char,
    token_scores_json: *const c_char,
    voice_embedding_cache_capacity: i32,
}

#[repr(C)]
struct SupertonicConfig {
    duration_predictor: *const c_char,
    text_encoder: *const c_char,
    vector_estimator: *const c_char,
    vocoder: *const c_char,
    tts_json: *const c_char,
    unicode_indexer: *const c_char,
    voice_style: *const c_char,
}

#[repr(C)]
struct ModelConfig {
    vits: VitsConfig,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    matcha: MatchaConfig,
    kokoro: KokoroConfig,
    kitten: KittenConfig,
    zipvoice: ZipvoiceConfig,
    pocket: PocketConfig,
    supertonic: SupertonicConfig,
}

#[repr(C)]
struct TtsConfig {
    model: ModelConfig,
    rule_fsts: *const c_char,
    max_num_sentences: i32,
    rule_fars: *const c_char,
    silence_scale: f32,
}

#[repr(C)]
struct GenerationConfig {
    silence_scale: f32,
    speed: f32,
    sid: i32,
    reference_audio: *const f32,
    reference_audio_len: i32,
    reference_sample_rate: i32,
    reference_text: *const c_char,
    num_steps: i32,
    extra: *const c_char,
}

#[repr(C)]
struct GeneratedAudio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}

enum SherpaOnnxOfflineTts {}

type ProgressCallback = unsafe extern "C" fn(*const f32, i32, f32, *mut c_void) -> i32;

extern "C" {
    fn SherpaOnnxCreateOfflineTts(config: *const TtsConfig) -> *const SherpaOnnxOfflineTts;
    fn SherpaOnnxDestroyOfflineTts(tts: *const SherpaOnnxOfflineTts);
    fn SherpaOnnxOfflineTtsSampleRate(tts: *const SherpaOnnxOfflineTts) -> i32;
    fn SherpaOnnxOfflineTtsGenerateWithConfig(
        tts: *const SherpaOnnxOfflineTts,
        text: *const c_char,
        config: *const GenerationConfig,
        callback: Option<ProgressCallback>,
        arg: *mut c_void,
    ) -> *const GeneratedAudio;
    fn SherpaOnnxDestroyOfflineTtsGeneratedAudio(audio: *const GeneratedAudio);
}

struct AudioQueue {
    samples: Mutex<VecDeque<f32>>,
    cancelled: Arc<AtomicBool>,
}

struct CallbackState {
    audio: Arc<AudioQueue>,
    input_rate: u32,
    output_rate: u32,
}

unsafe extern "C" fn receive_audio(
    samples: *const f32,
    count: i32,
    _progress: f32,
    argument: *mut c_void,
) -> i32 {
    let state = &*(argument as *const CallbackState);
    if state.audio.cancelled.load(Ordering::Acquire) {
        return 0;
    }
    let input = std::slice::from_raw_parts(samples, count.max(0) as usize);
    let output = resample_linear(input, state.input_rate, state.output_rate);
    state.audio.samples.lock().unwrap().extend(output);
    1
}

enum Control {
    Speak { text: String, sid: i32, speed: f32 },
    Quit,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("voice-dev-tts: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let model_dir = parse_model_dir()?;
    let strings = ModelStrings::new(&model_dir)?;
    let mut config: TtsConfig = unsafe { std::mem::zeroed() };
    config.model.num_threads = 2;
    config.model.provider = strings.provider.as_ptr();
    config.model.kokoro.model = strings.model.as_ptr();
    config.model.kokoro.voices = strings.voices.as_ptr();
    config.model.kokoro.tokens = strings.tokens.as_ptr();
    config.model.kokoro.data_dir = strings.data_dir.as_ptr();
    config.model.kokoro.length_scale = 1.0;
    config.model.kokoro.lexicon = strings.lexicon.as_ptr();
    config.max_num_sentences = 1;
    config.silence_scale = 0.2;

    let tts = unsafe { SherpaOnnxCreateOfflineTts(&config) };
    if tts.is_null() {
        return Err("could not create the Kokoro engine".into());
    }
    let input_rate = unsafe { SherpaOnnxOfflineTtsSampleRate(tts) } as u32;
    let cancelled = Arc::new(AtomicBool::new(false));
    let (audio, output_rate, _stream) = start_audio(Arc::clone(&cancelled))?;
    let callback_state = CallbackState {
        audio: Arc::clone(&audio),
        input_rate,
        output_rate,
    };
    let (sender, receiver) = mpsc::channel();
    spawn_control_reader(sender, Arc::clone(&cancelled));
    write_message(json!({"type": "ready", "sampleRate": input_rate}))?;

    while let Ok(control) = receiver.recv() {
        match control {
            Control::Quit => break,
            Control::Speak { text, sid, speed } => {
                cancelled.store(false, Ordering::Release);
                audio.samples.lock().unwrap().clear();
                let text = CString::new(text)?;
                let generation = GenerationConfig {
                    silence_scale: 0.2,
                    speed,
                    sid,
                    reference_audio: ptr::null(),
                    reference_audio_len: 0,
                    reference_sample_rate: 0,
                    reference_text: ptr::null(),
                    num_steps: 0,
                    extra: ptr::null(),
                };
                let generated = unsafe {
                    SherpaOnnxOfflineTtsGenerateWithConfig(
                        tts,
                        text.as_ptr(),
                        &generation,
                        Some(receive_audio),
                        &callback_state as *const CallbackState as *mut c_void,
                    )
                };
                if !generated.is_null() {
                    unsafe { SherpaOnnxDestroyOfflineTtsGeneratedAudio(generated) };
                }
                while !cancelled.load(Ordering::Acquire)
                    && !audio.samples.lock().unwrap().is_empty()
                {
                    thread::sleep(Duration::from_millis(10));
                }
                write_message(json!({
                    "type": "done",
                    "cancelled": cancelled.load(Ordering::Acquire)
                }))?;
            }
        }
    }
    unsafe { SherpaOnnxDestroyOfflineTts(tts) };
    Ok(())
}

struct ModelStrings {
    provider: CString,
    model: CString,
    voices: CString,
    tokens: CString,
    data_dir: CString,
    lexicon: CString,
}

impl ModelStrings {
    fn new(directory: &str) -> Result<Self, Box<dyn Error>> {
        let directory = Path::new(directory);
        let path = |name: &str| directory.join(name).to_string_lossy().into_owned();
        let model = ["model.int8.onnx", "model.onnx"]
            .into_iter()
            .map(|name| directory.join(name))
            .find(|candidate| candidate.is_file())
            .ok_or("model directory has neither model.int8.onnx nor model.onnx")?;
        Ok(Self {
            provider: CString::new("cpu")?,
            model: CString::new(model.to_string_lossy().as_bytes())?,
            voices: CString::new(path("voices.bin"))?,
            tokens: CString::new(path("tokens.txt"))?,
            data_dir: CString::new(path("espeak-ng-data"))?,
            lexicon: CString::new(format!(
                "{},{}",
                path("lexicon-us-en.txt"),
                path("lexicon-zh.txt")
            ))?,
        })
    }
}

fn parse_model_dir() -> Result<String, Box<dyn Error>> {
    let mut args = env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (Some("--model-dir"), Some(path)) => Ok(path),
        _ => Err("usage: voice-dev-tts --model-dir PATH".into()),
    }
}

fn spawn_control_reader(sender: mpsc::Sender<Control>, cancelled: Arc<AtomicBool>) {
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match value["type"].as_str() {
                Some("speak") => {
                    let _ = sender.send(Control::Speak {
                        text: value["text"].as_str().unwrap_or_default().to_owned(),
                        sid: value["sid"].as_i64().unwrap_or_default() as i32,
                        speed: value["speed"].as_f64().unwrap_or(1.0) as f32,
                    });
                }
                Some("cancel") => {
                    cancelled.store(true, Ordering::Release);
                }
                Some("quit") => {
                    let _ = sender.send(Control::Quit);
                    break;
                }
                _ => {}
            }
        }
    });
}

fn write_message(value: Value) -> io::Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &value)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn start_audio(cancelled: Arc<AtomicBool>) -> Result<(Arc<AudioQueue>, u32, Stream), Box<dyn Error>> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no default output device")?;
    let supported = device.default_output_config()?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = usize::from(config.channels);
    let sample_rate = config.sample_rate.0;
    let audio = Arc::new(AudioQueue {
        samples: Mutex::new(VecDeque::new()),
        cancelled,
    });
    let error = |error| eprintln!("output stream error: {error}");
    let stream = match sample_format {
        SampleFormat::F32 => {
            let audio = Arc::clone(&audio);
            device.build_output_stream(
                &config,
                move |data: &mut [f32], _| fill_output(data, channels, &audio, |v| v),
                error,
                None,
            )?
        }
        SampleFormat::I16 => {
            let audio = Arc::clone(&audio);
            device.build_output_stream(
                &config,
                move |data: &mut [i16], _| {
                    fill_output(data, channels, &audio, |v| {
                        (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
                    })
                },
                error,
                None,
            )?
        }
        SampleFormat::U16 => {
            let audio = Arc::clone(&audio);
            device.build_output_stream(
                &config,
                move |data: &mut [u16], _| {
                    fill_output(data, channels, &audio, |v| {
                        ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16
                    })
                },
                error,
                None,
            )?
        }
        format => return Err(format!("unsupported output sample format: {format:?}").into()),
    };
    stream.play()?;
    Ok((audio, sample_rate, stream))
}

fn fill_output<T: Copy>(
    data: &mut [T],
    channels: usize,
    audio: &AudioQueue,
    convert: impl Fn(f32) -> T,
) {
    let mut samples = audio.samples.lock().unwrap();
    if audio.cancelled.load(Ordering::Acquire) {
        samples.clear();
    }
    for frame in data.chunks_mut(channels) {
        let sample = samples.pop_front().unwrap_or_default();
        for output in frame {
            *output = convert(sample);
        }
    }
}

fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == to_rate {
        return input.to_vec();
    }
    let output_len = input.len() * to_rate as usize / from_rate as usize;
    let ratio = from_rate as f64 / to_rate as f64;
    (0..output_len)
        .map(|index| {
            let position = index as f64 * ratio;
            let lower = position.floor() as usize;
            let upper = (lower + 1).min(input.len() - 1);
            let fraction = (position - lower as f64) as f32;
            input[lower] * (1.0 - fraction) + input[upper] * fraction
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::resample_linear;

    #[test]
    fn resamples_streamed_audio() {
        assert_eq!(resample_linear(&[0.0; 24_000], 24_000, 48_000).len(), 48_000);
    }
}
