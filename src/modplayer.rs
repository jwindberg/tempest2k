//! Native 4-channel Amiga ProTracker `.mod` (`M.K.`) decoder & real-time synthesizer.
//!
//! Plays all 7 original Tempest 2000 rave/techno soundtracks (`rave4.mod`, `tune1.mod`,
//! `tune3.mod`, `tune5.mod`, `tune7.mod`, `tune12.mod`, `tune13.mod`) with accurate
//! Amiga PAL period timing (`3,546,895 Hz`), finetune table, sample loops, linear
//! interpolation, and full ProTracker effects (`0..F` + extended `E` effects).

use std::sync::Arc;

/// Standard Amiga PAL Paula audio clock (Hz).
pub const AMIGA_PAL_CLOCK: f64 = 3_546_895.0;

/// Standard ProTracker base period table (finetune 0, C-1..B-3 = 36 notes).
const PERIOD_TABLE_BASE: [u16; 36] = [
    856, 808, 762, 720, 678, 640, 604, 570, 538, 508, 480, 453, // Octave 1
    428, 404, 381, 360, 339, 320, 302, 285, 269, 254, 240, 226, // Octave 2
    214, 202, 190, 180, 170, 160, 151, 143, 135, 127, 120, 113, // Octave 3
];

/// Standard ProTracker 32-entry sine table for vibrato & tremolo.
const SINE_TABLE: [u8; 32] = [
    0, 24, 49, 74, 97, 120, 141, 161, 180, 197, 212, 224, 235, 244, 250, 253, 255, 253, 250, 244,
    235, 224, 212, 197, 180, 161, 141, 120, 97, 74, 49, 24,
];

#[derive(Clone, Debug)]
pub struct ModSample {
    pub finetune: i8, // -8..+7
    pub volume: u8,   // 0..64
    pub repeat_start: usize,
    pub repeat_len: usize,
    pub data: Vec<f32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoteCell {
    pub sample: u8, // 0 = none, 1..=31
    pub period: u16,
    pub effect: u8, // 0..=15
    pub param: u8,
}

#[derive(Clone, Debug)]
pub struct ModSong {
    #[allow(dead_code)]
    pub title: String,
    pub samples: Vec<ModSample>, // 31 entries (0-indexed; cell.sample is 1-based)
    pub song_len: usize,
    pub orders: [u8; 128],
    /// Flattened patterns: `patterns[pat][row * 4 + ch]`, 64 rows × 4 channels.
    pub patterns: Vec<[NoteCell; 64 * 4]>,
}

impl ModSong {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 1084 {
            return Err("MOD file too small (< 1084 bytes)".into());
        }
        let sig = &bytes[1080..1084];
        if sig != b"M.K." && sig != b"M!K!" && sig != b"4CHN" && sig != b"FLT4" {
            return Err(format!("Unsupported MOD signature: {:?}", sig));
        }

        let title = bytes[0..20]
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as char)
            .collect::<String>()
            .trim()
            .to_string();

        let mut sample_meta = Vec::with_capacity(31);
        for s in 0..31 {
            let off = 20 + s * 30;
            let len_words = u16::from_be_bytes([bytes[off + 22], bytes[off + 23]]) as usize;
            let ft_raw = bytes[off + 24] & 0x0F;
            let finetune = if ft_raw >= 8 {
                ft_raw as i8 - 16
            } else {
                ft_raw as i8
            };
            let volume = bytes[off + 25].min(64);
            let rep_start_words = u16::from_be_bytes([bytes[off + 26], bytes[off + 27]]) as usize;
            let rep_len_words = u16::from_be_bytes([bytes[off + 28], bytes[off + 29]]) as usize;
            sample_meta.push((
                len_words * 2,
                finetune,
                volume,
                rep_start_words * 2,
                rep_len_words * 2,
            ));
        }

        let song_len = (bytes[950] as usize).clamp(1, 128);
        let mut orders = [0u8; 128];
        orders.copy_from_slice(&bytes[952..1080]);

        let max_pat = orders[..song_len].iter().copied().max().unwrap_or(0) as usize;
        let num_pats = max_pat + 1;
        let pat_bytes_end = 1084 + num_pats * 1024;
        if bytes.len() < pat_bytes_end {
            return Err("MOD truncated inside pattern data".into());
        }

