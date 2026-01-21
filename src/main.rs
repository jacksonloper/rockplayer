use sdl2::audio::{AudioCallback, AudioDevice, AudioSpecDesired};
use sdl2::event::Event;
use sdl2::keyboard::Keycode;
use sdl2::pixels::Color;
use sdl2::rect::Rect;
use std::sync::{Arc, Mutex};
use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;

const SCREEN_WIDTH: u32 = 640;
const SCREEN_HEIGHT: u32 = 480;
const SAMPLE_RATE: i32 = 44100;
const MAX_RECORDINGS: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum AppState {
    Idle,
    Recording,
    Playing,
}

struct RecordingCallback {
    buffer: Arc<Mutex<Vec<f32>>>,
    recording: Arc<Mutex<bool>>,
}

impl AudioCallback for RecordingCallback {
    type Channel = f32;

    fn callback(&mut self, input: &mut [f32]) {
        if *self.recording.lock().unwrap() {
            let mut buffer = self.buffer.lock().unwrap();
            buffer.extend_from_slice(input);
        }
    }
}

struct PlaybackCallback {
    buffer: Arc<Mutex<Vec<f32>>>,
    position: Arc<Mutex<usize>>,
    playing: Arc<Mutex<bool>>,
}

impl AudioCallback for PlaybackCallback {
    type Channel = f32;

