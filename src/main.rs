use sdl2::audio::{AudioCallback, AudioDevice, AudioSpecDesired};
use sdl2::event::Event;
use sdl2::keyboard::Keycode;
use sdl2::pixels::Color;
use sdl2::rect::Rect;
use std::sync::{Arc, Mutex};
use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::f32::consts::PI;
use std::time::Instant;

const SCREEN_WIDTH: u32 = 640;
const SCREEN_HEIGHT: u32 = 480;
const SAMPLE_RATE: i32 = 44100;
const MAX_RECORDINGS: usize = 10;

// Triple-press timing (must press A 3 times within this window)
const TRIPLE_PRESS_WINDOW_MS: u128 = 1000;

// Tremolo presets (rate in Hz, depth 0-1)
const TREMOLO_RATES: &[f32] = &[0.0, 2.0, 4.0, 6.0, 8.0, 12.0];
const TREMOLO_LABELS: &[&str] = &["OFF", "2Hz", "4Hz", "6Hz", "8Hz", "12Hz"];

// Spectrogram settings
const SPEC_BUFFER_SECONDS: usize = 5;
const SPEC_FFT_SIZE: usize = 512;  // ~11.6ms window at 44.1kHz for better freq resolution

// Button mappings for controller
const BTN_B: u8 = 0;
const BTN_A: u8 = 1;
const BTN_X: u8 = 2;
const BTN_Y: u8 = 3;
const BTN_L1: u8 = 4;
const BTN_R1: u8 = 5;
const BTN_L2: u8 = 6;
const BTN_R2: u8 = 7;

#[derive(Clone, Copy, PartialEq)]
enum AppState {
    Idle,
    Recording,
    Playing,
    Spectrogram,  // Live spectrogram view
    #[allow(dead_code)]
    TestOutput,   // Testing speaker with sin wave (deactivated)
    #[allow(dead_code)]
    TestInput,    // Testing mic by showing amplitude (deactivated)
}

// Sin wave generator for testing audio output
struct SinWaveCallback {
    phase: f32,
    frequency: f32,
    sample_rate: f32,
}

impl AudioCallback for SinWaveCallback {
    type Channel = f32;

    fn callback(&mut self, out: &mut [f32]) {
        let phase_inc = self.frequency / self.sample_rate;
        for sample in out.iter_mut() {
            *sample = (self.phase * 2.0 * PI).sin() * 0.3; // 0.3 volume
            self.phase = (self.phase + phase_inc) % 1.0;
        }
    }
}

// Amplitude tracking for input testing
struct AmplitudeCallback {
    amplitude: Arc<Mutex<f32>>,
}

impl AudioCallback for AmplitudeCallback {
    type Channel = f32;

    fn callback(&mut self, input: &mut [f32]) {
        let max_amp = input.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
        *self.amplitude.lock().unwrap() = max_amp;
    }
}

// Spectrogram capture callback - stores audio in circular buffer
struct SpectrogramCallback {
    buffer: Arc<Mutex<Vec<f32>>>,
    write_pos: Arc<Mutex<usize>>,
    buffer_size: usize,
}

impl AudioCallback for SpectrogramCallback {
    type Channel = f32;

    fn callback(&mut self, input: &mut [f32]) {
        let mut buffer = self.buffer.lock().unwrap();
        let mut write_pos = self.write_pos.lock().unwrap();

        for &sample in input.iter() {
            buffer[*write_pos] = sample;
            *write_pos = (*write_pos + 1) % self.buffer_size;
        }
    }
}

// Simple DFT for spectrogram (no external dependencies)
fn compute_power_spectrum(samples: &[f32], output: &mut [f32]) {
    let n = samples.len();
    let num_bins = output.len();

    for k in 0..num_bins {
        let mut real = 0.0f32;
        let mut imag = 0.0f32;
        let freq = k as f32 / n as f32;

        for (i, &sample) in samples.iter().enumerate() {
            let angle = 2.0 * PI * freq * i as f32;
            real += sample * angle.cos();
            imag += sample * angle.sin();
        }

        // Power spectrum (magnitude squared), with log scaling
        let power = (real * real + imag * imag).sqrt() / n as f32;
        output[k] = (1.0 + power * 100.0).ln(); // Log scale for better visualization
    }
}

// Gain presets (in dB conceptually, but stored as linear multipliers)
const GAIN_PRESETS: &[f32] = &[0.1, 0.25, 0.5, 0.75, 1.0];
const GAIN_LABELS: &[&str] = &["-20dB", "-12dB", "-6dB", "-3dB", "0dB"];

struct RecordingCallback {
    buffer: Arc<Mutex<Vec<f32>>>,
    recording: Arc<Mutex<bool>>,
    gain: Arc<Mutex<f32>>,
}

