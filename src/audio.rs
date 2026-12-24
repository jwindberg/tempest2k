//! Tempest 2000 `cpal` real-time stereo audio mixer:
//! - Plays all 7 authentic Amiga ProTracker `.mod` soundtracks (`modtable` in `images_sounds.s`)
//! - Plays all 30 original signed 8-bit PCM SFX & voice clips (`samples/01`–`30` + `sound_samples_table.bin`)
//! - Uses non-blocking `try_lock()` in the audio callback and gracefully degrades to silent mode
//!   when no audio device is available (matching `loderunner` and `bdc`).

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

use crate::modplayer::{AMIGA_PAL_CLOCK, ModPlayer, ModSong};

/// Track IDs matching `modtable` (`images_sounds.s:63-70`, 0-based here; `modnum` in `yak.s` is 1-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicTrack {
    Theme = 0,      // modnum 1: tune13.mod ("wierd")
    Temp20 = 1,     // modnum 2: tune7.mod  ("temp20", levels 17..32)
    Floaty = 2,     // modnum 3: tune1.mod  ("floaty", high score / game over)
    Reggadelia = 3, // modnum 4: tune3.mod  ("reggadelia", bonus rounds)
    Rave4 = 4,      // modnum 5: rave4.mod  ("tune4", levels 1..16 iconic T2K theme!)
    Temp16 = 5,     // modnum 6: tune5.mod  ("temp16", levels 33..48)
    Thrash5 = 6,    // modnum 7: tune12.mod ("thrash5", levels 49..64)
}

impl MusicTrack {
    pub const ALL: [MusicTrack; 7] = [
        MusicTrack::Theme,
        MusicTrack::Temp20,
        MusicTrack::Floaty,
        MusicTrack::Reggadelia,
        MusicTrack::Rave4,
        MusicTrack::Temp16,
        MusicTrack::Thrash5,
    ];

    pub fn filename(self) -> &'static str {
        match self {
            MusicTrack::Theme => "tune13.mod",
            MusicTrack::Temp20 => "tune7.mod",
            MusicTrack::Floaty => "tune1.mod",
            MusicTrack::Reggadelia => "tune3.mod",
            MusicTrack::Rave4 => "rave4.mod",
            MusicTrack::Temp16 => "tune5.mod",
            MusicTrack::Thrash5 => "tune12.mod",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            MusicTrack::Theme => "TUNE13 (THEME)",
            MusicTrack::Temp20 => "TUNE7 (TEMP20)",
            MusicTrack::Floaty => "TUNE1 (FLOATY)",
            MusicTrack::Reggadelia => "TUNE3 (REGGADELIA)",
            MusicTrack::Rave4 => "RAVE4 (MIND'S EYE)",
            MusicTrack::Temp16 => "TUNE5 (TEMP16)",
            MusicTrack::Thrash5 => "TUNE12 (THRASH5)",
        }
    }

    /// Authentic `webtunes` mapping from `yak.s:8636-8641` & `19152`:
    /// `webtunes: dc.b 5, 2, 6, 7, 5, 2, 6, 7` (1-based `modnum`, indexed by `(level-1)/16`).
    pub fn for_level(level_1based: usize) -> Self {
        const WEBTUNES: [MusicTrack; 4] = [
            MusicTrack::Rave4,   // 5 (levels 1-16)
            MusicTrack::Temp20,  // 2 (levels 17-32)
            MusicTrack::Temp16,  // 6 (levels 33-48)
            MusicTrack::Thrash5, // 7 (levels 49-64)
        ];
        WEBTUNES[(level_1based.saturating_sub(1) / 16) % WEBTUNES.len()]
    }

    pub fn next(self) -> Self {
        let idx = (self as usize + 1) % Self::ALL.len();
        Self::ALL[idx]
    }
}