    fn callback(&mut self, output: &mut [f32]) {
        let buffer = self.buffer.lock().unwrap();
        let mut position = self.position.lock().unwrap();
        let playing = *self.playing.lock().unwrap();

        if !playing {
            for sample in output.iter_mut() {
                *sample = 0.0;
            }
            return;
        }

        for sample in output.iter_mut() {
            if *position < buffer.len() {
                *sample = buffer[*position];
                *position += 1;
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

    let desired_spec = AudioSpecDesired {
        freq: Some(SAMPLE_RATE),
        channels: Some(1),
        samples: Some(1024),
    };

    let capture_device: Option<AudioDevice<RecordingCallback>> = audio_subsystem
        .open_capture(None, &desired_spec, |_spec| RecordingCallback {
            buffer: Arc::clone(&record_buffer),
            recording: Arc::clone(&recording_flag),
        })
        .ok();

    // Audio setup for playback
    let playback_buffer = Arc::new(Mutex::new(Vec::<f32>::new()));
    let playback_position = Arc::new(Mutex::new(0usize));
    let playing_flag = Arc::new(Mutex::new(false));

    let playback_device: Option<AudioDevice<PlaybackCallback>> = audio_subsystem
        .open_playback(None, &desired_spec, |_spec| PlaybackCallback {
            buffer: Arc::clone(&playback_buffer),
            position: Arc::clone(&playback_position),
            playing: Arc::clone(&playing_flag),
        })
        .ok();

    let mut state = AppState::Idle;
    let mut current_slot: usize = 0;
    let mut message = String::from("READY");
    let mut event_pump = sdl_context.event_pump()?;

    'running: loop {
        // Check if playback finished
        if state == AppState::Playing {
            let pos = *playback_position.lock().unwrap();
            let len = playback_buffer.lock().unwrap().len();
            if pos >= len {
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

                        // R or A button - Toggle Record
                        Keycode::R | Keycode::A => {
                            if state == AppState::Recording {
                                // Stop recording
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                let buffer = record_buffer.lock().unwrap();
                                if !buffer.is_empty() {
                                    if save_recording(&buffer, current_slot).is_ok() {
                                        message = format!("SAVED SLOT {}", current_slot);
                                    } else {
                                        message = String::from("SAVE FAILED");
                                    }
                                }
                                state = AppState::Idle;
                            } else if state == AppState::Idle {
                                // Start recording
                                record_buffer.lock().unwrap().clear();
                                *recording_flag.lock().unwrap() = true;
                                if let Some(ref device) = capture_device {
                                    device.resume();
                                    state = AppState::Recording;
                                    message = format!("RECORDING SLOT {}", current_slot);
                                } else {
                                    message = String::from("NO MIC");
                                }
                            }
                        }

                        // P or B button - Play
                        Keycode::P | Keycode::B => {
                            if state == AppState::Idle {
                                if let Some(samples) = load_recording(current_slot) {
                                    *playback_buffer.lock().unwrap() = samples;
                                    *playback_position.lock().unwrap() = 0;
                                    *playing_flag.lock().unwrap() = true;
                                    if let Some(ref device) = playback_device {
                                        device.resume();
                                        state = AppState::Playing;
                                        message = format!("PLAYING SLOT {}", current_slot);
                                    }
                                } else {
                                    message = format!("SLOT {} EMPTY", current_slot);
                                }
                            }
                        }

                        // S or X button - Stop
                        Keycode::S | Keycode::X => {
                            if state == AppState::Recording {
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                record_buffer.lock().unwrap().clear();
                                message = String::from("CANCELLED");
                            } else if state == AppState::Playing {
                                *playing_flag.lock().unwrap() = false;
                                if let Some(ref device) = playback_device {
                                    device.pause();
                                }
                            }
                            state = AppState::Idle;
                        }

                        // Left/Right - Change slot
                        Keycode::Left => {
                            if state == AppState::Idle && current_slot > 0 {
                                current_slot -= 1;
                                message = format!("SLOT {}", current_slot);
                            }
                        }
                        Keycode::Right => {
                            if state == AppState::Idle && current_slot < MAX_RECORDINGS - 1 {
                                current_slot += 1;
                                message = format!("SLOT {}", current_slot);
                            }
                        }

                        _ => {}
                    }
                }

                // Joystick controls
                Event::JoyButtonDown { button_idx, .. } => {
                    println!("JoyButtonDown: {}", button_idx);
                    match button_idx {
                        9 => break 'running, // Start - Quit

                        0 => { // A button - Toggle Record
                            if state == AppState::Recording {
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                let buffer = record_buffer.lock().unwrap();
                                if !buffer.is_empty() {
                                    if save_recording(&buffer, current_slot).is_ok() {
                                        message = format!("SAVED SLOT {}", current_slot);
                                    } else {
                                        message = String::from("SAVE FAILED");
                                    }
                                }
                                state = AppState::Idle;
                            } else if state == AppState::Idle {
                                record_buffer.lock().unwrap().clear();
                                *recording_flag.lock().unwrap() = true;
                                if let Some(ref device) = capture_device {
                                    device.resume();
                                    state = AppState::Recording;
                                    message = format!("RECORDING SLOT {}", current_slot);
                                } else {
                                    message = String::from("NO MIC");
                                }
                            }
                        }

                        1 => { // B button - Play
                            if state == AppState::Idle {
                                if let Some(samples) = load_recording(current_slot) {
                                    *playback_buffer.lock().unwrap() = samples;
                                    *playback_position.lock().unwrap() = 0;
                                    *playing_flag.lock().unwrap() = true;
                                    if let Some(ref device) = playback_device {
                                        device.resume();
                                        state = AppState::Playing;
                                        message = format!("PLAYING SLOT {}", current_slot);
                                    }
                                } else {
                                    message = format!("SLOT {} EMPTY", current_slot);
                                }
                            }
                        }

                        2 => { // X button - Stop
                            if state == AppState::Recording {
                                *recording_flag.lock().unwrap() = false;
                                if let Some(ref device) = capture_device {
                                    device.pause();
                                }
                                record_buffer.lock().unwrap().clear();
                                message = String::from("CANCELLED");
                            } else if state == AppState::Playing {
                                *playing_flag.lock().unwrap() = false;
                                if let Some(ref device) = playback_device {
                                    device.pause();
                                }
                            }
                            state = AppState::Idle;
                        }

                        15 => { // D-pad Left
                            if state == AppState::Idle && current_slot > 0 {
                                current_slot -= 1;
                                message = format!("SLOT {}", current_slot);
                            }
                        }

                        16 => { // D-pad Right
                            if state == AppState::Idle && current_slot < MAX_RECORDINGS - 1 {
                                current_slot += 1;
                                message = format!("SLOT {}", current_slot);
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

        // Current slot display
        let slot_text = format!("SLOT: {}", current_slot);
        draw_text(&mut canvas, &slot_text, 250, 120, Color::RGB(200, 200, 200), 3);

        // Slot indicators
        let indicator_y = 170;
        for i in 0..MAX_RECORDINGS {
            let x = 140 + (i as i32 * 40);
            let color = if i == current_slot {
                Color::RGB(100, 200, 100)
            } else if recording_exists(i) {
                Color::RGB(100, 100, 200)
            } else {
                Color::RGB(80, 80, 80)
            };
            let _ = canvas.set_draw_color(color);
            let _ = canvas.fill_rect(Rect::new(x, indicator_y, 30, 30));
        }

        // Status indicator
        let (status_text, status_color) = match state {
            AppState::Idle => ("IDLE", Color::RGB(150, 150, 150)),
            AppState::Recording => ("RECORDING", Color::RGB(255, 80, 80)),
            AppState::Playing => ("PLAYING", Color::RGB(80, 255, 80)),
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

        // Message
        draw_text(&mut canvas, &message, 180, 350, Color::RGB(255, 220, 100), 2);

        // Controls help
        draw_text(&mut canvas, "A-RECORD  B-PLAY  X-STOP", 100, 410, Color::RGB(120, 120, 120), 2);
        draw_text(&mut canvas, "LEFT/RIGHT-SLOTS  START-QUIT", 80, 440, Color::RGB(120, 120, 120), 2);

        canvas.present();
        std::thread::sleep(std::time::Duration::from_millis(16));
    }

    Ok(())
}