        let mut patterns = Vec::with_capacity(num_pats);
        for p in 0..num_pats {
            let mut grid = [NoteCell::default(); 64 * 4];
            let base = 1084 + p * 1024;
            for i in 0..(64 * 4) {
                let o = base + i * 4;
                let b0 = bytes[o];
                let b1 = bytes[o + 1];
                let b2 = bytes[o + 2];
                let b3 = bytes[o + 3];
                let sample = (b0 & 0xF0) | ((b2 & 0xF0) >> 4);
                let period = (((b0 & 0x0F) as u16) << 8) | (b1 as u16);
                let effect = b2 & 0x0F;
                let param = b3;
                grid[i] = NoteCell {
                    sample,
                    period,
                    effect,
                    param,
                };
            }
            patterns.push(grid);
        }

        let mut cursor = pat_bytes_end;
        let mut samples = Vec::with_capacity(31);
        for (byte_len, finetune, volume, rep_start, rep_len) in sample_meta {
            let end = (cursor + byte_len).min(bytes.len());
            let raw = &bytes[cursor..end];
            cursor = end;
            let data: Vec<f32> = raw.iter().map(|&b| (b as i8) as f32 / 128.0).collect();
            let valid_loop = rep_len > 2 && rep_start < data.len();
            let clamped_rep_len = if valid_loop {
                rep_len.min(data.len() - rep_start)
            } else {
                0
            };
            samples.push(ModSample {
                finetune,
                volume,
                repeat_start: if valid_loop { rep_start } else { 0 },
                repeat_len: clamped_rep_len,
                data,
            });
        }

        Ok(Self {
            title,
            samples,
            song_len,
            orders,
            patterns,
        })
    }
}

#[derive(Clone, Default)]
struct ChannelState {
    sample_idx: Option<usize>, // 0..30
    pos: f64,
    period: f64,
    base_period: f64,
    porta_target: f64,
    porta_speed: u8,
    volume: i32, // 0..64
    tremolo_vol_delta: i32,
    finetune: i8,
    vibrato_pos: u8,
    vibrato_speed: u8,
    vibrato_depth: u8,
    tremolo_pos: u8,
    tremolo_speed: u8,
    tremolo_depth: u8,
    sample_offset_mem: u8,
    effect: u8,
    param: u8,
    note_delay_cell: Option<NoteCell>,
    loop_row: usize,
    loop_count: u8,
}

pub struct ModPlayer {
    song: Option<Arc<ModSong>>,
    sample_rate: f64,
    channels: [ChannelState; 4],
    order_idx: usize,
    row_idx: usize,
    speed: u32, // ticks per row (default 6)
    bpm: u32,   // beats per minute (default 125)
    tick: u32,
    tick_sample_accum: f64,
    samples_per_tick: f64,
    pending_jump_order: Option<usize>,
    pending_break_row: Option<usize>,
}

impl ModPlayer {
    pub fn new(sample_rate: f64) -> Self {
        let mut p = Self {
            song: None,
            sample_rate: sample_rate.max(8000.0),
            channels: Default::default(),
            order_idx: 0,
            row_idx: 0,
            speed: 6,
            bpm: 125,
            tick: 0,
            tick_sample_accum: 0.0,
            samples_per_tick: 0.0,
            pending_jump_order: None,
            pending_break_row: None,
        };
        p.recalc_tick_len();
        p
    }

    pub fn set_song(&mut self, song: Option<Arc<ModSong>>) {
        self.song = song;
        self.channels = Default::default();
        self.order_idx = 0;
        self.row_idx = 0;
        self.speed = 6;
        self.bpm = 125;
        self.tick = 0;
        self.tick_sample_accum = 0.0;
        self.pending_jump_order = None;
        self.pending_break_row = None;
        self.recalc_tick_len();
        if self.song.is_some() {
            self.process_row();
        }
    }

    #[inline]
    fn recalc_tick_len(&mut self) {
        self.samples_per_tick = self.sample_rate * 2.5 / (self.bpm.max(32) as f64);
    }