/// High-level game audio events mapped directly to Tempest 2000's 30 original SFX (`images_sounds.s:132-161`).
#[derive(Clone, Copy, Debug)]
pub enum SoundEvent {
    PlayerShot { pan: f32 },
    PoweredShot { pan: f32 },
    PlayerJump { pan: f32 },
    Superzapper,
    ExplosionNormal { pan: f32 },
    ExplosionLarge { pan: f32 },
    TankerSplit { pan: f32 },
    SpikeTink { pan: f32 },
    ShieldHit { pan: f32 },
    PulsarPulse { pan: f32 },
    PowerUpSpawn,
    PowerUpCollect,
    VoiceExcellent,
    VoiceSuperzapperRecharge,
    VoiceYes,
    VoiceOneUp,
    VoiceScream,
    LevelCleared,
    WarpZoom,
    PlayerDeath,
    MenuBlip,
}

#[derive(Clone)]
pub struct SfxSample {
    #[allow(dead_code)]
    pub name: String,
    pub period: u16,
    pub data: Arc<Vec<f32>>,
}

struct ActiveVoice {
    data: Arc<Vec<f32>>,
    pos: f64,
    step: f64,
    gain_l: f32,
    gain_r: f32,
}

struct MixerState {
    mod_player: ModPlayer,
    voices: Vec<ActiveVoice>,
    music_gain: f32,
    sfx_gain: f32,
    music_enabled: bool,
}

enum AudioCmd {
    SetSong(Option<Arc<ModSong>>),
    SetMusicEnabled(bool),
    PlayVoice(ActiveVoice),
}

impl MixerState {
    fn drain_commands(&mut self, queue: &Mutex<Vec<AudioCmd>>) {
        let Ok(mut q) = queue.try_lock() else {
            return;
        };
        if q.is_empty() {
            return;
        }
        for cmd in q.drain(..) {
            match cmd {
                AudioCmd::SetSong(song) => self.mod_player.set_song(song),
                AudioCmd::SetMusicEnabled(on) => self.music_enabled = on,
                AudioCmd::PlayVoice(v) => {
                    if self.voices.len() >= 16 {
                        self.voices.remove(0);
                    }
                    self.voices.push(v);
                }
            }
        }
    }
}

pub struct AudioBank {
    pub mods: [Option<Arc<ModSong>>; 7],
    pub sfx: Vec<SfxSample>, // 30 entries (0..29) matching `samples/01`..`30`
}

impl AudioBank {
    pub fn load(assets_dir: &Path) -> Self {
        let sounds_dir = assets_dir.join("sounds");

        // Load all 7 authentic `.mod` tracks
        let mods = MusicTrack::ALL.map(|track| {
            let p = sounds_dir.join(track.filename());
            match fs::read(&p) {
                Ok(bytes) => match ModSong::parse(&bytes) {
                    Ok(song) => Some(Arc::new(song)),
                    Err(err) => {
                        eprintln!("warning: failed to parse {}: {}", p.display(), err);
                        None
                    }
                },
                Err(err) => {
                    eprintln!("warning: could not load {}: {}", p.display(), err);
                    None
                }
            }
        });

        // Parse 40-byte entries from `sound_samples_table.bin` for exact default periods & names
        let tbl_bytes = fs::read(sounds_dir.join("sound_samples_table.bin")).unwrap_or_default();
        let mut sfx = Vec::with_capacity(30);
        for idx in 0..30 {
            let (name, period) = if (idx + 1) * 40 <= tbl_bytes.len() {
                let e = &tbl_bytes[idx * 40..(idx + 1) * 40];
                let name = e[0..20]
                    .iter()
                    .take_while(|&&b| b != 0)
                    .map(|&b| b as char)
                    .collect::<String>()
                    .trim()
                    .to_string();
                let period = u16::from_be_bytes([e[22], e[23]]).max(60);
                (name, period)
            } else {
                (format!("sfx_{:02}", idx), 0x01AC)
            };

            let sample_path = sounds_dir.join("samples").join(format!("{:02}", idx + 1));
            let data: Vec<f32> = match fs::read(&sample_path) {
                Ok(raw) => raw.iter().map(|&b| (b as i8) as f32 / 128.0).collect(),
                Err(_) => Vec::new(),
            };
            sfx.push(SfxSample {
                name,
                period,
                data: Arc::new(data),
            });
        }

        Self { mods, sfx }
    }
}

