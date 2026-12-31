//! Records from the default microphone into a WAV file until its input ends, and prints how loud
//! it was. `recorder OUT.wav LONGEST_SECONDS`
#[cfg(target_os = "macos")]
fn main() {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::io::Read;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let arguments: Vec<String> = std::env::args().collect();
    let longest: f64 = arguments[2].parse().expect("the second argument is a number");
    let device = cpal::default_host().default_input_device().expect("no microphone was found");
    let config = device.default_input_config().expect("the microphone gave no format");
    let (rate, channels) = (config.sample_rate(), config.channels());
    let begun = Instant::now();
    let (send, heard) = mpsc::channel::<Vec<f32>>();
    let stream = device
        .build_input_stream(
            config.config(),
            move |samples: &[f32], _: &cpal::InputCallbackInfo| {
                let _ = send.send(samples.to_vec());
            },
            |error| eprintln!("microphone: {error}"),
            None,
        )
        .expect("the microphone could not be opened");
    stream.play().expect("the microphone could not be started");

    let (end, ended) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0; 1]);
        let _ = end.send(());
    });
    let mut samples: Vec<f32> = Vec::new();
    let mut first = None;
    let most = (longest * f64::from(rate) * f64::from(channels)) as usize;
    while samples.len() < most && ended.try_recv().is_err() {
        if let Ok(part) = heard.recv_timeout(Duration::from_millis(50)) {
            first.get_or_insert_with(|| begun.elapsed().as_millis());
            samples.extend(part);
        }
    }
    drop(stream);
    wav(&arguments[1], &samples, rate, channels);
    report(&samples, rate, channels, first.unwrap_or(0));
}

#[cfg(target_os = "macos")]
fn wav(path: &str, samples: &[f32], rate: u32, channels: u16) {
    let size = u32::try_from(samples.len() * 4).expect("a recording is short");
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend(3u16.to_le_bytes());
    file.extend(channels.to_le_bytes());
    file.extend(rate.to_le_bytes());
    file.extend((rate * u32::from(channels) * 4).to_le_bytes());
    file.extend((channels * 4).to_le_bytes());
    file.extend(32u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    std::fs::write(path, file).expect("the recording could not be saved");
}

/// Loudness in dBFS of each 50 ms, from the quietest to the loudest.
#[cfg(target_os = "macos")]
fn report(samples: &[f32], rate: u32, channels: u16, first: u128) {
    let part = (rate as usize / 20) * usize::from(channels);
    let mut levels: Vec<f32> = samples
        .chunks(part.max(1))
        .map(|chunk| {
            let power = chunk.iter().map(|sample| sample * sample).sum::<f32>() / chunk.len() as f32;
            10.0 * power.max(1e-12).log10()
        })
        .collect();
    levels.sort_by(f32::total_cmp);
    let at = |share: f32| levels.get((levels.len() as f32 * share) as usize).copied().unwrap_or(-120.0);
    let zeros = samples.iter().all(|sample| *sample == 0.0);
    println!(
        "{{\"rate\":{rate},\"channels\":{channels},\"seconds\":{:.1},\"all_zero\":{zeros},\"first_sound_ms\":{first},\"level_10\":{:.0},\"level_50\":{:.0},\"level_90\":{:.0}}}",
        samples.len() as f64 / f64::from(rate) / f64::from(channels), at(0.1), at(0.5), at(0.9)
    );
}

#[cfg(not(target_os = "macos"))]
fn main() {}
