use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use std::collections::VecDeque;
use std::env;
use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const TARGET_SAMPLE_RATE: u32 = 16_000;
const PRE_ROLL_MS: u64 = 350;
const DEFAULT_SILENCE_MS: u64 = 900;
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_THRESHOLD: f32 = 0.012;

struct Options {
    output: PathBuf,
    silence: Duration,
    timeout: Duration,
    threshold: f32,
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2),
        Err(error) => {
            eprintln!("voice-dev-capture: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, Box<dyn Error>> {
    let options = parse_options()?;
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or("no default input device")?;
    let supported = device.default_input_config()?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = usize::from(config.channels);
    let sample_rate = config.sample_rate.0;
    let (sender, receiver) = mpsc::channel::<Vec<f32>>();
    let error_callback = |error| eprintln!("audio stream error: {error}");

    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| send_mono(data, channels, &sender, |sample| sample),
            error_callback,
            None,
        )?,
        SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                send_mono(data, channels, &sender, |sample| {
                    sample as f32 / i16::MAX as f32
                })
            },
            error_callback,
            None,
        )?,
        SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                send_mono(data, channels, &sender, |sample| {
                    (sample as f32 / u16::MAX as f32) * 2.0 - 1.0
                })
            },
            error_callback,
            None,
        )?,
        format => return Err(format!("unsupported input sample format: {format:?}").into()),
    };

    eprintln!(
        "device={} rate={} channels={}",
        device.name()?,
        sample_rate,
        channels
    );
    stream.play()?;
    let samples = capture_utterance(&receiver, sample_rate, &options)?;
    drop(stream);
    let Some(samples) = samples else {
        return Ok(false);
    };
    let samples = resample_linear(&samples, sample_rate, TARGET_SAMPLE_RATE);
    write_wav(&options.output, &samples)?;
    eprintln!(
        "captured_ms={}",
        samples.len() as u64 * 1_000 / TARGET_SAMPLE_RATE as u64
    );
    Ok(true)
}

fn parse_options() -> Result<Options, Box<dyn Error>> {
    let mut output = None;
    let mut silence_ms = DEFAULT_SILENCE_MS;
    let mut timeout_ms = DEFAULT_TIMEOUT_MS;
    let mut threshold = DEFAULT_THRESHOLD;
    let mut args = env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--output" => {
                output = Some(PathBuf::from(
                    args.next().ok_or("--output requires a path")?,
                ))
            }
            "--silence-ms" => {
                silence_ms = args
                    .next()
                    .ok_or("--silence-ms requires a value")?
                    .parse()?
            }
            "--timeout-ms" => {
                timeout_ms = args
                    .next()
                    .ok_or("--timeout-ms requires a value")?
                    .parse()?
            }
            "--threshold" => {
                threshold = args.next().ok_or("--threshold requires a value")?.parse()?
            }
            "--help" | "-h" => {
                println!("voice-dev-capture --output PATH [--silence-ms 900] [--timeout-ms 30000] [--threshold 0.012]");
                std::process::exit(0);
            }
            value => return Err(format!("unknown argument: {value}").into()),
        }
    }
    Ok(Options {
        output: output.ok_or("--output is required")?,
        silence: Duration::from_millis(silence_ms),
        timeout: Duration::from_millis(timeout_ms),
        threshold,
    })
}

fn send_mono<T: Copy>(
    data: &[T],
    channels: usize,
    sender: &Sender<Vec<f32>>,
    convert: impl Fn(T) -> f32,
) {
    let mono = data
        .chunks(channels)
        .map(|frame| frame.iter().copied().map(&convert).sum::<f32>() / channels as f32)
        .collect();
    let _ = sender.send(mono);
}

fn capture_utterance(
    receiver: &Receiver<Vec<f32>>,
    sample_rate: u32,
    options: &Options,
) -> Result<Option<Vec<f32>>, Box<dyn Error>> {
    let started_at = Instant::now();
    let pre_roll_len = sample_rate as usize * PRE_ROLL_MS as usize / 1_000;
    let max_len = (sample_rate as f32 * options.timeout.as_secs_f32()) as usize;
    let mut pre_roll = VecDeque::with_capacity(pre_roll_len);
    let mut utterance = Vec::new();
    let mut speech_started = false;
    let mut last_voice = Instant::now();

    while started_at.elapsed() < options.timeout {
        let chunk = receiver.recv_timeout(Duration::from_millis(250))?;
        let rms = (chunk.iter().map(|sample| sample * sample).sum::<f32>()
            / chunk.len().max(1) as f32)
            .sqrt();
        let voiced = rms >= options.threshold;

        if !speech_started {
            for sample in chunk.iter().copied() {
                if pre_roll.len() == pre_roll_len {
                    pre_roll.pop_front();
                }
                pre_roll.push_back(sample);
            }
            if voiced {
                speech_started = true;
                last_voice = Instant::now();
                utterance.extend(pre_roll.drain(..));
                println!("speech_started");
                io::stdout().flush()?;
            }
            continue;
        }

        utterance.extend_from_slice(&chunk);
        if voiced {
            last_voice = Instant::now();
        } else if last_voice.elapsed() >= options.silence {
            break;
        }
        if utterance.len() >= max_len {
            break;
        }
    }

    Ok(speech_started.then_some(utterance))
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

fn write_wav(path: &PathBuf, samples: &[f32]) -> Result<(), Box<dyn Error>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for sample in samples {
        writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::resample_linear;

    #[test]
    fn resamples_to_sixteen_kilohertz() {
        let input = vec![0.0; 48_000];
        assert_eq!(resample_linear(&input, 48_000, 16_000).len(), 16_000);
    }
}