pub struct AudioEngine {
    bank: AudioBank,
    /// Tiny lock-free-style command queue: held for nanoseconds by main/audio threads,
    /// eliminating all mutex contention during `ModPlayer` synthesis!
    cmd_queue: Arc<Mutex<Vec<AudioCmd>>>,
    muted: Arc<AtomicBool>,
    music_enabled: bool,
    sample_rate: f64,
    current_track: Option<MusicTrack>,
    _stream: Option<Stream>,
}

impl AudioEngine {
    pub fn new(assets_dir: &Path) -> Self {
        let bank = AudioBank::load(assets_dir);
        let muted = Arc::new(AtomicBool::new(false));
        let cmd_queue = Arc::new(Mutex::new(Vec::with_capacity(32)));

        let (sample_rate, stream) = Self::init_stream(cmd_queue.clone(), muted.clone());
        Self {
            bank,
            cmd_queue,
            muted,
            music_enabled: true,
            sample_rate,
            current_track: None,
            _stream: stream,
        }
    }

    fn init_stream(
        cmd_queue: Arc<Mutex<Vec<AudioCmd>>>,
        muted: Arc<AtomicBool>,
    ) -> (f64, Option<Stream>) {
        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            eprintln!("info: no audio output device found; running in silent mode");
            return (44100.0, None);
        };

        let Ok(supported) = device.default_output_config() else {
            eprintln!("info: could not query default audio config; running in silent mode");
            return (44100.0, None);
        };

        let sample_rate = supported.sample_rate().0 as f64;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        // MixerState is exclusively owned by the real-time cpal audio callback thread!
        let mut mixer = MixerState {
            mod_player: ModPlayer::new(sample_rate),
            voices: Vec::with_capacity(16),
            music_gain: 0.72,
            sfx_gain: 0.85,
            music_enabled: true,
        };

        let err_fn = |err| eprintln!("audio stream error: {}", err);