impl AudioCallback for RecordingCallback {
    type Channel = f32;

    fn callback(&mut self, input: &mut [f32]) {
        if *self.recording.lock().unwrap() {
            let gain = *self.gain.lock().unwrap();
            let mut buffer = self.buffer.lock().unwrap();
            // Apply gain and clamp to prevent hard clipping
            buffer.extend(input.iter().map(|&s| (s * gain).clamp(-1.0, 1.0)));
        }
    }
}

// Pitch presets (as playback speed multipliers)
// Lower = slower/lower pitch, Higher = faster/higher pitch
const PITCH_PRESETS: &[f32] = &[0.5, 0.667, 0.75, 0.875, 1.0, 1.125, 1.25, 1.5, 2.0];
const PITCH_LABELS: &[&str] = &["-12", "-7", "-5", "-2", "0", "+2", "+5", "+7", "+12"];
const DEFAULT_PITCH_INDEX: usize = 4; // 1.0x = normal speed

struct PlaybackCallback {
    buffer: Arc<Mutex<Vec<f32>>>,
    position: Arc<Mutex<f64>>,  // Float for pitch shifting
    playing: Arc<Mutex<bool>>,
    pitch: Arc<Mutex<f32>>,     // Playback speed multiplier
    tremolo_rate: Arc<Mutex<f32>>,  // Tremolo rate in Hz (0 = off)
    tremolo_phase: f32,         // Internal phase for tremolo LFO
    sample_rate: f32,
}

impl AudioCallback for PlaybackCallback {
    type Channel = f32;

    fn callback(&mut self, output: &mut [f32]) {
        let buffer = self.buffer.lock().unwrap();
        let mut position = self.position.lock().unwrap();
        let playing = *self.playing.lock().unwrap();
        let pitch = *self.pitch.lock().unwrap();
        let tremolo_rate = *self.tremolo_rate.lock().unwrap();

        if !playing {
            for sample in output.iter_mut() {
                *sample = 0.0;
            }
            return;
        }

        let tremolo_inc = tremolo_rate / self.sample_rate;

        for sample in output.iter_mut() {
            let pos = *position;
            let idx = pos as usize;
            if idx + 1 < buffer.len() {
                // Linear interpolation between samples
                let frac = (pos - idx as f64) as f32;
                let mut s = buffer[idx] * (1.0 - frac) + buffer[idx + 1] * frac;

                // Apply tremolo (amplitude modulation)
                if tremolo_rate > 0.0 {
                    let tremolo = 0.5 + 0.5 * (self.tremolo_phase * 2.0 * PI).sin();
                    s *= tremolo;
                    self.tremolo_phase = (self.tremolo_phase + tremolo_inc) % 1.0;
                }

                *sample = s;
                *position += pitch as f64;
            } else {
                *sample = 0.0;
            }
        }
    }
}

fn get_char_pattern(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01110, 0b10001, 0b10000, 0b01110, 0b00001, 0b10001, 0b01110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00100],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '>' => [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000],
        '<' => [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010],
        ' ' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0b11111, 0b11111, 0b11111, 0b11111, 0b11111, 0b11111, 0b11111],
    }
}

fn draw_text(canvas: &mut sdl2::render::Canvas<sdl2::video::Window>, text: &str, x: i32, y: i32, color: Color, scale: u32) {
    canvas.set_draw_color(color);
    let mut cursor_x = x;
    for c in text.chars() {
        let pattern = get_char_pattern(c);
        for (row, &bits) in pattern.iter().enumerate() {
            for col in 0..5 {
                if (bits >> (4 - col)) & 1 == 1 {
                    let px = cursor_x + (col as i32 * scale as i32);
                    let py = y + (row as i32 * scale as i32);
                    let _ = canvas.fill_rect(Rect::new(px, py, scale, scale));
                }
            }
        }
        cursor_x += 6 * scale as i32;
    }
}

fn get_recordings_dir() -> PathBuf {
    let exe_path = std::env::current_exe().unwrap_or_default();
    let base_dir = exe_path.parent().unwrap_or(std::path::Path::new("."));
    base_dir.join("recordings")
}

fn save_recording(samples: &[f32], slot: usize) -> std::io::Result<()> {
    let dir = get_recordings_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("recording_{}.raw", slot));
    let mut file = File::create(path)?;
    for sample in samples {
        file.write_all(&sample.to_le_bytes())?;
    }
    Ok(())
}

fn load_recording(slot: usize) -> Option<Vec<f32>> {
    let path = get_recordings_dir().join(format!("recording_{}.raw", slot));
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    if samples.is_empty() { None } else { Some(samples) }
}

fn recording_exists(slot: usize) -> bool {
    let path = get_recordings_dir().join(format!("recording_{}.raw", slot));
    path.exists()
}