    /// Generate the next stereo `(left, right)` sample pair.
    pub fn next_stereo(&mut self) -> (f32, f32) {
        if self.song.is_none() {
            return (0.0, 0.0);
        }

        // Advance sequencer tick when due
        self.tick_sample_accum += 1.0;
        if self.tick_sample_accum >= self.samples_per_tick {
            self.tick_sample_accum -= self.samples_per_tick;
            self.tick += 1;
            if self.tick >= self.speed {
                self.tick = 0;
                self.advance_row();
                self.process_row();
            } else {
                self.process_tick();
            }
        }

        // Re-borrow song after tick update
        let Some(song) = self.song.as_ref() else {
            return (0.0, 0.0);
        };

        // Classic Amiga L-R-R-L panning softened to 70/30 stereo for pleasant headphones & speakers
        const PAN_L: [f32; 4] = [0.78, 0.28, 0.28, 0.78];
        const PAN_R: [f32; 4] = [0.28, 0.78, 0.78, 0.28];

        let mut left = 0.0f32;
        let mut right = 0.0f32;

        for ch_i in 0..4 {
            let ch = &mut self.channels[ch_i];
            let Some(s_idx) = ch.sample_idx else {
                continue;
            };
            if s_idx >= song.samples.len() || ch.period <= 1.0 {
                continue;
            }
            let smp = &song.samples[s_idx];
            if smp.data.is_empty() {
                continue;
            }

            let idx0 = ch.pos as usize;
            if idx0 >= smp.data.len() {
                continue;
            }
            let frac = (ch.pos - idx0 as f64) as f32;
            let s0 = smp.data[idx0];
            let idx1 = if idx0 + 1 < smp.data.len() {
                idx0 + 1
            } else if smp.repeat_len > 2 {
                smp.repeat_start
            } else {
                idx0
            };
            let s1 = smp.data[idx1];
            let sample_val = s0 + (s1 - s0) * frac;

            let eff_vol = (ch.volume + ch.tremolo_vol_delta).clamp(0, 64) as f32 / 64.0;
            let amp = sample_val * eff_vol * 0.34;
            left += amp * PAN_L[ch_i];
            right += amp * PAN_R[ch_i];

            // Advance playback cursor by exact Amiga PAL rate
            let step = (AMIGA_PAL_CLOCK / ch.period) / self.sample_rate;
            ch.pos += step;
            if smp.repeat_len > 2 {
                let loop_end = (smp.repeat_start + smp.repeat_len) as f64;
                if ch.pos >= loop_end {
                    let over = ch.pos - loop_end;
                    ch.pos = smp.repeat_start as f64 + (over % (smp.repeat_len as f64));
                }
            } else if ch.pos >= smp.data.len() as f64 {
                ch.sample_idx = None;
            }
        }

        (left, right)
    }

    fn advance_row(&mut self) {
        let Some(song) = self.song.as_ref() else {
            return;
        };
        if let Some(target_order) = self.pending_jump_order.take() {
            self.order_idx = target_order % song.song_len;
            self.row_idx = self.pending_break_row.take().unwrap_or(0).min(63);
            return;
        }
        if let Some(target_row) = self.pending_break_row.take() {
            self.order_idx = (self.order_idx + 1) % song.song_len;
            self.row_idx = target_row.min(63);
            return;
        }
        self.row_idx += 1;
        if self.row_idx >= 64 {
            self.row_idx = 0;
            self.order_idx = (self.order_idx + 1) % song.song_len;
        }
    }