        let stream_res = match sample_format {
            SampleFormat::F32 => device.build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    fill_buffer_f32(data, channels, &mut mixer, &cmd_queue, &muted);
                },
                err_fn,
                None,
            ),
            SampleFormat::I16 => device.build_output_stream(
                &config,
                move |data: &mut [i16], _| {
                    fill_buffer_i16(data, channels, &mut mixer, &cmd_queue, &muted);
                },
                err_fn,
                None,
            ),
            SampleFormat::U16 => device.build_output_stream(
                &config,
                move |data: &mut [u16], _| {
                    fill_buffer_u16(data, channels, &mut mixer, &cmd_queue, &muted);
                },
                err_fn,
                None,
            ),
            _ => {
                eprintln!("info: unsupported audio sample format; running in silent mode");
                return (sample_rate, None);
            }
        };

        match stream_res {
            Ok(stream) => {
                if let Err(err) = stream.play() {
                    eprintln!("warning: could not start audio stream: {}", err);
                    return (sample_rate, None);
                }
                (sample_rate, Some(stream))
            }
            Err(err) => {
                eprintln!("warning: could not open audio output stream: {}", err);
                (sample_rate, None)
            }
        }
    }

    pub fn play_music(&mut self, track: MusicTrack) {
        if self.current_track == Some(track) {
            return;
        }
        self.current_track = Some(track);
        let song = self.bank.mods[track as usize].clone();
        if let Ok(mut q) = self.cmd_queue.lock() {
            q.push(AudioCmd::SetSong(song));
        }
    }

    pub fn current_track(&self) -> Option<MusicTrack> {
        self.current_track
    }

    pub fn next_track(&mut self) -> MusicTrack {
        let next = self
            .current_track
            .map(|t| t.next())
            .unwrap_or(MusicTrack::Rave4);
        self.play_music(next);
        next
    }

    pub fn toggle_mute(&mut self) -> bool {
        let prev = self.muted.load(Ordering::Relaxed);
        self.muted.store(!prev, Ordering::Relaxed);
        !prev
    }

    pub fn toggle_music(&mut self) -> bool {
        self.music_enabled = !self.music_enabled;
        if let Ok(mut q) = self.cmd_queue.lock() {
            q.push(AudioCmd::SetMusicEnabled(self.music_enabled));
        }
        self.music_enabled
    }

    pub fn play_event(&mut self, event: SoundEvent) {
        match event {
            // Exact SFX IDs from `yak.s` & `images_sounds.s:132-161`
            SoundEvent::PlayerShot { pan } => self.play_raw(5, None, 0.55, pan),
            SoundEvent::PoweredShot { pan } => self.play_raw(11, None, 0.60, pan),
            SoundEvent::PlayerJump { pan } => self.play_raw(6, None, 0.72, pan),
            SoundEvent::Superzapper => {
                self.play_raw(7, None, 0.90, 0.0);
            }
            SoundEvent::ExplosionNormal { pan } => self.play_raw(16, None, 0.72, pan),
            SoundEvent::ExplosionLarge { pan } => self.play_raw(10, None, 0.85, pan),
            SoundEvent::TankerSplit { pan } => {
                // `yak.s:11661`: sfx #$11 (17, Extra Explosion) at pitch 60 & 61 -> rich stereo burst
                self.play_raw(17, Some(0x0120), 0.70, pan);
            }
            SoundEvent::SpikeTink { pan } => self.play_raw(13, None, 0.55, pan),
            SoundEvent::ShieldHit { pan } => self.play_raw(20, None, 0.70, pan),
            SoundEvent::PulsarPulse { pan } => self.play_raw(19, None, 0.55, pan),
            SoundEvent::PowerUpSpawn => self.play_raw(9, Some(428), 0.55, 0.0),
            SoundEvent::PowerUpCollect => self.play_raw(12, None, 0.85, 0.0),
            SoundEvent::VoiceExcellent => {
                // `yak.s:10690` (`sayex`): double-tracked slightly detuned ($160 + $162) stereo chorus!
                self.play_raw(21, Some(0x0160), 0.70, -0.25);
                self.play_raw(21, Some(0x0162), 0.70, 0.25);
            }
            SoundEvent::VoiceSuperzapperRecharge => {
                // `yak.s:14157`: sfx 22 doubled
                self.play_raw(22, Some(0x0160), 0.75, -0.2);
                self.play_raw(22, Some(0x0163), 0.75, 0.2);
            }
            SoundEvent::VoiceYes => {
                self.play_raw(26, Some(0x0160), 0.80, 0.0);
            }
            SoundEvent::VoiceOneUp => {
                self.play_raw(24, Some(0x0160), 0.85, 0.0);
            }
            SoundEvent::VoiceScream => {
                self.play_raw(25, Some(0x0180), 0.85, 0.0);
            }
            SoundEvent::LevelCleared => self.play_raw(8, None, 0.85, 0.0),
            SoundEvent::WarpZoom => self.play_raw(9, None, 0.80, 0.0),
            SoundEvent::PlayerDeath => {
                self.play_raw(3, None, 0.85, 0.0);
                self.play_raw(10, None, 0.65, 0.0);
            }
            SoundEvent::MenuBlip => self.play_raw(28, Some(0x0160), 0.55, 0.0),
        }
    }

    fn play_raw(&mut self, sfx_idx: usize, period_override: Option<u16>, gain: f32, pan: f32) {
        let Some(smp) = self.bank.sfx.get(sfx_idx) else {
            return;
        };
        if smp.data.is_empty() {
            return;
        }
        let period = period_override.unwrap_or(smp.period).max(60) as f64;
        let hz = AMIGA_PAL_CLOCK / period;
        let step = hz / self.sample_rate;

        let p = pan.clamp(-1.0, 1.0);
        let gain_l = gain * ((1.0 - p) * 0.5).sqrt();
        let gain_r = gain * ((1.0 + p) * 0.5).sqrt();

        if let Ok(mut q) = self.cmd_queue.lock() {
            q.push(AudioCmd::PlayVoice(ActiveVoice {
                data: smp.data.clone(),
                pos: 0.0,
                step,
                gain_l,
                gain_r,
            }));
        }
    }
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    if x > 0.92 {
        0.92 + (x - 0.92) * 0.25
    } else if x < -0.92 {
        -0.92 + (x + 0.92) * 0.25
    } else {
        x
    }
    .clamp(-1.0, 1.0)
}