fn main() -> Result<(), String> {
    let sdl_context = sdl2::init()?;
    let video_subsystem = sdl_context.video()?;
    let audio_subsystem = sdl_context.audio()?;
    let _joystick_subsystem = sdl_context.joystick()?;

    // Log audio driver info
    println!("=== Audio Device Discovery ===");
    println!("Current audio driver: {}", audio_subsystem.current_audio_driver());

    // List playback devices using the correct API
    if let Some(num_playback) = audio_subsystem.num_audio_playback_devices() {
        println!("Playback devices found: {}", num_playback);
        for i in 0..num_playback {
            if let Ok(name) = audio_subsystem.audio_playback_device_name(i) {
                println!("  [{}] {}", i, name);
            }
        }
    } else {
        println!("Could not enumerate playback devices");
    }

    // List capture devices
    if let Some(num_capture) = audio_subsystem.num_audio_capture_devices() {
        println!("Capture devices found: {}", num_capture);
        for i in 0..num_capture {
            if let Ok(name) = audio_subsystem.audio_capture_device_name(i) {
                println!("  [{}] {}", i, name);
            }
        }
    } else {
        println!("Could not enumerate capture devices");
    }
    println!("==============================");

    // Open joystick if available
    let joystick = sdl_context.joystick()?.open(0).ok();
    if let Some(ref js) = joystick {
        println!("Opened joystick: {}", js.name());
    }

    let window = video_subsystem
        .window("Rock Player", SCREEN_WIDTH, SCREEN_HEIGHT)
        .position_centered()
        .build()
        .map_err(|e| e.to_string())?;

    let mut canvas = window.into_canvas().build().map_err(|e| e.to_string())?;

    // Audio setup for recording
    let record_buffer = Arc::new(Mutex::new(Vec::<f32>::new()));
    let recording_flag = Arc::new(Mutex::new(false));
    let recording_gain = Arc::new(Mutex::new(GAIN_PRESETS[2])); // Start at -6dB
    let mut gain_index: usize = 2;

    let desired_spec = AudioSpecDesired {
        freq: Some(SAMPLE_RATE),
        channels: Some(1),
        samples: Some(1024),
    };

    // Find the USB capture device (prefer USB over built-in)
    let mut usb_capture_device: Option<String> = None;
    if let Some(num_capture) = audio_subsystem.num_audio_capture_devices() {
        for i in 0..num_capture {
            if let Ok(name) = audio_subsystem.audio_capture_device_name(i) {
                if name.to_lowercase().contains("usb") {
                    println!("Selected USB capture device: {}", name);
                    usb_capture_device = Some(name);
                    break;
                }
            }
        }
    }

    let capture_device: Option<AudioDevice<RecordingCallback>> = audio_subsystem
        .open_capture(usb_capture_device.as_deref(), &desired_spec, |spec| {
            println!("Capture device opened: freq={}, channels={}, samples={}",
                     spec.freq, spec.channels, spec.samples);
            RecordingCallback {
                buffer: Arc::clone(&record_buffer),
                recording: Arc::clone(&recording_flag),
                gain: Arc::clone(&recording_gain),
            }
        })
        .ok();

    if capture_device.is_none() {
        println!("WARNING: Failed to open capture device!");
    }

    // Audio setup for playback
    let playback_buffer = Arc::new(Mutex::new(Vec::<f32>::new()));
    let playback_position = Arc::new(Mutex::new(0.0f64));  // Float for pitch shifting
    let playing_flag = Arc::new(Mutex::new(false));
    let playback_pitch = Arc::new(Mutex::new(PITCH_PRESETS[DEFAULT_PITCH_INDEX]));
    let mut pitch_index: usize = DEFAULT_PITCH_INDEX;

    // Tremolo settings
    let playback_tremolo = Arc::new(Mutex::new(TREMOLO_RATES[0]));
    let mut tremolo_index: usize = 0;

    // Find the built-in playback device (prefer built-in over USB for speakers)
    let mut builtin_playback_device: Option<String> = None;
    if let Some(num_playback) = audio_subsystem.num_audio_playback_devices() {
        for i in 0..num_playback {
            if let Ok(name) = audio_subsystem.audio_playback_device_name(i) {
                if name.to_lowercase().contains("built-in") || name.to_lowercase().contains("headphone") {
                    println!("Selected built-in playback device: {}", name);
                    builtin_playback_device = Some(name);
                    break;
                }
            }
        }
    }

    let playback_device: Option<AudioDevice<PlaybackCallback>> = audio_subsystem
        .open_playback(builtin_playback_device.as_deref(), &desired_spec, |spec| {
            println!("Playback device opened: freq={}, channels={}, samples={}",
                     spec.freq, spec.channels, spec.samples);
            PlaybackCallback {
                buffer: Arc::clone(&playback_buffer),
                position: Arc::clone(&playback_position),
                playing: Arc::clone(&playing_flag),
                pitch: Arc::clone(&playback_pitch),
                tremolo_rate: Arc::clone(&playback_tremolo),
                tremolo_phase: 0.0,
                sample_rate: spec.freq as f32,
            }
        })
        .ok();

    if playback_device.is_none() {
        println!("WARNING: Failed to open playback device!");
    }

    // Test devices - created on demand (deactivated but kept)
    let test_amplitude = Arc::new(Mutex::new(0.0f32));
    #[allow(unused_variables)]
    let mut test_output_device: Option<AudioDevice<SinWaveCallback>> = None;
    #[allow(unused_variables)]
    let mut test_input_device: Option<AudioDevice<AmplitudeCallback>> = None;

    // Spectrogram buffer (circular buffer for last N seconds)
    let spec_buffer_size = SAMPLE_RATE as usize * SPEC_BUFFER_SECONDS;
    let spec_buffer = Arc::new(Mutex::new(vec![0.0f32; spec_buffer_size]));
    let spec_write_pos = Arc::new(Mutex::new(0usize));
    let mut spec_device: Option<AudioDevice<SpectrogramCallback>> = None;

    // Triple-press tracking for recording safety
    let mut a_press_count = 0;
    let mut a_press_start: Option<Instant> = None;

    let mut state = AppState::Idle;
    let mut message = String::from("READY");
    let mut event_pump = sdl_context.event_pump()?;

    'running: loop {
        // Check if playback finished
        if state == AppState::Playing {
            let pos = *playback_position.lock().unwrap();
            let len = playback_buffer.lock().unwrap().len();
            if pos as usize >= len {
                *playing_flag.lock().unwrap() = false;
                if let Some(ref device) = playback_device {
                    device.pause();
                }
                state = AppState::Idle;
                message = String::from("PLAYBACK DONE");
            }
        }

        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => break 'running,

                // Keyboard controls (for testing)
                Event::KeyDown { keycode: Some(keycode), .. } => {
                    match keycode {
                        Keycode::Escape => break 'running,

                        // R or A button - Triple press to start recording (doesn't stop recording)
                        Keycode::R | Keycode::A => {
                            // Exit spectrogram mode
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if state != AppState::Recording {
                                // Triple-press detection
                                let now = Instant::now();
                                if let Some(start) = a_press_start {
                                    if now.duration_since(start).as_millis() > TRIPLE_PRESS_WINDOW_MS {
                                        // Window expired, reset
                                        a_press_count = 1;
                                        a_press_start = Some(now);
                                        message = format!("REC? ({}/3)", a_press_count);
                                    } else {
                                        a_press_count += 1;
                                        if a_press_count >= 3 {
                                            // Triple press achieved - start recording
                                            a_press_count = 0;
                                            a_press_start = None;
                                            // Stop playing if we were playing
                                            if state == AppState::Playing {
                                                *playing_flag.lock().unwrap() = false;
                                                if let Some(ref device) = playback_device {
                                                    device.pause();
                                                }
                                            }
                                            // Start recording
                                            record_buffer.lock().unwrap().clear();
                                            *recording_flag.lock().unwrap() = true;
                                            if let Some(ref device) = capture_device {
                                                device.resume();
                                                state = AppState::Recording;
                                                message = String::from("RECORDING");
                                            } else {
                                                message = String::from("NO MIC");
                                                state = AppState::Idle;
                                            }
                                        } else {
                                            message = format!("REC? ({}/3)", a_press_count);
                                        }
                                    }
                                } else {
                                    a_press_count = 1;
                                    a_press_start = Some(now);
                                    message = format!("REC? ({}/3)", a_press_count);
                                }
                            }
                            // Note: A does NOT stop recording - use X for that
                        }

                        // P or B button - Play (or stop recording and play what we recorded)
                        Keycode::P | Keycode::B => {
                            // Exit spectrogram and start playing
                            if state == AppState::Spectrogram {
                                spec_device = None;
                            }
                            if state == AppState::Recording {
                                // Stop recording and play what we just recorded
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                let buffer = record_buffer.lock().unwrap();
                                if !buffer.is_empty() {
                                    let _ = save_recording(&buffer, 0);
                                }
                                drop(buffer);
                            }
                            // Play (from any state except recording which we just handled)
                            if let Some(samples) = load_recording(0) {
                                *playback_buffer.lock().unwrap() = samples;
                                *playback_position.lock().unwrap() = 0.0;
                                *playing_flag.lock().unwrap() = true;
                                if let Some(ref device) = playback_device {
                                    device.resume();
                                    state = AppState::Playing;
                                    message = format!("PLAYING [{}]", PITCH_LABELS[pitch_index]);
                                }
                            } else {
                                state = AppState::Idle;
                                message = String::from("NO RECORDING");
                            }
                        }

                        // S or X button - Stop (only way to stop recording)
                        Keycode::S | Keycode::X => {
                            if state == AppState::Recording {
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                // Save the recording
                                let buffer = record_buffer.lock().unwrap();
                                if !buffer.is_empty() {
                                    if save_recording(&buffer, 0).is_ok() {
                                        message = String::from("SAVED");
                                    } else {
                                        message = String::from("SAVE FAILED");
                                    }
                                } else {
                                    message = String::from("CANCELLED");
                                }
                                state = AppState::Idle;
                            } else if state == AppState::Playing {
                                *playing_flag.lock().unwrap() = false;
                                if let Some(ref device) = playback_device {
                                    device.pause();
                                }
                                state = AppState::Idle;
                                message = String::from("STOPPED");
                            } else if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            }
                        }

                        // Y - Enter spectrogram mode
                        Keycode::Y => {
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if state == AppState::Idle || state == AppState::Playing {
                                if state == AppState::Playing {
                                    *playing_flag.lock().unwrap() = false;
                                    if let Some(ref device) = playback_device {
                                        device.pause();
                                    }
                                }
                                // Start spectrogram capture
                                let spec_buf_clone = Arc::clone(&spec_buffer);
                                let spec_pos_clone = Arc::clone(&spec_write_pos);
                                match audio_subsystem.open_capture(usb_capture_device.as_deref(), &desired_spec, move |_spec| {
                                    SpectrogramCallback {
                                        buffer: Arc::clone(&spec_buf_clone),
                                        write_pos: Arc::clone(&spec_pos_clone),
                                        buffer_size: spec_buffer_size,
                                    }
                                }) {
                                    Ok(device) => {
                                        device.resume();
                                        spec_device = Some(device);
                                        state = AppState::Spectrogram;
                                        message = String::from("SPECTROGRAM");
                                    }
                                    Err(_) => {
                                        message = String::from("NO MIC");
                                    }
                                }
                            }
                        }

                        // Left/Right - Change pitch (or exit spectrogram)
                        Keycode::Left => {
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if pitch_index > 0 {
                                pitch_index -= 1;
                                *playback_pitch.lock().unwrap() = PITCH_PRESETS[pitch_index];
                                message = format!("PITCH: {}", PITCH_LABELS[pitch_index]);
                            }
                        }
                        Keycode::Right => {
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if pitch_index < PITCH_PRESETS.len() - 1 {
                                pitch_index += 1;
                                *playback_pitch.lock().unwrap() = PITCH_PRESETS[pitch_index];
                                message = format!("PITCH: {}", PITCH_LABELS[pitch_index]);
                            }
                        }

                        // Up/Down - Adjust recording gain (or exit spectrogram)
                        Keycode::Up => {
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if gain_index < GAIN_PRESETS.len() - 1 {
                                gain_index += 1;
                                *recording_gain.lock().unwrap() = GAIN_PRESETS[gain_index];
                                message = format!("GAIN: {}", GAIN_LABELS[gain_index]);
                            }
                        }
                        Keycode::Down => {
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if gain_index > 0 {
                                gain_index -= 1;
                                *recording_gain.lock().unwrap() = GAIN_PRESETS[gain_index];
                                message = format!("GAIN: {}", GAIN_LABELS[gain_index]);
                            }
                        }

                        // T key - Cycle tremolo (keyboard equivalent of L1/R1)
                        Keycode::T => {
                            tremolo_index = (tremolo_index + 1) % TREMOLO_RATES.len();
                            *playback_tremolo.lock().unwrap() = TREMOLO_RATES[tremolo_index];
                            message = format!("TREMOLO: {}", TREMOLO_LABELS[tremolo_index]);
                        }

                        /* Test modes deactivated - keeping code for reference
                        // 1 key - Test output (sin wave)
                        Keycode::Num1 => {
                            if state == AppState::TestOutput {
                                test_output_device = None;
                                state = AppState::Idle;
                                message = String::from("OUTPUT TEST STOPPED");
                            } else if state == AppState::Idle {
                                match audio_subsystem.open_playback(builtin_playback_device.as_deref(), &desired_spec, |spec| {
                                    SinWaveCallback {
                                        phase: 0.0,
                                        frequency: 440.0,
                                        sample_rate: spec.freq as f32,
                                    }
                                }) {
                                    Ok(device) => {
                                        device.resume();
                                        test_output_device = Some(device);
                                        state = AppState::TestOutput;
                                        message = String::from("PLAYING 440HZ SINE");
                                    }
                                    Err(e) => {
                                        message = format!("OUTPUT ERR: {}", &e[..e.len().min(20)]);
                                    }
                                }
                            }
                        }

                        // 2 key - Test input (show amplitude)
                        Keycode::Num2 => {
                            if state == AppState::TestInput {
                                test_input_device = None;
                                *test_amplitude.lock().unwrap() = 0.0;
                                state = AppState::Idle;
                                message = String::from("INPUT TEST STOPPED");
                            } else if state == AppState::Idle {
                                let amp_clone = Arc::clone(&test_amplitude);
                                match audio_subsystem.open_capture(usb_capture_device.as_deref(), &desired_spec, move |_spec| {
                                    AmplitudeCallback {
                                        amplitude: Arc::clone(&amp_clone),
                                    }
                                }) {
                                    Ok(device) => {
                                        device.resume();
                                        test_input_device = Some(device);
                                        state = AppState::TestInput;
                                        message = String::from("MONITORING MIC");
                                    }
                                    Err(e) => {
                                        message = format!("INPUT ERR: {}", &e[..e.len().min(20)]);
                                    }
                                }
                            }
                        }
                        */

                        _ => {}
                    }
                }

                // Joystick controls
                // Button mappings: B=0, A=1, X=2, Y=3, L1=4, R1=5, L2=6, R2=7
                Event::JoyButtonDown { button_idx, .. } => {
                    println!("JoyButtonDown: {}", button_idx);
                    match button_idx {
                        9 => break 'running, // Start - Quit

                        BTN_A => { // A button (1) - Triple press to start recording (doesn't stop recording)
                            // Exit spectrogram mode
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if state != AppState::Recording {
                                // Triple-press detection
                                let now = Instant::now();
                                if let Some(start) = a_press_start {
                                    if now.duration_since(start).as_millis() > TRIPLE_PRESS_WINDOW_MS {
                                        // Window expired, reset
                                        a_press_count = 1;
                                        a_press_start = Some(now);
                                        message = format!("REC? ({}/3)", a_press_count);
                                    } else {
                                        a_press_count += 1;
                                        if a_press_count >= 3 {
                                            // Triple press achieved - start recording
                                            a_press_count = 0;
                                            a_press_start = None;
                                            // Stop playing if we were playing
                                            if state == AppState::Playing {
                                                *playing_flag.lock().unwrap() = false;
                                                if let Some(ref device) = playback_device {
                                                    device.pause();
                                                }
                                            }
                                            // Start recording
                                            record_buffer.lock().unwrap().clear();
                                            *recording_flag.lock().unwrap() = true;
                                            if let Some(ref device) = capture_device {
                                                device.resume();
                                                state = AppState::Recording;
                                                message = String::from("RECORDING");
                                            } else {
                                                message = String::from("NO MIC");
                                                state = AppState::Idle;
                                            }
                                        } else {
                                            message = format!("REC? ({}/3)", a_press_count);
                                        }
                                    }
                                } else {
                                    a_press_count = 1;
                                    a_press_start = Some(now);
                                    message = format!("REC? ({}/3)", a_press_count);
                                }
                            }
                            // Note: A does NOT stop recording - use X for that
                        }

                        BTN_B => { // B button (0) - Play (or exit spectrogram and play, or stop recording and play)
                            // Exit spectrogram and start playing
                            if state == AppState::Spectrogram {
                                spec_device = None;
                            }
                            if state == AppState::Recording {
                                // Stop recording and play what we just recorded
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                let buffer = record_buffer.lock().unwrap();
                                if !buffer.is_empty() {
                                    let _ = save_recording(&buffer, 0);
                                }
                                drop(buffer);
                            }
                            // Play (from any state except recording which we just handled)
                            if let Some(samples) = load_recording(0) {
                                *playback_buffer.lock().unwrap() = samples;
                                *playback_position.lock().unwrap() = 0.0;
                                *playing_flag.lock().unwrap() = true;
                                if let Some(ref device) = playback_device {
                                    device.resume();
                                    state = AppState::Playing;
                                    message = format!("PLAYING [{}]", PITCH_LABELS[pitch_index]);
                                }
                            } else {
                                state = AppState::Idle;
                                message = String::from("NO RECORDING");
                            }
                        }

                        BTN_X => { // X button (2) - Stop / Save recording (only way to stop recording)
                            if state == AppState::Recording {
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                // Save the recording
                                let buffer = record_buffer.lock().unwrap();
                                if !buffer.is_empty() {
                                    if save_recording(&buffer, 0).is_ok() {
                                        message = String::from("SAVED");
                                    } else {
                                        message = String::from("SAVE FAILED");
                                    }
                                } else {
                                    message = String::from("CANCELLED");
                                }
                                state = AppState::Idle;
                            } else if state == AppState::Playing {
                                *playing_flag.lock().unwrap() = false;
                                if let Some(ref device) = playback_device {
                                    device.pause();
                                }
                                state = AppState::Idle;
                                message = String::from("STOPPED");
                            } else if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            }
                        }

                        BTN_L1 => { // L1 button (4) - Decrease tremolo
                            if tremolo_index > 0 {
                                tremolo_index -= 1;
                                *playback_tremolo.lock().unwrap() = TREMOLO_RATES[tremolo_index];
                                message = format!("TREMOLO: {}", TREMOLO_LABELS[tremolo_index]);
                            }
                        }

                        BTN_R1 => { // R1 button (5) - Increase tremolo
                            if tremolo_index < TREMOLO_RATES.len() - 1 {
                                tremolo_index += 1;
                                *playback_tremolo.lock().unwrap() = TREMOLO_RATES[tremolo_index];
                                message = format!("TREMOLO: {}", TREMOLO_LABELS[tremolo_index]);
                            }
                        }

                        BTN_Y => { // Y button (3) - Enter spectrogram mode
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if state == AppState::Idle || state == AppState::Playing {
                                if state == AppState::Playing {
                                    *playing_flag.lock().unwrap() = false;
                                    if let Some(ref device) = playback_device {
                                        device.pause();
                                    }
                                }
                                // Start spectrogram capture
                                let spec_buf_clone = Arc::clone(&spec_buffer);
                                let spec_pos_clone = Arc::clone(&spec_write_pos);
                                match audio_subsystem.open_capture(usb_capture_device.as_deref(), &desired_spec, move |_spec| {
                                    SpectrogramCallback {
                                        buffer: Arc::clone(&spec_buf_clone),
                                        write_pos: Arc::clone(&spec_pos_clone),
                                        buffer_size: spec_buffer_size,
                                    }
                                }) {
                                    Ok(device) => {
                                        device.resume();
                                        spec_device = Some(device);
                                        state = AppState::Spectrogram;
                                        message = String::from("SPECTROGRAM");
                                    }
                                    Err(_) => {
                                        message = String::from("NO MIC");
                                    }
                                }
                            }
                        }

                        13 => { // D-pad Up - Increase gain (or exit spectrogram)
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if gain_index < GAIN_PRESETS.len() - 1 {
                                gain_index += 1;
                                *recording_gain.lock().unwrap() = GAIN_PRESETS[gain_index];
                                message = format!("GAIN: {}", GAIN_LABELS[gain_index]);
                            }
                        }

                        14 => { // D-pad Down - Decrease gain (or exit spectrogram)
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if gain_index > 0 {
                                gain_index -= 1;
                                *recording_gain.lock().unwrap() = GAIN_PRESETS[gain_index];
                                message = format!("GAIN: {}", GAIN_LABELS[gain_index]);
                            }
                        }

                        15 => { // D-pad Left - Decrease pitch (or exit spectrogram)
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if pitch_index > 0 {
                                pitch_index -= 1;
                                *playback_pitch.lock().unwrap() = PITCH_PRESETS[pitch_index];
                                message = format!("PITCH: {}", PITCH_LABELS[pitch_index]);
                            }
                        }

                        16 => { // D-pad Right - Increase pitch (or exit spectrogram)
                            if state == AppState::Spectrogram {
                                spec_device = None;
                                state = AppState::Idle;
                                message = String::from("READY");
                            } else if pitch_index < PITCH_PRESETS.len() - 1 {
                                pitch_index += 1;
                                *playback_pitch.lock().unwrap() = PITCH_PRESETS[pitch_index];
                                message = format!("PITCH: {}", PITCH_LABELS[pitch_index]);
                            }
                        }

                        _ => {}
                    }
                }

                _ => {}
            }
        }

        // Render
        canvas.set_draw_color(Color::RGB(30, 30, 50));
        canvas.clear();

        // Title
        draw_text(&mut canvas, "ROCK PLAYER", 200, 30, Color::RGB(255, 255, 255), 4);

        // Pitch display
        let pitch_text = format!("PITCH: {}", PITCH_LABELS[pitch_index]);
        draw_text(&mut canvas, &pitch_text, 150, 120, Color::RGB(200, 200, 255), 3);

        // Gain display
        let gain_text = format!("GAIN: {}", GAIN_LABELS[gain_index]);
        draw_text(&mut canvas, &gain_text, 350, 120, Color::RGB(180, 255, 180), 3);

        // Pitch indicators
        let indicator_y = 170;
        for (i, label) in PITCH_LABELS.iter().enumerate() {
            let x = 80 + (i as i32 * 55);
            let color = if i == pitch_index {
                Color::RGB(100, 200, 255)  // Highlight current pitch
            } else {
                Color::RGB(60, 60, 80)
            };
            let _ = canvas.set_draw_color(color);
            let _ = canvas.fill_rect(Rect::new(x, indicator_y, 50, 25));
            // Draw label
            let label_color = if i == pitch_index {
                Color::RGB(255, 255, 255)
            } else {
                Color::RGB(120, 120, 120)
            };
            draw_text(&mut canvas, label, x + 8, indicator_y + 5, label_color, 2);
        }

        // Status indicator
        let (status_text, status_color) = match state {
            AppState::Idle => ("IDLE", Color::RGB(150, 150, 150)),
            AppState::Recording => ("RECORDING", Color::RGB(255, 80, 80)),
            AppState::Playing => ("PLAYING", Color::RGB(80, 255, 80)),
            AppState::Spectrogram => ("SPECTROGRAM", Color::RGB(255, 150, 255)),
            AppState::TestOutput => ("TEST OUTPUT", Color::RGB(80, 200, 255)),
            AppState::TestInput => ("TEST INPUT", Color::RGB(255, 200, 80)),
        };
        draw_text(&mut canvas, status_text, 220, 240, status_color, 3);

        // Recording indicator (red circle when recording)
        if state == AppState::Recording {
            canvas.set_draw_color(Color::RGB(255, 0, 0));
            for dy in -15..=15 {
                for dx in -15..=15 {
                    if dx * dx + dy * dy <= 15 * 15 {
                        let _ = canvas.draw_point((320 + dx, 300 + dy));
                    }
                }
            }
        }

        // Spectrogram display
        if state == AppState::Spectrogram {
            let buffer = spec_buffer.lock().unwrap();
            let write_pos = *spec_write_pos.lock().unwrap();

            // Extract last N samples for FFT (512 samples = ~11.6ms at 44.1kHz)
            let mut fft_input = vec![0.0f32; SPEC_FFT_SIZE];
            for i in 0..SPEC_FFT_SIZE {
                let idx = (write_pos + spec_buffer_size - SPEC_FFT_SIZE + i) % spec_buffer_size;
                fft_input[i] = buffer[idx];
            }
            drop(buffer);

            // Compute power spectrum (256 bins covering 0-22kHz)
            let total_bins = SPEC_FFT_SIZE / 2;
            let mut spectrum = vec![0.0f32; total_bins];
            compute_power_spectrum(&fft_input, &mut spectrum);

            // Only display lower 1/3 of frequencies (0 to ~7.3kHz)
            // This is where most audible speech/music content lives
            // 256 bins / 3 ≈ 85 bins, each bin ≈ 86Hz, so max ≈ 7.3kHz
            let display_bins = total_bins / 3;

            // Draw spectrum as vertical bars
            let spec_x = 60;
            let spec_y = 280;
            let spec_width = 520;
            let spec_height = 120;
            let bar_width = spec_width / display_bins as i32;

            // Background
            canvas.set_draw_color(Color::RGB(20, 20, 30));
            let _ = canvas.fill_rect(Rect::new(spec_x, spec_y, spec_width as u32, spec_height as u32));

            // Bars (only first display_bins)
            for i in 0..display_bins {
                let power = spectrum[i];
                let bar_height = ((power * 20.0).min(spec_height as f32)) as u32;
                let x = spec_x + i as i32 * bar_width;
                let y = spec_y + spec_height as i32 - bar_height as i32;

                // Color gradient based on frequency (within displayed range)
                let hue = (i as f32 / display_bins as f32 * 240.0) as u8;
                let color = Color::RGB(
                    255 - hue,
                    100 + hue / 2,
                    hue
                );
                canvas.set_draw_color(color);
                let _ = canvas.fill_rect(Rect::new(x, y, bar_width.max(1) as u32, bar_height.max(1)));
            }
        }

        // Message
        draw_text(&mut canvas, &message, 180, 350, Color::RGB(255, 220, 100), 2);

        // Controls help - simplified
        draw_text(&mut canvas, "Ax3-REC  B-PLAY  X-STOP  Y-SPEC", 70, 410, Color::RGB(120, 120, 120), 2);
        draw_text(&mut canvas, "L1/R1-TREMOLO  DPAD-PITCH/GAIN", 70, 435, Color::RGB(120, 120, 120), 2);

        // Tremolo display (only show if non-zero)
        if tremolo_index > 0 {
            let trem_text = format!("TREM: {}", TREMOLO_LABELS[tremolo_index]);
            draw_text(&mut canvas, &trem_text, 480, 120, Color::RGB(255, 180, 100), 2);
        }

        canvas.present();
        std::thread::sleep(std::time::Duration::from_millis(16));
    }

    Ok(())
}