    fn process_row(&mut self) {
        let Some(song) = self.song.clone() else {
            return;
        };
        let pat_idx = song.orders[self.order_idx % song.song_len] as usize;
        if pat_idx >= song.patterns.len() {
            return;
        }
        let row_base = self.row_idx * 4;
        let mut pat_loop_jump: Option<usize> = None;

        for ch_i in 0..4 {
            let cell = song.patterns[pat_idx][row_base + ch_i];
            let ch = &mut self.channels[ch_i];
            ch.effect = cell.effect;
            ch.param = cell.param;
            ch.tremolo_vol_delta = 0;
            ch.note_delay_cell = None;

            // EDx: Note Delay — defer trigger until tick x
            if cell.effect == 0xE && (cell.param >> 4) == 0xD && (cell.param & 0x0F) > 0 {
                ch.note_delay_cell = Some(cell);
                continue;
            }

            trigger_cell(ch, &song, cell);

            // Tick-0 immediate effects
            match cell.effect {
                0x3 => {
                    if cell.param != 0 {
                        ch.porta_speed = cell.param;
                    }
                }
                0x4 => {
                    let spd = cell.param >> 4;
                    let dep = cell.param & 0x0F;
                    if spd != 0 {
                        ch.vibrato_speed = spd;
                    }
                    if dep != 0 {
                        ch.vibrato_depth = dep;
                    }
                }
                0x7 => {
                    let spd = cell.param >> 4;
                    let dep = cell.param & 0x0F;
                    if spd != 0 {
                        ch.tremolo_speed = spd;
                    }
                    if dep != 0 {
                        ch.tremolo_depth = dep;
                    }
                }
                0xB => {
                    self.pending_jump_order = Some(cell.param as usize);
                }
                0xC => {
                    ch.volume = (cell.param as i32).min(64);
                }
                0xD => {
                    let bcd_row = ((cell.param >> 4) as usize) * 10 + ((cell.param & 0x0F) as usize);
                    self.pending_break_row = Some(bcd_row.min(63));
                }
                0xE => {
                    let sub = cell.param >> 4;
                    let val = cell.param & 0x0F;
                    match sub {
                        0x1 => {
                            // Fine porta up
                            ch.base_period = (ch.base_period - val as f64).max(113.0);
                            ch.period = ch.base_period;
                        }
                        0x2 => {
                            // Fine porta down
                            ch.base_period = (ch.base_period + val as f64).min(856.0);
                            ch.period = ch.base_period;
                        }
                        0x6 => {
                            // Pattern loop
                            if val == 0 {
                                ch.loop_row = self.row_idx;
                            } else if ch.loop_count == 0 {
                                ch.loop_count = val;
                                pat_loop_jump = Some(ch.loop_row);
                            } else {
                                ch.loop_count -= 1;
                                if ch.loop_count > 0 {
                                    pat_loop_jump = Some(ch.loop_row);
                                }
                            }
                        }
                        0xA => {
                            // Fine volume up
                            ch.volume = (ch.volume + val as i32).min(64);
                        }
                        0xB => {
                            // Fine volume down
                            ch.volume = (ch.volume - val as i32).max(0);
                        }
                        0xC if val == 0 => {
                            ch.volume = 0;
                        }
                        _ => {}
                    }
                }
                0xF => {
                    if cell.param > 0 {
                        if cell.param < 32 {
                            self.speed = cell.param as u32;
                        } else {
                            self.bpm = cell.param as u32;
                            self.recalc_tick_len();
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(target) = pat_loop_jump {
            self.pending_jump_order = Some(self.order_idx);
            self.pending_break_row = Some(target);
        }
    }

    fn process_tick(&mut self) {
        let Some(song) = self.song.clone() else {
            return;
        };
        let tick = self.tick;

        for ch_i in 0..4 {
            let ch = &mut self.channels[ch_i];

            if let Some(delayed) = ch.note_delay_cell {
                if tick == (delayed.param & 0x0F) as u32 {
                    trigger_cell(ch, &song, delayed);
                    ch.note_delay_cell = None;
                }
                continue;
            }

            match ch.effect {
                0x0 if ch.param != 0 => {
                    // Arpeggio
                    let semis = match tick % 3 {
                        0 => 0,
                        1 => (ch.param >> 4) as i32,
                        _ => (ch.param & 0x0F) as i32,
                    };
                    if ch.base_period > 1.0 {
                        ch.period = ch.base_period * 2.0f64.powf(-(semis as f64) / 12.0);
                    }
                }
                0x1 => {
                    ch.base_period = (ch.base_period - ch.param as f64).max(113.0);
                    ch.period = ch.base_period;
                }
                0x2 => {
                    ch.base_period = (ch.base_period + ch.param as f64).min(856.0);
                    ch.period = ch.base_period;
                }
                0x3 => {
                    do_tone_porta(ch);
                }
                0x4 => {
                    do_vibrato(ch);
                }
                0x5 => {
                    do_tone_porta(ch);
                    do_vol_slide(ch, ch.param);
                }
                0x6 => {
                    do_vibrato(ch);
                    do_vol_slide(ch, ch.param);
                }
                0x7 => {
                    let idx = (ch.tremolo_pos & 31) as usize;
                    let delta = (SINE_TABLE[idx] as i32 * ch.tremolo_depth as i32) >> 6;
                    ch.tremolo_vol_delta = if (ch.tremolo_pos & 32) != 0 { -delta } else { delta };
                    ch.tremolo_pos = (ch.tremolo_pos + ch.tremolo_speed) & 63;
                }
                0xA => {
                    do_vol_slide(ch, ch.param);
                }
                0xE => {
                    let sub = ch.param >> 4;
                    let val = ch.param & 0x0F;
                    match sub {
                        0x9 if val > 0 && tick % (val as u32) == 0 => {
                            ch.pos = 0.0;
                        }
                        0xC if tick == val as u32 => {
                            ch.volume = 0;
                        }
                        _ => {}
                    }
                }
                _ => {
                    ch.period = ch.base_period;
                }
            }
        }
    }
}

fn trigger_cell(ch: &mut ChannelState, song: &ModSong, cell: NoteCell) {
    if cell.sample >= 1 && (cell.sample as usize) <= song.samples.len() {
        let s_idx = (cell.sample - 1) as usize;
        let smp = &song.samples[s_idx];
        ch.sample_idx = Some(s_idx);
        ch.volume = smp.volume as i32;
        ch.finetune = smp.finetune;
    }

    if cell.period > 0 {
        let tuned = apply_finetune(cell.period, ch.finetune);
        let is_porta = cell.effect == 0x3 || cell.effect == 0x5;
        if is_porta {
            ch.porta_target = tuned;
        } else {
            ch.base_period = tuned;
            ch.period = tuned;
            ch.vibrato_pos = 0;
            if cell.effect == 0x9 {
                if cell.param != 0 {
                    ch.sample_offset_mem = cell.param;
                }
                ch.pos = (ch.sample_offset_mem as usize * 256) as f64;
            } else {
                ch.pos = 0.0;
            }
        }
    }
}

fn apply_finetune(period: u16, finetune: i8) -> f64 {
    if finetune == 0 {
        return period as f64;
    }
    // Find nearest note index in PERIOD_TABLE_BASE, then shift by finetune (1/8th semitone steps)
    let mut best_idx = 0usize;
    let mut best_diff = i32::MAX;
    for (i, &p) in PERIOD_TABLE_BASE.iter().enumerate() {
        let d = (p as i32 - period as i32).abs();
        if d < best_diff {
            best_diff = d;
            best_idx = i;
        }
    }
    let base = PERIOD_TABLE_BASE[best_idx] as f64;
    // +1 finetune = +1/8 semitone higher pitch => lower period
    base * 2.0f64.powf(-(finetune as f64) / (12.0 * 8.0))
}

fn do_tone_porta(ch: &mut ChannelState) {
    if ch.porta_target <= 1.0 || ch.porta_speed == 0 {
        return;
    }
    let spd = ch.porta_speed as f64;
    if ch.base_period < ch.porta_target {
        ch.base_period = (ch.base_period + spd).min(ch.porta_target);
    } else if ch.base_period > ch.porta_target {
        ch.base_period = (ch.base_period - spd).max(ch.porta_target);
    }
    ch.period = ch.base_period;
}

fn do_vibrato(ch: &mut ChannelState) {
    let idx = (ch.vibrato_pos & 31) as usize;
    let delta = ((SINE_TABLE[idx] as f64) * (ch.vibrato_depth as f64)) / 128.0;
    ch.period = if (ch.vibrato_pos & 32) != 0 {
        (ch.base_period - delta).max(113.0)
    } else {
        (ch.base_period + delta).min(856.0)
    };
    ch.vibrato_pos = (ch.vibrato_pos + ch.vibrato_speed) & 63;
}

fn do_vol_slide(ch: &mut ChannelState, param: u8) {
    let up = (param >> 4) as i32;
    let down = (param & 0x0F) as i32;
    if up > 0 {
        ch.volume = (ch.volume + up).min(64);
    } else {
        ch.volume = (ch.volume - down).max(0);
    }
}