fn mix_frame(m: &mut MixerState) -> (f32, f32) {
    let (mut l, mut r) = if m.music_enabled {
        let (ml, mr) = m.mod_player.next_stereo();
        (ml * m.music_gain, mr * m.music_gain)
    } else {
        (0.0, 0.0)
    };

    let mut i = 0;
    while i < m.voices.len() {
        let v = &mut m.voices[i];
        let idx0 = v.pos as usize;
        if idx0 >= v.data.len() {
            m.voices.swap_remove(i);
            continue;
        }
        let frac = (v.pos - idx0 as f64) as f32;
        let s0 = v.data[idx0];
        let s1 = if idx0 + 1 < v.data.len() {
            v.data[idx0 + 1]
        } else {
            s0
        };
        let val = (s0 + (s1 - s0) * frac) * m.sfx_gain;
        l += val * v.gain_l;
        r += val * v.gain_r;

        v.pos += v.step;
        if v.pos >= v.data.len() as f64 {
            m.voices.swap_remove(i);
        } else {
            i += 1;
        }
    }

    (soft_clip(l), soft_clip(r))
}

fn fill_buffer_f32(
    out: &mut [f32],
    channels: usize,
    m: &mut MixerState,
    cmd_queue: &Mutex<Vec<AudioCmd>>,
    muted: &AtomicBool,
) {
    m.drain_commands(cmd_queue);
    if muted.load(Ordering::Relaxed) || channels == 0 {
        out.fill(0.0);
        return;
    }
    for frame in out.chunks_mut(channels) {
        let (l, r) = mix_frame(m);
        if channels == 1 {
            frame[0] = (l + r) * 0.5;
        } else {
            frame[0] = l;
            frame[1] = r;
            for ch in frame.iter_mut().skip(2) {
                *ch = 0.0;
            }
        }
    }
}

fn fill_buffer_i16(
    out: &mut [i16],
    channels: usize,
    m: &mut MixerState,
    cmd_queue: &Mutex<Vec<AudioCmd>>,
    muted: &AtomicBool,
) {
    m.drain_commands(cmd_queue);
    if muted.load(Ordering::Relaxed) || channels == 0 {
        out.fill(0);
        return;
    }
    for frame in out.chunks_mut(channels) {
        let (l, r) = mix_frame(m);
        if channels == 1 {
            frame[0] = (((l + r) * 0.5) * 32767.0) as i16;
        } else {
            frame[0] = (l * 32767.0) as i16;
            frame[1] = (r * 32767.0) as i16;
            for ch in frame.iter_mut().skip(2) {
                *ch = 0;
            }
        }
    }
}

fn fill_buffer_u16(
    out: &mut [u16],
    channels: usize,
    m: &mut MixerState,
    cmd_queue: &Mutex<Vec<AudioCmd>>,
    muted: &AtomicBool,
) {
    m.drain_commands(cmd_queue);
    if muted.load(Ordering::Relaxed) || channels == 0 {
        out.fill(32768);
        return;
    }
    for frame in out.chunks_mut(channels) {
        let (l, r) = mix_frame(m);
        if channels == 1 {
            frame[0] = ((((l + r) * 0.5) * 0.5 + 0.5) * 65535.0) as u16;
        } else {
            frame[0] = ((l * 0.5 + 0.5) * 65535.0) as u16;
            frame[1] = ((r * 0.5 + 0.5) * 65535.0) as u16;
            for ch in frame.iter_mut().skip(2) {
                *ch = 32768;
            }
        }
    }
}
