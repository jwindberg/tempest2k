//! Tempest 2000 60 Hz core game engine (`Frame` & `mainloop` recreation from `yak.s`).
//!
//! Includes:
//! - Title & mode/level select (`Tempest 2000`, `Traditional`, `Tempest Plus`, `Tempest Duel`,
//!   `Beastly Mode`) + live idle **Attract / Demo AI**
//! - Authentic 8-pose walking claw (`sclaw0..7` / `gsclaw0..7`) with both D-pad acceleration
//!   AND direct rotary/spinner delta (`rot_cum`) + interactive `rotset` calibration screen
//! - Faster Jaguar power-up pacing, Particle Laser, Jump (with unlock hint), AI Droid,
//!   Superzapper (2-stage + recharge), Warp Tokens, 1UP, expanding `pring` shockwave rings,
//!   and victory fireworks (`make_fw`)
//! - All enemies: Flippers (with 180° rail-tumbling & **Claw Capture** rescue!), Super Flippers,
//!   Tankers (Flipper/Fuse/Pulsar), Spikers & Spikes, Fuseballs, Pulsars, Demon Heads,
//!   **Mirror** (shot reflection!), and hostile **Enemy AI Droid**
//! - **Melt-O-Vision** screen feedback transitions + all **3 Bonus Rounds** (Ring Tunnel,
//!   Starplane, Melt-O-Vision Warp)
//! - Persistent EEPROM Top-10 High Scores, 3-letter initial entry (`getinitials`), & unlocked keys

use std::f32::consts::{PI, TAU};

use crate::assets::Assets;
use crate::audio::{MusicTrack, SoundEvent};
use crate::bonus::{BonusKind, BonusRound};
use crate::cry::cry_to_xrgb;
use crate::generated_data::{
    AFONT, CFONT, MODEL_ADROID, MODEL_ARR, MODEL_BLUEFLIPPER, MODEL_DCHEV, MODEL_EPYR,
    MODEL_FBPIECE1, MODEL_FBPIECE2, MODEL_GSCLAW0, MODEL_GSCLAW1, MODEL_GSCLAW2, MODEL_GSCLAW3,
    MODEL_GSCLAW4, MODEL_GSCLAW5, MODEL_GSCLAW6, MODEL_GSCLAW7, MODEL_HORNM1, MODEL_HORNM3,
    MODEL_MIRR, MODEL_PSHOT, MODEL_PWRLASER, MODEL_S_FLIP1, MODEL_S_FLIP2, MODEL_S_FLIPPER,
    MODEL_S_FLIPTANK, MODEL_S_FLIPTANK2, MODEL_SCLAW0, MODEL_SCLAW1, MODEL_SCLAW2, MODEL_SCLAW3,
    MODEL_SCLAW4, MODEL_SCLAW5, MODEL_SCLAW6, MODEL_SCLAW7, MODEL_SPULS1, MODEL_SPULS2,
    MODEL_SPULS3, MODEL_SPULS4, MODEL_SPULS5, MODEL_SPULS6, WAVES_T2K, WAVES_TRAD,
};
use crate::highscores::{EepromData, SpinnerAxis, SpinnerMode};
use crate::video::{Camera, Framebuffer, VIRTUAL_H, VIRTUAL_W, Vec3};
use crate::webs::{FLIPPER_CRY_COLORS, WEB_FAR_Z, WEB_NEAR_Z, Web};

/// Per-frame player input passed from `input.rs` into the 60 Hz simulation.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInput {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub fire: bool,
    pub fire_pressed: bool,
    pub superzapper_pressed: bool,
    pub jump_pressed: bool,
    pub start_pressed: bool,
    pub up_pressed: bool,
    pub down_pressed: bool,
    pub left_pressed: bool,
    pub right_pressed: bool,
    pub toggle_view_pressed: bool,
    pub toggle_rotary_pressed: bool,
    pub tab_pressed: bool,
    pub f1_pressed: bool,
    pub f2_pressed: bool,
    pub invert_pressed: bool,
    pub snap_pressed: bool,
    pub axis_pressed: bool,
    pub calibrate_pressed: bool,
    pub any_input: bool,
    pub pad_used: bool,
    pub p2_left: bool,
    pub p2_right: bool,
    pub p2_fire: bool,
    pub typed_char: Option<char>,
    pub raw_rotary_dx: f32,
    pub raw_rotary_dy: f32,
    /// Direct rotary/spinner delta in lane units (`rot_cum` in `yak.s:13536`).
    pub rotary_delta: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameMode {
    Tempest2000,
    Traditional,
    TempestPlus,
    TempestDuel,
    Beastly,
}

impl GameMode {
    pub fn name(self) -> &'static str {
        match self {
            GameMode::Tempest2000 => "TEMPEST 2000",
            GameMode::Traditional => "TRADITIONAL (1981)",
            GameMode::TempestPlus => "TEMPEST PLUS",
            GameMode::TempestDuel => "TEMPEST DUEL (2P/AI)",
            GameMode::Beastly => "BEASTLY MODE!",
        }
    }

    pub fn next(self, beastly_unlocked: bool) -> Self {
        match self {
            GameMode::Tempest2000 => GameMode::Traditional,
            GameMode::Traditional => GameMode::TempestPlus,
            GameMode::TempestPlus => GameMode::TempestDuel,
            GameMode::TempestDuel => {
                if beastly_unlocked {
                    GameMode::Beastly
                } else {
                    GameMode::Tempest2000
                }
            }
            GameMode::Beastly => GameMode::Tempest2000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameState {
    Title,
    WebZoomIn,
    Playing,
    ClawCaptured,
    WebWarpOut,
    BonusRound,
    PlayerDying,
    EnterInitials,
    HighScores,
    RotarySetup,
    GameOver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnemyKind {
    Flipper,
    BlueFlipper,
    SuperFlipper1,
    SuperFlipper2,
    FlipperTanker,
    FuseTanker,
    PulsarTanker,
    Spiker,
    Fuseball,
    Pulsar,
    Mirror,
    EnemyDroid,
    DemonHead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerUpKind {
    ParticleLaser,
    Jump,
    AiDroid,
    SuperzapperRecharge,
    WarpToken,
    Bonus2000,
    ExtraLife,
}

#[derive(Clone, Debug)]
struct PlayerShot {
    lane: usize,
    z: f32,
    speed: f32,
    powered: bool,
}

#[derive(Clone, Debug)]
struct EnemyShot {
    lane: usize,
    z: f32,
    speed: f32,
    reflected: bool,
}

#[derive(Clone, Debug)]
struct Enemy {
    kind: EnemyKind,
    lane: usize,
    lane_visual: f32,
    z: f32,
    vz: f32,
    hp: i32,
    flip_timer: i32,
    flip_progress: f32, // 0..1 smooth 180-degree rail-tumbling flip arc!
    flip_dir: i32,
    spiker_peak_z: f32,
    spiker_retreating: bool,
    pulse_timer: i32,
    pulsing: bool,
    fire_timer: i32,
    spin: f32,
}

#[derive(Clone, Debug)]
struct PowerUp {
    kind: PowerUpKind,
    lane: usize,
    z: f32,
    spin: f32,
}

#[derive(Clone, Debug)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
    cry_color: u8,
    life: u16,
    max_life: u16,
}

/// Expanding `pring`/`pring2` glowing 3D shockwave ring!
#[derive(Clone, Debug)]
struct ShockRing {
    pos: Vec3,
    radius: f32,
    expand_speed: f32,
    cry_color: u8,
    life: u16,
    max_life: u16,
}

#[derive(Clone, Debug)]
struct Star {
    x: f32,
    y: f32,
    z: f32,
    cry_color: u8,
}

#[derive(Clone, Debug)]
struct SpawnerState {
    timer: i32,
    interval: i32,
    enemy_kind: u8,
}

#[derive(Clone, Debug)]
struct HudBanner {
    text: String,
    timer: u16,
    y_offset: f32,
}

/// Tempest Duel (2P / AI Head-to-Head) state.
#[derive(Clone, Debug)]
struct DuelState {
    p2_lane_f: f32,
    p2_fire_cd: i32,
    p1_wins: u8,
    p2_wins: u8,
    p2_human_active: bool,
    round_pause: u16,
}

impl Default for DuelState {
    fn default() -> Self {
        Self {
            p2_lane_f: 7.5,
            p2_fire_cd: 0,
            p1_wins: 0,
            p2_wins: 0,
            p2_human_active: false,
            round_pause: 0,
        }
    }
}

struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn range(&mut self, max: usize) -> usize {
        if max <= 1 {
            0
        } else {
            (self.next_u32() as usize) % max
        }
    }

    fn f32(&mut self) -> f32 {
        (self.next_u32() & 0xFFFF) as f32 / 65536.0
    }
}

pub struct Game {
    pub state: GameState,
    pub mode: GameMode,
    pub solid_web: bool,
    pub rotary_enabled: bool,
    pub rotary_lane_snap: bool,
    pub paused: bool,
    pub attract_mode: bool,
    pub tick: u32,
    title_idle_ticks: u32,

    // Persistent EEPROM Data (High Scores, Unlocked Keys, Rotary Settings)
    pub eeprom: EepromData,
    pub eeprom_dirty: bool,
    pub initials_buf: [char; 3],
    pub initials_cursor: usize,
    pub last_rank_idx: Option<usize>,

    // Rotary calibration live telemetry (`rotset`) & FightBox R5 status
    pub spinner_mode: SpinnerMode,
    pub spinner_axis: SpinnerAxis,
    pub cal_total_dx: f32,
    pub cal_total_dy: f32,
    pub cal_last_dx: f32,
    pub cal_last_dy: f32,
    pub cal_sensitivity: f32,
    pub cal_invert: bool,
    pub cal_wizard_active: bool,
    pub cal_wizard_dx: f32,
    pub cal_wizard_dy: f32,
    pub pad_connected: bool,
    pub pad_name: String,
    pub pad_held_mask: u32,

    // Progression & Score
    pub level: usize,
    pub title_start_level: usize,
    pub score: u32,
    pub high_score: u32,
    pub next_extra_life: u32,
    pub lives: i32,
    pub warp_tokens: u8,
    pub bonus_index: usize,
    pub kills_in_wave: u32,

    // Current Web, Camera & Melt-O-Vision Transition
    pub web: Web,
    pub cam: Camera,
    pub web_z_offset: f32,
    pub web_rot_timer: i32,
    pub warp_z: f32,
    pub shake: f32,
    pub melt_timer: u16,

    // Player Claw State
    pub claw_lane_f: f32,
    pub claw_vel: f32,
    pub claw_z: f32,
    pub claw_vz: f32,
    pub claw_jumping: bool,
    pub fire_cooldown: i32,
    pub invuln_timer: u16,
    pub death_timer: u16,

    // Claw Capture Rescue (`go_downc` / `go_downf`)
    pub capture_z: f32,
    pub capture_lane: usize,
    pub capture_hits_left: i32,

    // Player Upgrades
    pub has_particle_laser: bool,
    pub has_jump: bool,
    pub has_ai_droid: bool,
    pub droid_lane_f: f32,
    pub droid_fire_timer: i32,
    pub szap_avail: i32,
    pub szap_flash: u8,
    pub powerup_step: usize,

    // Bonus Round & Duel Substates
    pub bonus: Option<BonusRound>,
    duel: DuelState,

    // Wave Spawning
    wave_ticks_left: i32,
    spawners: Vec<SpawnerState>,

    // Active World Entities
    shots: Vec<PlayerShot>,
    enemy_shots: Vec<EnemyShot>,
    enemies: Vec<Enemy>,
    spikes: Vec<f32>,
    powerups: Vec<PowerUp>,
    particles: Vec<Particle>,
    rings: Vec<ShockRing>,
    stars: Vec<Star>,
    banners: Vec<HudBanner>,
    pending_sounds: Vec<SoundEvent>,
    rng: Rng,
}

impl Game {
    pub fn new(start_level: usize, classic_mode: bool, rotary_enabled: bool) -> Self {
        Self::with_eeprom(start_level, classic_mode, rotary_enabled, EepromData::default())
    }

    pub fn with_eeprom(
        start_level: usize,
        classic_mode: bool,
        rotary_enabled: bool,
        eeprom: EepromData,
    ) -> Self {
        let lvl = start_level.clamp(1, 99);
        let mut rng = Rng::new(0x5432_4B39);
        let mut stars = Vec::with_capacity(96);
        for _ in 0..96 {
            stars.push(Star {
                x: (rng.f32() - 0.5) * 320.0,
                y: (rng.f32() - 0.5) * 220.0,
                z: 20.0 + rng.f32() * 240.0,
                cry_color: [0x88, 0x02, 0xFF, 0xF8, 0x0F][rng.range(5)],
            });
        }
        let web = Web::for_level(lvl);
        let start_lane = web.start_lane();
        let n_lanes = web.num_lanes;
        let high_score = eeprom.top_score();
        let solid = if classic_mode { false } else { eeprom.solid_web };
        // Default to spinner OFF on startup unless `--spinner`/`--rotary` was explicitly passed.
        // Saved calibration (sensitivity, axis, invert, lane_snap) is still preserved from EEPROM!
        let spinner_mode = if rotary_enabled {
            SpinnerMode::AlwaysOn
        } else {
            SpinnerMode::Off
        };
        let rot_on = rotary_enabled;
        let spinner_axis = eeprom.rotary.axis;
        let cal_sens = eeprom.rotary.sensitivity;
        let cal_inv = eeprom.rotary.invert;
        let lane_snap = eeprom.rotary.lane_snap;

        Self {
            state: GameState::Title,
            mode: if classic_mode {
                GameMode::Traditional
            } else {
                GameMode::Tempest2000
            },
            solid_web: solid,
            rotary_enabled: rot_on,
            rotary_lane_snap: lane_snap,
            paused: false,
            attract_mode: false,
            tick: 0,
            title_idle_ticks: 0,
            eeprom,
            eeprom_dirty: false,
            initials_buf: ['Y', 'A', 'K'],
            initials_cursor: 0,
            last_rank_idx: None,
            spinner_mode,
            spinner_axis,
            cal_total_dx: 0.0,
            cal_total_dy: 0.0,
            cal_last_dx: 0.0,
            cal_last_dy: 0.0,
            cal_sensitivity: cal_sens,
            cal_invert: cal_inv,
            cal_wizard_active: false,
            cal_wizard_dx: 0.0,
            cal_wizard_dy: 0.0,
            pad_connected: false,
            pad_name: String::new(),
            pad_held_mask: 0,
            level: lvl,
            title_start_level: lvl,
            score: 0,
            high_score,
            next_extra_life: 30_000,
            lives: 3,
            warp_tokens: 0,
            bonus_index: 0,
            kills_in_wave: 0,
            web,
            cam: Camera::default(),
            web_z_offset: 0.0,
            web_rot_timer: 0,
            warp_z: 0.0,
            shake: 0.0,
            melt_timer: 0,
            claw_lane_f: start_lane as f32 + 0.5,
            claw_vel: 0.0,
            claw_z: WEB_NEAR_Z,
            claw_vz: 0.0,
            claw_jumping: false,
            fire_cooldown: 0,
            invuln_timer: 0,
            death_timer: 0,
            capture_z: WEB_NEAR_Z,
            capture_lane: start_lane,
            capture_hits_left: 0,
            has_particle_laser: false,
            has_jump: false,
            has_ai_droid: false,
            droid_lane_f: start_lane as f32 + 0.5,
            droid_fire_timer: 0,
            szap_avail: 2,
            szap_flash: 0,
            powerup_step: 0,
            bonus: None,
            duel: DuelState::default(),
            wave_ticks_left: 0,
            spawners: Vec::new(),
            shots: Vec::new(),
            enemy_shots: Vec::new(),
            enemies: Vec::new(),
            spikes: vec![WEB_FAR_Z; n_lanes],
            powerups: Vec::new(),
            particles: Vec::new(),
            rings: Vec::new(),
            stars,
            banners: Vec::new(),
            pending_sounds: Vec::new(),
            rng,
        }
    }

    pub fn take_sound_events(&mut self) -> Vec<SoundEvent> {
        std::mem::take(&mut self.pending_sounds)
    }

    pub fn desired_music(&self) -> MusicTrack {
        match self.state {
            GameState::Title | GameState::RotarySetup => MusicTrack::Theme,
            GameState::BonusRound => MusicTrack::Reggadelia,
            GameState::GameOver | GameState::HighScores | GameState::EnterInitials => {
                MusicTrack::Floaty
            }
            _ => MusicTrack::for_level(self.level),
        }
    }

    pub fn push_banner(&mut self, text: String, timer: u16) {
        self.add_banner(text, timer);
    }

    fn lane_pan(&self, lane: usize) -> f32 {
        let (x, _) = self.web.lane_midpoint(lane);
        ((x - self.web.center_x) / 48.0).clamp(-0.75, 0.75)
    }

    pub fn start_new_game(&mut self, start_level: usize) {
        self.attract_mode = false;
        self.level = start_level.clamp(1, 99);
        self.score = 0;
        self.next_extra_life = 30_000;
        self.lives = 3;
        self.warp_tokens = 0;
        self.bonus_index = 0;
        self.has_particle_laser = false;
        self.has_jump = false;
        self.has_ai_droid = self.mode == GameMode::TempestPlus;
        self.powerup_step = 0;
        self.duel = DuelState::default();
        self.melt_timer = 14;
        if self.mode == GameMode::Traditional {
            self.solid_web = false;
        }
        self.load_level(self.level, true);
    }

    pub fn start_attract_demo(&mut self) {
        self.attract_mode = true;
        self.mode = GameMode::Tempest2000;
        self.level = 1 + self.rng.range(12);
        self.score = 0;
        self.lives = 1;
        self.has_particle_laser = true;
        self.has_jump = true;
        self.has_ai_droid = false;
        self.melt_timer = 12;
        self.load_level(self.level, false);
        self.spawn_enemy_by_init_id(0);
        self.spawn_enemy_by_init_id(1);
    }

    pub fn start_bonus_round(&mut self, kind: BonusKind) {
        self.bonus = Some(BonusRound::new(kind));
        self.state = GameState::BonusRound;
        self.melt_timer = 16;
        self.pending_sounds.push(SoundEvent::WarpZoom);
    }

    pub fn set_gamepad_status(&mut self, connected: bool, name: Option<&str>, held_mask: u32) {
        self.pad_connected = connected;
        self.pad_name = name.unwrap_or("").to_string();
        self.pad_held_mask = held_mask;
    }

    pub fn open_rotary_setup(&mut self) {
        self.web = Web::for_level(1); // Circle web (`web5`) is ideal for spinner testing!
        self.claw_lane_f = self.web.start_lane() as f32 + 0.5;
        self.cal_total_dx = 0.0;
        self.cal_total_dy = 0.0;
        self.cal_last_dx = 0.0;
        self.cal_last_dy = 0.0;
        self.cal_wizard_active = false;
        self.cal_wizard_dx = 0.0;
        self.cal_wizard_dy = 0.0;
        self.state = GameState::RotarySetup;
    }

    pub fn open_high_scores(&mut self) {
        self.state = GameState::HighScores;
    }

    pub fn load_level(&mut self, level: usize, with_zoom_in: bool) {
        self.level = level.clamp(1, 99);
        if !self.attract_mode && self.mode == GameMode::Tempest2000 {
            let prev = self.eeprom.max_unlocked_level;
            self.eeprom.unlock_level(self.level);
            if self.eeprom.max_unlocked_level != prev {
                self.eeprom_dirty = true;
            }
        }
        self.web = Web::for_level(self.level);
        self.claw_lane_f = self.web.start_lane() as f32 + 0.5;
        self.claw_vel = 0.0;
        self.claw_z = WEB_NEAR_Z;
        self.claw_vz = 0.0;
        self.claw_jumping = false;
        self.droid_lane_f = self.claw_lane_f;
        self.duel.p2_lane_f = ((self.web.start_lane() + self.web.num_lanes / 2) % self.web.num_lanes)
            as f32
            + 0.5;
        self.szap_avail = 2;
        self.szap_flash = 0;
        self.kills_in_wave = 0;
        self.shots.clear();
        self.enemy_shots.clear();
        self.enemies.clear();
        self.powerups.clear();
        self.rings.clear();
        self.spikes = vec![WEB_FAR_Z; self.web.num_lanes];
        self.banners.clear();

        if self.mode == GameMode::TempestDuel {
            self.wave_ticks_left = 0;
            self.spawners.clear();
            self.state = GameState::Playing;
            self.web_rot_timer = 0;
            self.web_z_offset = 0.0;
            self.add_banner(
                format!("DUEL {} - {}", self.duel.p1_wins, self.duel.p2_wins),
                95,
            );
            return;
        }

        // Select wave table: Traditional uses `_tm1.._tm16`; T2K / Plus / Beastly use `_nw1.._nw100`
        let wdef = if self.mode == GameMode::Traditional {
            &WAVES_TRAD[(self.level - 1) % WAVES_TRAD.len()]
        } else {
            &WAVES_T2K[(self.level - 1) % WAVES_T2K.len()]
        };

        let speed_mul = if self.mode == GameMode::Beastly { 0.72 } else { 1.0 };
        self.wave_ticks_left = (wdef.duration as i32 * 38).clamp(540, 2400);
        self.spawners.clear();
        for sp in wdef.spawners {
            let interval = ((sp.interval as f32 * speed_mul) as i32).max(20);
            let initial_delay = if sp.delayed {
                (interval / 2).max(40)
            } else {
                18 + self.rng.range(28) as i32
            };
            self.spawners.push(SpawnerState {
                timer: initial_delay,
                interval,
                enemy_kind: sp.enemy_kind,
            });
        }

        if with_zoom_in {
            self.state = GameState::WebZoomIn;
            self.web_rot_timer = 55;
            self.web_z_offset = 170.0;
            let lbl = if self.mode == GameMode::Beastly {
                format!("BEASTLY LVL {}", self.level)
            } else {
                format!("LEVEL {}", self.level)
            };
            self.add_banner(lbl, 95);
        } else {
            self.state = GameState::Playing;
            self.web_rot_timer = 0;
            self.web_z_offset = 0.0;
        }
    }

    pub fn start_immediately_at_level(&mut self, level: usize) {
        self.start_new_game(level);
        self.load_level(level, false);
        self.melt_timer = 0;
        self.spawn_enemy_by_init_id(0);
        self.spawn_enemy_by_init_id(1);
        if level >= 3 {
            self.spawn_enemy_by_init_id(2);
        }
    }

    pub fn current_player_lane(&self) -> usize {
        self.web.normalize_lane(self.claw_lane_f.floor() as i32)
    }

    pub fn update(&mut self, input: FrameInput) {
        // Wake immediately from Attract Demo on any key or click
        if self.attract_mode && input.any_input {
            self.attract_mode = false;
            self.state = GameState::Title;
            self.title_idle_ticks = 0;
            self.melt_timer = 10;
            return;
        }

        if input.toggle_view_pressed
            && !matches!(self.state, GameState::EnterInitials | GameState::RotarySetup)
        {
            self.solid_web = !self.solid_web;
            self.eeprom.solid_web = self.solid_web;
            self.eeprom_dirty = true;
            self.add_banner(
                if self.solid_web {
                    "TEMPEST 2000 SOLID".into()
                } else {
                    "CLASSIC VECTOR".into()
                },
                75,
            );
        }
        if input.toggle_rotary_pressed && self.state != GameState::EnterInitials {
            if self.state == GameState::RotarySetup {
                self.spinner_mode = self.spinner_mode.next();
                self.rotary_enabled = self.spinner_mode != SpinnerMode::Off;
            } else {
                self.rotary_enabled = !self.rotary_enabled;
                self.spinner_mode = if self.rotary_enabled {
                    SpinnerMode::AlwaysOn
                } else {
                    SpinnerMode::Toggle
                };
            }
            self.eeprom.rotary.enabled = self.rotary_enabled;
            self.eeprom.rotary.mode = self.spinner_mode;
            self.eeprom_dirty = true;
            self.add_banner(format!("SPINNER: {}", self.spinner_mode.label()), 75);
        }
        if input.f2_pressed && self.state != GameState::EnterInitials {
            if self.state == GameState::RotarySetup {
                self.save_rotary_and_exit();
            } else {
                self.open_rotary_setup();
            }
            return;
        }

        if self.paused {
            return;
        }

        self.tick = self.tick.wrapping_add(1);
        if self.szap_flash > 0 {
            self.szap_flash -= 1;
        }
        if self.melt_timer > 0 {
            self.melt_timer -= 1;
        }
        if self.shake > 0.05 {
            self.shake *= 0.85;
        } else {
            self.shake = 0.0;
        }

        self.update_stars();
        self.update_particles();
        self.update_rings();
        self.update_banners();

        // In Attract Demo mode, run authentic `auto` AI from `yak.s:13411`!
        let eff_input = if self.attract_mode && self.state == GameState::Playing {
            self.compute_attract_ai_input()
        } else {
            input
        };

        match self.state {
            GameState::Title => self.update_title(eff_input),
            GameState::WebZoomIn => self.update_zoom_in(eff_input),
            GameState::Playing => self.update_playing(eff_input),
            GameState::ClawCaptured => self.update_captured(eff_input),
            GameState::WebWarpOut => self.update_warp_out(eff_input),
            GameState::BonusRound => self.update_bonus(eff_input),
            GameState::PlayerDying => self.update_dying(),
            GameState::EnterInitials => self.update_enter_initials(eff_input),
            GameState::HighScores => self.update_high_scores(eff_input),
            GameState::RotarySetup => self.update_rotary_setup(eff_input),
            GameState::GameOver => self.update_game_over(eff_input),
        }
    }

    fn compute_attract_ai_input(&self) -> FrameInput {
        let mut fi = FrameInput::default();
        let cur = self.current_player_lane();
        if let Some(target) = self
            .enemies
            .iter()
            .min_by(|a, b| a.z.total_cmp(&b.z))
            .map(|e| e.lane)
        {
            let d = self.web.lane_delta(cur, target);
            if d < 0 {
                fi.left = true;
            } else if d > 0 {
                fi.right = true;
            }
            fi.fire = d.abs() <= 1 || self.tick % 6 == 0;
        } else {
            fi.fire = self.tick % 12 == 0;
        }
        fi
    }

    fn update_title(&mut self, input: FrameInput) {
        if input.any_input {
            self.title_idle_ticks = 0;
        } else {
            self.title_idle_ticks += 1;
            if self.title_idle_ticks >= 720 {
                self.title_idle_ticks = 0;
                self.start_attract_demo();
                return;
            }
        }

        if input.f1_pressed {
            self.open_high_scores();
            self.pending_sounds.push(SoundEvent::MenuBlip);
            return;
        }

        if input.tab_pressed {
            self.mode = self.mode.next(self.eeprom.beastly_unlocked);
            self.solid_web = self.mode != GameMode::Traditional;
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }

        if input.left_pressed {
            self.title_start_level = if self.title_start_level <= 1 {
                99
            } else {
                self.title_start_level - 1
            };
            self.web = Web::for_level(self.title_start_level);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.right_pressed {
            self.title_start_level = if self.title_start_level >= 99 {
                1
            } else {
                self.title_start_level + 1
            };
            self.web = Web::for_level(self.title_start_level);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.up_pressed {
            self.title_start_level = (self.title_start_level + 4).clamp(1, 99);
            self.web = Web::for_level(self.title_start_level);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.down_pressed {
            self.title_start_level = self.title_start_level.saturating_sub(5).max(1);
            self.web = Web::for_level(self.title_start_level);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }

        let t = self.tick as f32 * 0.018;
        self.cam = Camera {
            x: self.web.center_x * 0.65 + t.sin() * 10.0,
            y: self.web.center_y * 0.35 + (t * 0.7).cos() * 6.0 - 6.0,
            z: -16.0,
            roll: (t * 0.5).sin() * 0.26,
            pitch: 0.08,
            yaw: 0.0,
        };

        if input.start_pressed || input.fire_pressed {
            // If started via FightBox R5 USB button, enable spinner for this session only
            // (without overriding the spinner-off startup default in EEPROM).
            if input.pad_used {
                self.rotary_enabled = true;
                self.spinner_mode = SpinnerMode::AlwaysOn;
            }
            self.pending_sounds.push(SoundEvent::VoiceYes);
            self.start_new_game(self.title_start_level);
        }
    }

    fn update_zoom_in(&mut self, input: FrameInput) {
        self.update_claw_motion(input);
        self.web_rot_timer -= 1;
        let t = (self.web_rot_timer.max(0) as f32) / 55.0;
        self.web_z_offset = t * t * 170.0;
        self.update_camera_follow(t * PI * 1.25);

        if self.web_rot_timer <= 0 {
            self.web_z_offset = 0.0;
            self.state = GameState::Playing;
        }
    }

    fn update_playing(&mut self, input: FrameInput) {
        if self.invuln_timer > 0 {
            self.invuln_timer -= 1;
        }

        self.update_claw_motion(input);
        self.update_claw_jump(input);
        self.update_claw_fire(input);

        if self.mode == GameMode::TempestDuel {
            self.update_duel_mode(input);
            self.update_camera_follow(0.0);
            return;
        }

        if input.superzapper_pressed {
            self.trigger_superzapper();
        }
        if self.has_ai_droid {
            self.update_ai_droid();
        }

        // Update wave spawner
        if self.wave_ticks_left > 0 {
            self.wave_ticks_left -= 1;
            let mut to_spawn = Vec::new();
            for sp in &mut self.spawners {
                sp.timer -= 1;
                if sp.timer <= 0 {
                    let jitter = (sp.interval / 4).max(1);
                    sp.timer = sp.interval + (self.rng.range(jitter as usize * 2) as i32 - jitter);
                    to_spawn.push(sp.enemy_kind);
                }
            }
            for ek in to_spawn {
                if self.enemies.len() < 26 {
                    self.spawn_enemy_by_init_id(ek);
                }
            }
        }

        self.update_player_shots();
        self.update_enemies();
        self.update_enemy_shots();
        self.update_powerups();

        if self.wave_ticks_left <= 0 && self.enemies.is_empty() && self.state == GameState::Playing {
            self.begin_warp_out();
            return;
        }

        self.update_camera_follow(0.0);
    }

    /// Tempest Duel (2-Player / AI Head-to-Head across the web!)
    fn update_duel_mode(&mut self, input: FrameInput) {
        if self.duel.round_pause > 0 {
            self.duel.round_pause -= 1;
            if self.duel.round_pause == 0 {
                if self.duel.p1_wins >= 3 || self.duel.p2_wins >= 3 {
                    self.state = GameState::GameOver;
                } else {
                    self.load_level((self.level % 16) + 1, false);
                }
            }
            return;
        }

        if input.p2_left || input.p2_right || input.p2_fire {
            self.duel.p2_human_active = true;
        }
        let p1_lane = self.current_player_lane();
        let p2_lane = self.web.normalize_lane(self.duel.p2_lane_f.floor() as i32);

        if self.duel.p2_human_active {
            let mut v = 0.0;
            if input.p2_left {
                v -= 0.22;
            }
            if input.p2_right {
                v += 0.22;
            }
            self.duel.p2_lane_f = self.web.normalize_lane_f(self.duel.p2_lane_f + v);
            if self.duel.p2_fire_cd > 0 {
                self.duel.p2_fire_cd -= 1;
            } else if input.p2_fire {
                self.duel.p2_fire_cd = 14;
                self.enemy_shots.push(EnemyShot {
                    lane: p2_lane,
                    z: WEB_FAR_Z - 4.0,
                    speed: 3.4,
                    reflected: true,
                });
                let pan = self.lane_pan(p2_lane);
                self.pending_sounds.push(SoundEvent::PoweredShot { pan });
            }
        } else {
            // Smart AI rival that dodges incoming P1 shots and hunts P1's lane!
            let incoming = self
                .shots
                .iter()
                .find(|s| s.lane == p2_lane && s.z > WEB_FAR_Z - 65.0)
                .is_some();
            let dir = if incoming {
                1.0
            } else {
                let d = self.web.lane_delta(p2_lane, p1_lane);
                d.signum() as f32
            };
            self.duel.p2_lane_f = self.web.normalize_lane_f(self.duel.p2_lane_f + dir * 0.16);
            if self.duel.p2_fire_cd > 0 {
                self.duel.p2_fire_cd -= 1;
            } else if self.web.lane_delta(p2_lane, p1_lane).abs() <= 1 {
                self.duel.p2_fire_cd = 22;
                self.enemy_shots.push(EnemyShot {
                    lane: p2_lane,
                    z: WEB_FAR_Z - 4.0,
                    speed: 3.2,
                    reflected: true,
                });
                let pan = self.lane_pan(p2_lane);
                self.pending_sounds.push(SoundEvent::PoweredShot { pan });
            }
        }

        // Advance P1 shots toward P2 at `WEB_FAR_Z`
        let p2_now = self.web.normalize_lane(self.duel.p2_lane_f.floor() as i32);
        let mut p1_scored = false;
        self.shots.retain_mut(|s| {
            s.z += s.speed;
            if s.z >= WEB_FAR_Z - 4.0 {
                if s.lane == p2_now {
                    p1_scored = true;
                }
                return false;
            }
            true
        });

        // Advance P2 shots toward P1 at `WEB_NEAR_Z`
        let mut p2_scored = false;
        self.enemy_shots.retain_mut(|es| {
            es.z -= es.speed;
            if es.z <= WEB_NEAR_Z + 4.0 {
                if es.lane == p1_lane {
                    p2_scored = true;
                }
                return false;
            }
            true
        });

        if p1_scored {
            self.duel.p1_wins += 1;
            self.add_score(2500);
            let (x, y) = self.web.lane_midpoint(p2_now);
            self.spawn_explosion(Vec3::new(x, y, WEB_FAR_Z), 0xFF, 36);
            self.spawn_ring(Vec3::new(x, y, WEB_FAR_Z), 0xFF, 1.5);
            self.pending_sounds.push(SoundEvent::ExplosionLarge { pan: 0.0 });
            self.pending_sounds.push(SoundEvent::VoiceExcellent);
            self.add_banner("PLAYER 1 WINS ROUND!".into(), 90);
            self.duel.round_pause = 95;
        } else if p2_scored {
            self.duel.p2_wins += 1;
            let (x, y) = self.web.lane_midpoint(p1_lane);
            self.spawn_explosion(Vec3::new(x, y, WEB_NEAR_Z), 0xF0, 36);
            self.spawn_ring(Vec3::new(x, y, WEB_NEAR_Z), 0xF0, 1.5);
            self.pending_sounds.push(SoundEvent::PlayerDeath);
            self.add_banner("PLAYER 2 WINS ROUND!".into(), 90);
            self.duel.round_pause = 95;
        }
    }

    /// Authentic Claw Capture (`go_downc` / `go_downf` in `yak.s:12800`):
    /// A rim Flipper latched onto your claw and is dragging you down the web!
    /// Rapid-fire (3 shots) or trigger Superzapper to blast it off and spring back alive!
    fn update_captured(&mut self, input: FrameInput) {
        self.capture_z += 1.45;
        self.claw_z = self.capture_z;
        self.shake = 2.0;

        if input.superzapper_pressed && self.szap_avail > 0 {
            self.trigger_superzapper();
            self.escape_capture();
            return;
        }
        if input.fire_pressed {
            self.capture_hits_left -= 1;
            let (x, y) = self.web.lane_midpoint(self.capture_lane);
            self.spawn_explosion(Vec3::new(x, y, self.capture_z), 0xFF, 10);
            let pan = self.lane_pan(self.capture_lane);
            self.pending_sounds.push(SoundEvent::PlayerShot { pan });
            if self.capture_hits_left <= 0 {
                self.escape_capture();
                return;
            }
        }

        if self.capture_z >= WEB_FAR_Z - 6.0 {
            self.kill_player();
            return;
        }

        self.update_camera_follow((self.tick as f32 * 0.25).sin() * 0.14);
    }

    fn escape_capture(&mut self) {
        let (x, y) = self.web.lane_midpoint(self.capture_lane);
        self.spawn_explosion(Vec3::new(x, y, self.capture_z), 0xF0, 26);
        self.spawn_ring(Vec3::new(x, y, self.capture_z), 0x0F, 1.4);
        self.claw_z = WEB_NEAR_Z;
        self.invuln_timer = 75;
        self.state = GameState::Playing;
        self.add_score(300);
        self.add_banner("ESCAPED!".into(), 75);
        self.pending_sounds.push(SoundEvent::ExplosionLarge { pan: 0.0 });
        self.pending_sounds.push(SoundEvent::VoiceYes);
    }

    fn update_warp_out(&mut self, input: FrameInput) {
        self.update_claw_motion(input);
        self.update_claw_fire(input);
        self.update_player_shots();

        self.warp_z += 3.6;
        self.claw_z = WEB_NEAR_Z + self.warp_z;

        let lane = self.current_player_lane();
        if lane < self.spikes.len()
            && self.spikes[lane] < WEB_FAR_Z - 4.0
            && self.claw_z >= self.spikes[lane]
            && self.invuln_timer == 0
        {
            self.kill_player();
            return;
        }

        let (cx, cy, _) = self.web.sample_lane_center(self.claw_lane_f);
        self.cam.x += (cx * 0.45 + self.web.center_x * 0.55 - self.cam.x) * 0.14;
        self.cam.y += (cy * 0.45 + self.web.center_y * 0.55 - self.cam.y) * 0.14;
        self.cam.z = self.warp_z - 16.0;
        self.cam.roll *= 0.92;
        self.cam.pitch = 0.0;
        self.cam.yaw = 0.0;

        if self.warp_z >= WEB_FAR_Z + 25.0 {
            let bonus = 1000 + (self.level as u32) * 100;
            self.add_score(bonus);

            // Check if player beat level 99 -> unlock Beastly Mode!
            if self.level >= 99 && !self.attract_mode {
                self.eeprom.beastly_unlocked = true;
                self.eeprom_dirty = true;
                self.mode = GameMode::Beastly;
                self.add_banner("BEASTLY MODE UNLOCKED!".into(), 140);
            }

            // 3 Warp Tokens -> launch the next Bonus Round!
            if self.warp_tokens >= 3 && self.mode != GameMode::Traditional {
                self.warp_tokens = 0;
                let kind = BonusKind::from_index(self.bonus_index);
                self.bonus_index = (self.bonus_index + 1) % 3;
                self.start_bonus_round(kind);
                return;
            }

            let next_level = if self.level >= 99 { 1 } else { self.level + 1 };
            self.melt_timer = 12;
            self.load_level(next_level, true);
        }
    }

    fn update_bonus(&mut self, input: FrameInput) {
        let Some(ref mut bonus) = self.bonus else {
            self.load_level((self.level % 99) + 1, true);
            return;
        };
        let outcome = bonus.update(
            input.left,
            input.right,
            input.up,
            input.down,
            self.rotary_enabled,
            input.rotary_delta,
        );
        if outcome.score_delta > 0 {
            self.add_score(outcome.score_delta);
        }
        self.pending_sounds.extend(outcome.sounds);
        if let Some(msg) = outcome.banner {
            self.add_banner(msg, 85);
        }
        if outcome.finished {
            self.bonus = None;
            // Warp skips ahead +5 levels (matching authentic Jaguar T2K warp!)
            let next_level = ((self.level + 4) % 99) + 1;
            self.melt_timer = 16;
            self.load_level(next_level, true);
            self.add_banner(format!("WARPED TO LVL {}!", next_level), 100);
        }
    }

    fn update_dying(&mut self) {
        self.death_timer = self.death_timer.saturating_sub(1);
        self.update_camera_follow(0.0);
        if self.death_timer == 0 {
            if self.attract_mode {
                self.attract_mode = false;
                self.state = GameState::Title;
                return;
            }
            if self.lives <= 0 {
                self.melt_timer = 14;
                if self.eeprom.qualifies_for_highscore(self.score) {
                    self.initials_cursor = 0;
                    self.state = GameState::EnterInitials;
                } else {
                    self.state = GameState::GameOver;
                }
            } else {
                self.enemy_shots.clear();
                for e in &mut self.enemies {
                    if e.z < WEB_NEAR_Z + 45.0 {
                        e.z = WEB_NEAR_Z + 70.0;
                    }
                }
                self.claw_z = WEB_NEAR_Z;
                self.claw_vz = 0.0;
                self.claw_jumping = false;
                self.invuln_timer = 120;
                self.state = GameState::Playing;
            }
        }
    }

    fn update_enter_initials(&mut self, input: FrameInput) {
        let t = self.tick as f32 * 0.015;
        self.cam = Camera {
            x: self.web.center_x * 0.65,
            y: self.web.center_y * 0.35 - 5.0,
            z: -16.0,
            roll: t.sin() * 0.2,
            pitch: 0.0,
            yaw: 0.0,
        };

        if let Some(ch) = input.typed_char {
            self.initials_buf[self.initials_cursor] = ch;
            self.initials_cursor = (self.initials_cursor + 1).min(2);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.left_pressed {
            self.initials_cursor = self.initials_cursor.saturating_sub(1);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.right_pressed {
            self.initials_cursor = (self.initials_cursor + 1).min(2);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.up_pressed {
            let c = self.initials_buf[self.initials_cursor];
            self.initials_buf[self.initials_cursor] = cycle_initial_char(c, 1);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.down_pressed {
            let c = self.initials_buf[self.initials_cursor];
            self.initials_buf[self.initials_cursor] = cycle_initial_char(c, -1);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.start_pressed {
            let rank = self.eeprom.insert_score(self.initials_buf, self.score, self.level);
            self.high_score = self.eeprom.top_score();
            self.last_rank_idx = Some(rank);
            self.eeprom_dirty = true;
            self.pending_sounds.push(SoundEvent::VoiceExcellent);
            self.state = GameState::HighScores;
        }
    }

    fn update_high_scores(&mut self, input: FrameInput) {
        let t = self.tick as f32 * 0.012;
        self.cam = Camera {
            x: self.web.center_x * 0.65,
            y: self.web.center_y * 0.35 - 5.0,
            z: -18.0,
            roll: t.sin() * 0.18,
            pitch: 0.0,
            yaw: 0.0,
        };
        if input.start_pressed || input.fire_pressed || input.f1_pressed {
            self.state = GameState::Title;
            self.title_idle_ticks = 0;
        }
    }

    /// Interactive FightBox R5 Rotary / Spinner Calibration Screen (`rotset` in `yak.s:3213`).
    fn update_rotary_setup(&mut self, input: FrameInput) {
        self.cam = Camera {
            x: self.web.center_x * 0.65,
            y: self.web.center_y * 0.35 + 6.0,
            z: -16.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        };

        // Live dual-axis pulse telemetry!
        if input.raw_rotary_dx.abs() > 1e-4 || input.raw_rotary_dy.abs() > 1e-4 {
            self.cal_last_dx = input.raw_rotary_dx;
            self.cal_last_dy = input.raw_rotary_dy;
            self.cal_total_dx += input.raw_rotary_dx;
            self.cal_total_dy += input.raw_rotary_dy;

            if self.cal_wizard_active {
                self.cal_wizard_dx += input.raw_rotary_dx;
                self.cal_wizard_dy += input.raw_rotary_dy;
            }

            let raw_axis = match self.spinner_axis {
                SpinnerAxis::X => input.raw_rotary_dx,
                SpinnerAxis::Y => input.raw_rotary_dy,
                SpinnerAxis::Auto => {
                    if input.raw_rotary_dx.abs() >= input.raw_rotary_dy.abs() {
                        input.raw_rotary_dx
                    } else {
                        input.raw_rotary_dy
                    }
                }
            };
            let sign = if self.cal_invert { -1.0 } else { 1.0 };
            let delta = raw_axis * self.cal_sensitivity * sign * self.web.cw_sign();
            self.claw_lane_f = self.web.normalize_lane_f(self.claw_lane_f + delta);
        } else if self.rotary_lane_snap {
            let center = self.claw_lane_f.floor() + 0.5;
            self.claw_lane_f += (center - self.claw_lane_f) * 0.25;
        }

        // One-Turn Auto-Calibration Wizard!
        if self.cal_wizard_active {
            if input.fire_pressed || input.start_pressed {
                // Measure dominant axis & counts-per-revolution (1 full CW turn = 16 lanes!)
                let (axis, counts) = match self.spinner_axis {
                    SpinnerAxis::X => (SpinnerAxis::X, self.cal_wizard_dx),
                    SpinnerAxis::Y => (SpinnerAxis::Y, self.cal_wizard_dy),
                    SpinnerAxis::Auto => {
                        if self.cal_wizard_dx.abs() >= self.cal_wizard_dy.abs() {
                            (SpinnerAxis::X, self.cal_wizard_dx)
                        } else {
                            (SpinnerAxis::Y, self.cal_wizard_dy)
                        }
                    }
                };
                if counts.abs() >= 10.0 {
                    self.spinner_axis = axis;
                    self.cal_invert = counts < 0.0;
                    self.cal_sensitivity = (16.0 / counts.abs()).clamp(0.0005, 0.25);
                    self.spinner_mode = SpinnerMode::AlwaysOn;
                    self.rotary_enabled = true;
                    self.add_banner(
                        format!("CALIBRATED! {} CPR", counts.abs().round() as i32),
                        100,
                    );
                    self.pending_sounds.push(SoundEvent::VoiceExcellent);
                } else {
                    self.add_banner("NO SPIN DETECTED".into(), 70);
                }
                self.cal_wizard_active = false;
            }
            return;
        }

        if input.calibrate_pressed {
            self.cal_wizard_active = true;
            self.cal_wizard_dx = 0.0;
            self.cal_wizard_dy = 0.0;
            self.pending_sounds.push(SoundEvent::MenuBlip);
            return;
        }
        if input.axis_pressed {
            self.spinner_axis = self.spinner_axis.next();
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.left_pressed {
            self.cal_sensitivity = (self.cal_sensitivity * 0.85).clamp(0.0005, 0.25);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.right_pressed {
            self.cal_sensitivity = (self.cal_sensitivity * 1.18).clamp(0.0005, 0.25);
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.invert_pressed {
            self.cal_invert = !self.cal_invert;
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.snap_pressed {
            self.rotary_lane_snap = !self.rotary_lane_snap;
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.fire_pressed {
            self.cal_total_dx = 0.0;
            self.cal_total_dy = 0.0;
            self.cal_last_dx = 0.0;
            self.cal_last_dy = 0.0;
            self.pending_sounds.push(SoundEvent::MenuBlip);
        }
        if input.start_pressed {
            self.save_rotary_and_exit();
        }
    }

    pub fn save_rotary_and_exit(&mut self) {
        self.eeprom.rotary.enabled = self.rotary_enabled;
        self.eeprom.rotary.mode = self.spinner_mode;
        self.eeprom.rotary.axis = self.spinner_axis;
        self.eeprom.rotary.sensitivity = self.cal_sensitivity;
        self.eeprom.rotary.invert = self.cal_invert;
        self.eeprom.rotary.lane_snap = self.rotary_lane_snap;
        self.eeprom_dirty = true;
        self.pending_sounds.push(SoundEvent::VoiceYes);
        self.state = GameState::Title;
        self.title_idle_ticks = 0;
    }

    fn update_game_over(&mut self, input: FrameInput) {
        let t = self.tick as f32 * 0.015;
        self.cam = Camera {
            x: self.web.center_x * 0.65,
            y: self.web.center_y * 0.35 - 5.0,
            z: -18.0,
            roll: t.sin() * 0.2,
            pitch: 0.0,
            yaw: 0.0,
        };
        if input.start_pressed || input.fire_pressed {
            self.state = GameState::HighScores;
        }
    }

    fn update_claw_motion(&mut self, input: FrameInput) {
        // Direct rotary/spinner control (`yak.s:13536`: `move.l rot_cum, 20(a6)`).
        // Multiply by `web.cw_sign()` so spinning the FightBox R5 clockwise ALWAYS moves
        // clockwise around closed webs and left-to-right across open webs!
        if self.rotary_enabled && input.rotary_delta.abs() > 1e-5 {
            let delta = input.rotary_delta * self.web.cw_sign();
            self.claw_lane_f = self.web.normalize_lane_f(self.claw_lane_f + delta);
            self.claw_vel = 0.0;
            return;
        }

        const MAX_VEL: f32 = 0.28;
        const ACCEL: f32 = 0.065;
        if input.left && !input.right {
            if self.claw_vel > 0.0 {
                self.claw_vel = 0.0;
            }
            self.claw_vel = (self.claw_vel - ACCEL).max(-MAX_VEL);
        } else if input.right && !input.left {
            if self.claw_vel < 0.0 {
                self.claw_vel = 0.0;
            }
            self.claw_vel = (self.claw_vel + ACCEL).min(MAX_VEL);
        } else {
            self.claw_vel = 0.0;
            if !self.rotary_enabled || self.rotary_lane_snap {
                let center = self.claw_lane_f.floor() + 0.5;
                let diff = center - self.claw_lane_f;
                if diff.abs() < 0.03 {
                    self.claw_lane_f = center;
                } else {
                    self.claw_lane_f += diff * 0.32;
                }
            }
        }
        self.claw_lane_f = self.web.normalize_lane_f(self.claw_lane_f + self.claw_vel);
    }

    fn update_claw_jump(&mut self, input: FrameInput) {
        if input.jump_pressed && !self.has_jump && self.mode != GameMode::Traditional {
            if self.banners.is_empty() {
                self.add_banner("JUMP: CATCH POWERUP!".into(), 65);
            }
        }
        if self.has_jump && !self.claw_jumping && input.jump_pressed {
            self.claw_jumping = true;
            self.claw_vz = -2.35;
            let pan = self.lane_pan(self.current_player_lane());
            self.pending_sounds.push(SoundEvent::PlayerJump { pan });
        }
        if self.claw_jumping {
            self.claw_z += self.claw_vz;
            self.claw_vz += 0.13;
            if self.claw_z >= WEB_NEAR_Z {
                self.claw_z = WEB_NEAR_Z;
                self.claw_vz = 0.0;
                self.claw_jumping = false;
            }
        }
    }

    fn update_claw_fire(&mut self, input: FrameInput) {
        if self.fire_cooldown > 0 {
            self.fire_cooldown -= 1;
        }
        let max_shots = if self.has_particle_laser { 14 } else { 8 };
        let delay = if self.has_particle_laser { 4 } else { 7 };
        if input.fire && self.fire_cooldown <= 0 && self.shots.len() < max_shots {
            self.fire_cooldown = delay;
            let lane = self.current_player_lane();
            let pan = self.lane_pan(lane);
            self.pending_sounds.push(if self.has_particle_laser {
                SoundEvent::PoweredShot { pan }
            } else {
                SoundEvent::PlayerShot { pan }
            });
            self.shots.push(PlayerShot {
                lane,
                z: self.claw_z + 2.0,
                speed: if self.has_particle_laser { 6.2 } else { 4.8 },
                powered: self.has_particle_laser,
            });
        }
    }

    fn update_ai_droid(&mut self) {
        let target_lane = self
            .enemies
            .iter()
            .min_by(|a, b| a.z.total_cmp(&b.z))
            .map(|e| e.lane)
            .unwrap_or_else(|| self.current_player_lane());
        let cur = self.web.normalize_lane(self.droid_lane_f.floor() as i32);
        let d = self.web.lane_delta(cur, target_lane);
        if d != 0 {
            self.droid_lane_f = self
                .web
                .normalize_lane_f(self.droid_lane_f + (d.signum() as f32) * 0.22);
        }
        if self.droid_fire_timer > 0 {
            self.droid_fire_timer -= 1;
        } else if !self.enemies.is_empty() && d.abs() <= 1 && self.shots.len() < 16 {
            self.droid_fire_timer = 10;
            self.shots.push(PlayerShot {
                lane: self.web.normalize_lane(self.droid_lane_f.floor() as i32),
                z: WEB_NEAR_Z + 1.0,
                speed: 5.5,
                powered: true,
            });
        }
    }

    fn trigger_superzapper(&mut self) {
        if self.szap_avail <= 0 {
            return;
        }
        self.pending_sounds.push(SoundEvent::Superzapper);
        self.szap_flash = 16;
        self.shake = 5.0;
        if self.szap_avail >= 2 {
            self.szap_avail = 1;
            self.add_banner("EAT ELECTRIC!".into(), 85);
            let doomed = std::mem::take(&mut self.enemies);
            for e in doomed {
                let (x, y) = self.web.lane_midpoint(e.lane);
                self.spawn_explosion(Vec3::new(x, y, e.z), 0xFF, 16);
                self.spawn_ring(Vec3::new(x, y, e.z), 0xFF, 1.3);
                self.add_score(enemy_points(e.kind));
                self.kills_in_wave += 1;
            }
            self.enemy_shots.clear();
        } else {
            self.szap_avail = 0;
            if !self.enemies.is_empty() {
                let idx = self.rng.range(self.enemies.len());
                let e = self.enemies.swap_remove(idx);
                let (x, y) = self.web.lane_midpoint(e.lane);
                self.spawn_explosion(Vec3::new(x, y, e.z), 0x0F, 18);
                self.spawn_ring(Vec3::new(x, y, e.z), 0x0F, 1.4);
                self.add_score(enemy_points(e.kind));
                self.kills_in_wave += 1;
            }
        }
    }

    fn update_player_shots(&mut self) {
        let mut i = 0;
        while i < self.shots.len() {
            self.shots[i].z += self.shots[i].speed;
            let shot_lane = self.shots[i].lane;
            let shot_z = self.shots[i].z;

            if shot_z > WEB_FAR_Z + 6.0 {
                self.shots.swap_remove(i);
                continue;
            }

            // 1. Intercept enemy bullets
            if let Some(es_idx) = self
                .enemy_shots
                .iter()
                .position(|es| es.lane == shot_lane && (es.z - shot_z).abs() < 8.5)
            {
                let es = self.enemy_shots.swap_remove(es_idx);
                let (x, y) = self.web.lane_midpoint(es.lane);
                self.spawn_explosion(Vec3::new(x, y, es.z), 0xFF, 6);
                self.shots.swap_remove(i);
                continue;
            }

            // 2. Hit enemy
            let hit_enemy = self
                .enemies
                .iter()
                .position(|e| e.lane == shot_lane && (e.z - shot_z).abs() < 11.0);
            if let Some(eidx) = hit_enemy {
                self.shots.swap_remove(i);
                self.damage_enemy(eidx);
                continue;
            }

            // 3. Chip down spikes
            if shot_lane < self.spikes.len()
                && self.spikes[shot_lane] < WEB_FAR_Z - 2.0
                && shot_z >= self.spikes[shot_lane]
            {
                let hit_z = self.spikes[shot_lane];
                self.spikes[shot_lane] = (self.spikes[shot_lane] + 10.0).min(WEB_FAR_Z);
                let (x, y) = self.web.lane_midpoint(shot_lane);
                self.spawn_explosion(Vec3::new(x, y, hit_z), 0x0F, 5);
                let pan = self.lane_pan(shot_lane);
                self.pending_sounds.push(SoundEvent::SpikeTink { pan });
                self.add_score(5);
                self.shots.swap_remove(i);
                continue;
            }

            i += 1;
        }
    }

    fn damage_enemy(&mut self, idx: usize) {
        // Special authentic Mirror (`rumirr` in `yak.s:12147`): pushes back & reflects shot!
        if self.enemies[idx].kind == EnemyKind::Mirror {
            self.enemies[idx].hp -= 1;
            self.enemies[idx].z += 14.0;
            let lane = self.enemies[idx].lane;
            let z = self.enemies[idx].z;
            let pan = self.lane_pan(lane);
            if self.enemies[idx].hp > 0 && z < WEB_FAR_Z {
                self.pending_sounds.push(SoundEvent::PulsarPulse { pan });
                self.enemy_shots.push(EnemyShot {
                    lane,
                    z: z - 4.0,
                    speed: 3.8,
                    reflected: true,
                });
                let (x, y) = self.web.lane_midpoint(lane);
                self.spawn_ring(Vec3::new(x, y, z), 0x88, 1.0);
                return;
            }
            // Otherwise falls through to destroy the Mirror for big points!
            self.enemies[idx].hp = 0;
        } else {
            self.enemies[idx].hp -= 1;
            if self.enemies[idx].hp > 0 {
                let lane = self.enemies[idx].lane;
                let z = self.enemies[idx].z;
                let (x, y) = self.web.lane_midpoint(lane);
                self.spawn_explosion(Vec3::new(x, y, z), 0x88, 6);
                let pan = self.lane_pan(lane);
                self.pending_sounds.push(SoundEvent::ShieldHit { pan });
                return;
            }
        }

        let e = self.enemies.swap_remove(idx);
        let (x, y) = self.web.lane_midpoint(e.lane);
        let pts = enemy_points(e.kind);
        self.add_score(pts);
        self.kills_in_wave += 1;
        let col = enemy_explosion_color(e.kind);
        self.spawn_explosion(Vec3::new(x, y, e.z), col, 18);
        self.spawn_ring(Vec3::new(x, y, e.z), col, 1.15);

        let pan = self.lane_pan(e.lane);
        match e.kind {
            EnemyKind::FlipperTanker | EnemyKind::FuseTanker | EnemyKind::PulsarTanker => {
                self.pending_sounds.push(SoundEvent::TankerSplit { pan });
            }
            EnemyKind::DemonHead
            | EnemyKind::SuperFlipper1
            | EnemyKind::SuperFlipper2
            | EnemyKind::Mirror => {
                self.pending_sounds.push(SoundEvent::ExplosionLarge { pan });
            }
            _ => {
                self.pending_sounds.push(SoundEvent::ExplosionNormal { pan });
            }
        }

        match e.kind {
            EnemyKind::FlipperTanker => self.spawn_tanker_children(e.lane, e.z, EnemyKind::Flipper),
            EnemyKind::FuseTanker => self.spawn_tanker_children(e.lane, e.z, EnemyKind::Fuseball),
            EnemyKind::PulsarTanker => self.spawn_tanker_children(e.lane, e.z, EnemyKind::Pulsar),
            _ => {}
        }

        // Authentic T2K power-up pacing (~every 4 kills so Particle Laser & Jump appear on Level 1!)
        if self.mode != GameMode::Traditional
            && self.kills_in_wave % 4 == 0
            && self.powerups.len() < 3
        {
            let pkind = self.next_powerup_kind();
            self.pending_sounds.push(SoundEvent::PowerUpSpawn);
            self.powerups.push(PowerUp {
                kind: pkind,
                lane: e.lane,
                z: e.z.clamp(WEB_NEAR_Z + 18.0, WEB_FAR_Z - 10.0),
                spin: 0.0,
            });
        }
    }

    fn spawn_tanker_children(&mut self, lane: usize, z: f32, child: EnemyKind) {
        for dir in [-1, 1] {
            let nl = self.web.step_lane(lane, dir).unwrap_or(lane);
            let e = self.make_enemy(child, nl, z);
            self.enemies.push(e);
        }
    }

    fn next_powerup_kind(&mut self) -> PowerUpKind {
        let step = self.powerup_step;
        self.powerup_step += 1;
        if !self.has_particle_laser {
            PowerUpKind::ParticleLaser
        } else if !self.has_jump && step >= 1 {
            PowerUpKind::Jump
        } else if !self.has_ai_droid && step >= 2 {
            PowerUpKind::AiDroid
        } else {
            match step % 5 {
                0 => PowerUpKind::WarpToken,
                1 => PowerUpKind::SuperzapperRecharge,
                2 => PowerUpKind::Bonus2000,
                3 => PowerUpKind::WarpToken,
                _ => {
                    if self.rng.range(4) == 0 {
                        PowerUpKind::ExtraLife
                    } else {
                        PowerUpKind::WarpToken
                    }
                }
            }
        }
    }

    fn spawn_enemy_by_init_id(&mut self, init_id: u8) {
        let lane = self.rng.range(self.web.num_lanes);
        let kind = match init_id {
            0 => {
                if self.level >= 16 && self.rng.range(3) == 0 {
                    EnemyKind::BlueFlipper
                } else {
                    EnemyKind::Flipper
                }
            }
            1 => EnemyKind::FlipperTanker,
            2 => EnemyKind::Spiker,
            3 => EnemyKind::Fuseball,
            4 => EnemyKind::Pulsar,
            5 => EnemyKind::FuseTanker,
            6 => EnemyKind::PulsarTanker,
            7 => EnemyKind::SuperFlipper1,
            8 => EnemyKind::Mirror,
            9 => EnemyKind::EnemyDroid,
            10 => EnemyKind::DemonHead,
            11 => EnemyKind::SuperFlipper2,
            _ => EnemyKind::Flipper,
        };
        let enemy = self.make_enemy(kind, lane, WEB_FAR_Z - 2.0);
        self.enemies.push(enemy);
    }

    fn make_enemy(&mut self, kind: EnemyKind, lane: usize, z: f32) -> Enemy {
        let beast_mul = if self.mode == GameMode::Beastly { 1.32 } else { 1.0 };
        let speed_scale = (1.0 + (self.level.saturating_sub(1) as f32 * 0.015).min(0.9)) * beast_mul;
        let (vz, hp) = match kind {
            EnemyKind::Flipper => (0.72 * speed_scale, 1),
            EnemyKind::BlueFlipper => (0.90 * speed_scale, 1),
            EnemyKind::SuperFlipper1 => (1.05 * speed_scale, 2),
            EnemyKind::SuperFlipper2 => (1.15 * speed_scale, 2),
            EnemyKind::FlipperTanker | EnemyKind::FuseTanker | EnemyKind::PulsarTanker => {
                (0.55 * speed_scale, 1)
            }
            EnemyKind::Spiker => (0.80 * speed_scale, 1),
            EnemyKind::Fuseball => (0.92 * speed_scale, 1),
            EnemyKind::Pulsar => (0.62 * speed_scale, 1),
            EnemyKind::Mirror => (0.58 * speed_scale, 5),
            EnemyKind::EnemyDroid => (0.75 * speed_scale, 2),
            EnemyKind::DemonHead => (0.68 * speed_scale, 3),
        };
        let peak_z = WEB_NEAR_Z + 22.0 + self.rng.f32() * 75.0;
        let dir = if self.rng.range(2) == 0 { -1 } else { 1 };
        Enemy {
            kind,
            lane,
            lane_visual: lane as f32,
            z,
            vz,
            hp,
            flip_timer: 25 + self.rng.range(35) as i32,
            flip_progress: 0.0,
            flip_dir: dir,
            spiker_peak_z: peak_z,
            spiker_retreating: false,
            pulse_timer: 65 + self.rng.range(60) as i32,
            pulsing: false,
            fire_timer: 50 + self.rng.range(90) as i32,
            spin: self.rng.f32() * TAU,
        }
    }

    fn update_enemies(&mut self) {
        let player_lane = self.current_player_lane();
        let mut player_hit = false;
        let mut captured_by: Option<usize> = None;
        let mut new_enemy_shots = Vec::new();
        let mut remove_indices = Vec::new();

        for (idx, e) in self.enemies.iter_mut().enumerate() {
            e.spin += 0.09;
            if e.flip_progress > 0.0 {
                e.flip_progress = (e.flip_progress - 0.085).max(0.0);
            }

            e.fire_timer -= 1;
            if e.fire_timer <= 0 && e.z > WEB_NEAR_Z + 25.0 && e.z < WEB_FAR_Z - 15.0 {
                let can_fire = !matches!(
                    e.kind,
                    EnemyKind::Fuseball | EnemyKind::Pulsar | EnemyKind::Mirror
                );
                if can_fire {
                    new_enemy_shots.push(EnemyShot {
                        lane: e.lane,
                        z: e.z - 4.0,
                        speed: 2.3 + (self.level as f32 * 0.02).min(1.4),
                        reflected: false,
                    });
                }
                e.fire_timer = if e.kind == EnemyKind::EnemyDroid {
                    38 + (self.rng.range(35) as i32)
                } else {
                    75 + (self.rng.range(100) as i32)
                };
            }

            match e.kind {
                EnemyKind::Flipper
                | EnemyKind::BlueFlipper
                | EnemyKind::SuperFlipper1
                | EnemyKind::SuperFlipper2
                | EnemyKind::DemonHead => {
                    if e.z > WEB_NEAR_Z {
                        e.z = (e.z - e.vz).max(WEB_NEAR_Z);
                        let can_mid_flip = self.level >= 2 || e.kind != EnemyKind::Flipper;
                        if can_mid_flip {
                            e.flip_timer -= 1;
                            if e.flip_timer <= 0 {
                                if let Some(nl) = self.web.step_lane(e.lane, e.flip_dir) {
                                    e.lane = nl;
                                    e.flip_progress = 1.0;
                                    e.flip_timer = 34 + self.rng.range(24) as i32;
                                } else {
                                    e.flip_dir = -e.flip_dir;
                                    e.flip_timer = 14;
                                }
                            }
                        }
                    } else {
                        e.flip_timer -= 1;
                        if e.flip_timer <= 0 {
                            let delta = self.web.lane_delta(e.lane, player_lane);
                            let step_dir = if delta == 0 {
                                e.flip_dir
                            } else {
                                delta.signum()
                            };
                            if let Some(nl) = self.web.step_lane(e.lane, step_dir) {
                                e.lane = nl;
                                e.flip_dir = step_dir;
                                e.flip_progress = 1.0;
                            }
                            e.flip_timer = 18;
                        }
                        if e.lane == player_lane && !self.claw_jumping && self.invuln_timer == 0 {
                            // Authentic Claw Capture instead of instant pop-death!
                            captured_by = Some(idx);
                        }
                    }
                    let diff = shortest_lane_diff_f(
                        e.lane_visual,
                        e.lane as f32,
                        self.web.num_lanes as f32,
                        self.web.connected(),
                    );
                    e.lane_visual = self.web.normalize_lane_f(e.lane_visual + diff * 0.28);
                }

                EnemyKind::Mirror => {
                    // Hovers at `WEB_NEAR_Z + 40` (`webz - 40` in `yak.s:12140`)!
                    if e.z > WEB_NEAR_Z + 40.0 {
                        e.z = (e.z - e.vz).max(WEB_NEAR_Z + 40.0);
                    }
                    e.lane_visual = e.lane as f32;
                }

                EnemyKind::EnemyDroid => {
                    // Hostile AI Droid hovers mid-web and stalks the player's lane
                    if e.z > WEB_NEAR_Z + 55.0 {
                        e.z = (e.z - e.vz).max(WEB_NEAR_Z + 55.0);
                    }
                    e.flip_timer -= 1;
                    if e.flip_timer <= 0 {
                        let d = self.web.lane_delta(e.lane, player_lane);
                        if d != 0 {
                            if let Some(nl) = self.web.step_lane(e.lane, d.signum()) {
                                e.lane = nl;
                            }
                        }
                        e.flip_timer = 22;
                    }
                    let diff = shortest_lane_diff_f(
                        e.lane_visual,
                        e.lane as f32,
                        self.web.num_lanes as f32,
                        self.web.connected(),
                    );
                    e.lane_visual = self.web.normalize_lane_f(e.lane_visual + diff * 0.25);
                }

                EnemyKind::FlipperTanker | EnemyKind::FuseTanker | EnemyKind::PulsarTanker => {
                    e.z -= e.vz;
                    e.lane_visual = e.lane as f32;
                    if e.z <= WEB_NEAR_Z + 2.0 {
                        remove_indices.push(idx);
                    }
                }

                EnemyKind::Spiker => {
                    e.lane_visual = e.lane as f32;
                    if !e.spiker_retreating {
                        e.z -= e.vz;
                        if e.lane < self.spikes.len() && e.z < self.spikes[e.lane] {
                            self.spikes[e.lane] = e.z;
                        }
                        if e.z <= e.spiker_peak_z {
                            e.spiker_retreating = true;
                        }
                    } else {
                        e.z += e.vz * 1.1;
                        if e.z >= WEB_FAR_Z {
                            remove_indices.push(idx);
                        }
                    }
                }

                EnemyKind::Fuseball => {
                    if e.z > WEB_NEAR_Z {
                        e.z = (e.z - e.vz).max(WEB_NEAR_Z);
                        e.flip_timer -= 1;
                        if e.flip_timer <= 0 {
                            let dir = if self.rng.range(2) == 0 { -1 } else { 1 };
                            if let Some(nl) = self.web.step_lane(e.lane, dir) {
                                e.lane = nl;
                            }
                            e.flip_timer = 18 + self.rng.range(18) as i32;
                        }
                    } else {
                        e.flip_timer -= 1;
                        if e.flip_timer <= 0 {
                            let d = self.web.lane_delta(e.lane, player_lane);
                            if d != 0 {
                                if let Some(nl) = self.web.step_lane(e.lane, d.signum()) {
                                    e.lane = nl;
                                }
                            }
                            e.flip_timer = 16;
                        }
                        if e.lane == player_lane && !self.claw_jumping && self.invuln_timer == 0 {
                            player_hit = true;
                        }
                    }
                    let diff = shortest_lane_diff_f(
                        e.lane_visual,
                        e.lane as f32,
                        self.web.num_lanes as f32,
                        self.web.connected(),
                    );
                    e.lane_visual = self.web.normalize_lane_f(e.lane_visual + diff * 0.35);
                }

                EnemyKind::Pulsar => {
                    if e.z > WEB_NEAR_Z + 8.0 {
                        e.z = (e.z - e.vz).max(WEB_NEAR_Z + 8.0);
                    }
                    e.pulse_timer -= 1;
                    if e.pulse_timer <= 0 {
                        e.pulsing = !e.pulsing;
                        e.pulse_timer = if e.pulsing { 40 } else { 85 };
                        if e.pulsing {
                            let (px, _) = self.web.lane_midpoint(e.lane);
                            let pan = ((px - self.web.center_x) / 48.0).clamp(-0.75, 0.75);
                            self.pending_sounds.push(SoundEvent::PulsarPulse { pan });
                        } else if let Some(nl) = self.web.step_lane(e.lane, e.flip_dir) {
                            e.lane = nl;
                        } else {
                            e.flip_dir = -e.flip_dir;
                        }
                    }
                    if e.pulsing
                        && e.lane == player_lane
                        && !self.claw_jumping
                        && self.invuln_timer == 0
                    {
                        player_hit = true;
                    }
                    let diff = shortest_lane_diff_f(
                        e.lane_visual,
                        e.lane as f32,
                        self.web.num_lanes as f32,
                        self.web.connected(),
                    );
                    e.lane_visual = self.web.normalize_lane_f(e.lane_visual + diff * 0.25);
                }
            }
        }

        for idx in remove_indices.into_iter().rev() {
            if captured_by == Some(idx) {
                captured_by = None;
            }
            let e = self.enemies.swap_remove(idx);
            match e.kind {
                EnemyKind::FlipperTanker => {
                    self.spawn_tanker_children(e.lane, WEB_NEAR_Z + 4.0, EnemyKind::Flipper)
                }
                EnemyKind::FuseTanker => {
                    self.spawn_tanker_children(e.lane, WEB_NEAR_Z + 4.0, EnemyKind::Fuseball)
                }
                EnemyKind::PulsarTanker => {
                    self.spawn_tanker_children(e.lane, WEB_NEAR_Z + 12.0, EnemyKind::Pulsar)
                }
                _ => {}
            }
        }

        self.enemy_shots.extend(new_enemy_shots);

        if let Some(cidx) = captured_by {
            if cidx < self.enemies.len() {
                self.enemies.swap_remove(cidx);
                self.capture_lane = player_lane;
                self.capture_z = WEB_NEAR_Z;
                self.capture_hits_left = 3;
                self.state = GameState::ClawCaptured;
                self.add_banner("CAPTURED! FIRE/ZAP!".into(), 90);
                self.pending_sounds.push(SoundEvent::VoiceScream);
                return;
            }
        }

        if player_hit {
            self.kill_player();
        }
    }

    fn update_enemy_shots(&mut self) {
        let player_lane = self.current_player_lane();
        let mut hit = false;
        self.enemy_shots.retain_mut(|es| {
            es.z -= es.speed;
            if es.z <= WEB_NEAR_Z + 3.0 {
                if es.lane == player_lane && !self.claw_jumping && self.invuln_timer == 0 {
                    hit = true;
                }
                return false;
            }
            true
        });
        if hit {
            self.kill_player();
        }
    }

    fn update_powerups(&mut self) {
        let player_lane = self.current_player_lane();
        let mut collected = Vec::new();
        self.powerups.retain_mut(|pu| {
            pu.z -= 1.05;
            pu.spin += 0.14;
            if pu.z <= WEB_NEAR_Z + 5.0 {
                if pu.lane == player_lane {
                    collected.push((pu.kind, pu.lane));
                    return false;
                }
                if pu.z <= WEB_NEAR_Z - 6.0 {
                    return false;
                }
            }
            true
        });

        for (kind, lane) in collected {
            let (x, y) = self.web.lane_midpoint(lane);
            self.spawn_ring(Vec3::new(x, y, WEB_NEAR_Z), 0x0F, 1.4);
            self.apply_powerup(kind);
        }
    }

    fn apply_powerup(&mut self, kind: PowerUpKind) {
        self.pending_sounds.push(SoundEvent::PowerUpCollect);
        match kind {
            PowerUpKind::ParticleLaser => {
                self.has_particle_laser = true;
                self.add_score(1000);
                self.add_banner("PARTICLE LASER!".into(), 95);
                self.pending_sounds.push(SoundEvent::VoiceExcellent);
            }
            PowerUpKind::Jump => {
                self.has_jump = true;
                self.add_score(1000);
                self.add_banner("JUMP ENABLED!".into(), 95);
                self.pending_sounds.push(SoundEvent::VoiceExcellent);
            }
            PowerUpKind::AiDroid => {
                self.has_ai_droid = true;
                self.droid_lane_f = self.claw_lane_f;
                self.add_score(1500);
                self.add_banner("AI DROID!".into(), 95);
                self.pending_sounds.push(SoundEvent::VoiceExcellent);
            }
            PowerUpKind::SuperzapperRecharge => {
                self.szap_avail = 2;
                self.add_score(1000);
                self.add_banner("SUPERZAPPER RECHARGE!".into(), 95);
                self.pending_sounds.push(SoundEvent::VoiceSuperzapperRecharge);
            }
            PowerUpKind::WarpToken => {
                self.warp_tokens = (self.warp_tokens + 1).min(3);
                self.add_score(1000);
                self.add_banner(format!("WARP TOKEN {}/3!", self.warp_tokens), 90);
                self.pending_sounds.push(SoundEvent::VoiceYes);
            }
            PowerUpKind::Bonus2000 => {
                self.add_score(2000);
                self.add_banner("2000 POINTS!".into(), 80);
                self.pending_sounds.push(SoundEvent::VoiceYes);
            }
            PowerUpKind::ExtraLife => {
                self.lives += 1;
                self.add_banner("EXCELLENT! 1UP!".into(), 100);
                self.pending_sounds.push(SoundEvent::VoiceOneUp);
            }
        }
    }

    fn begin_warp_out(&mut self) {
        self.state = GameState::WebWarpOut;
        self.warp_z = 0.0;
        self.claw_jumping = false;
        self.claw_vz = 0.0;
        self.enemy_shots.clear();
        self.powerups.clear();
        self.add_banner("LEVEL CLEAR!".into(), 80);
        self.spawn_fireworks();
        self.pending_sounds.push(SoundEvent::LevelCleared);
        self.pending_sounds.push(SoundEvent::WarpZoom);
    }

    fn spawn_fireworks(&mut self) {
        let colors = [0xFF, 0x0F, 0xF0, 0xA0, 0x02];
        for i in 0..4 {
            let fx = self.web.center_x + (self.rng.f32() - 0.5) * 60.0;
            let fy = self.web.center_y + (self.rng.f32() - 0.5) * 40.0;
            let fz = WEB_NEAR_Z + 35.0 + self.rng.f32() * 60.0;
            let col = colors[i % colors.len()];
            self.spawn_explosion(Vec3::new(fx, fy, fz), col, 22);
            self.spawn_ring(Vec3::new(fx, fy, fz), col, 1.5);
        }
    }

    fn kill_player(&mut self) {
        if self.state == GameState::PlayerDying {
            return;
        }
        let (x, y) = self.web.lane_midpoint(self.current_player_lane());
        self.spawn_explosion(Vec3::new(x, y, self.claw_z), 0xFF, 38);
        self.spawn_explosion(Vec3::new(x, y, self.claw_z), 0xF0, 24);
        self.spawn_ring(Vec3::new(x, y, self.claw_z), 0xF0, 1.6);
        self.pending_sounds.push(SoundEvent::PlayerDeath);
        self.pending_sounds.push(SoundEvent::VoiceScream);
        self.shake = 7.5;
        self.lives -= 1;
        self.has_particle_laser = false;
        self.has_jump = false;
        if self.mode != GameMode::TempestPlus {
            self.has_ai_droid = false;
        }
        self.powerup_step = 0;
        self.death_timer = 75;
        self.state = GameState::PlayerDying;
    }

    fn add_score(&mut self, pts: u32) {
        if self.attract_mode {
            return;
        }
        let mult = if self.mode == GameMode::Beastly { 2 } else { 1 };
        self.score = self.score.saturating_add(pts * mult);
        if self.score > self.high_score {
            self.high_score = self.score;
        }
        if self.score >= self.next_extra_life {
            self.lives += 1;
            self.next_extra_life += 30_000;
            self.add_banner("EXTRA LIFE!".into(), 90);
            self.pending_sounds.push(SoundEvent::VoiceOneUp);
        }
    }

    fn add_banner(&mut self, text: String, timer: u16) {
        self.banners.push(HudBanner {
            text,
            timer,
            y_offset: 0.0,
        });
        if self.banners.len() > 3 {
            self.banners.remove(0);
        }
    }

    fn spawn_explosion(&mut self, pos: Vec3, cry_color: u8, count: usize) {
        for _ in 0..count {
            let theta = self.rng.f32() * TAU;
            let phi = (self.rng.f32() - 0.5) * PI;
            let spd = 0.6 + self.rng.f32() * 2.4;
            let vel = Vec3::new(
                theta.cos() * phi.cos() * spd,
                theta.sin() * phi.cos() * spd,
                phi.sin() * spd * 1.4,
            );
            let life = 18 + self.rng.range(24) as u16;
            self.particles.push(Particle {
                pos,
                vel,
                cry_color,
                life,
                max_life: life,
            });
        }
    }

    fn spawn_ring(&mut self, pos: Vec3, cry_color: u8, expand_speed: f32) {
        self.rings.push(ShockRing {
            pos,
            radius: 2.0,
            expand_speed,
            cry_color,
            life: 20,
            max_life: 20,
        });
    }

    fn update_stars(&mut self) {
        let speed = match self.state {
            GameState::WebWarpOut | GameState::BonusRound => 4.2,
            GameState::WebZoomIn => 2.2,
            _ => 0.75,
        };
        for st in &mut self.stars {
            st.z -= speed;
            if st.z < 12.0 {
                st.z = 250.0;
                st.x = (self.rng.f32() - 0.5) * 320.0;
                st.y = (self.rng.f32() - 0.5) * 220.0;
            }
        }
    }

    fn update_particles(&mut self) {
        self.particles.retain_mut(|p| {
            p.pos.x += p.vel.x;
            p.pos.y += p.vel.y;
            p.pos.z += p.vel.z;
            p.vel.x *= 0.96;
            p.vel.y *= 0.96;
            p.vel.z *= 0.96;
            p.life = p.life.saturating_sub(1);
            p.life > 0
        });
    }

    fn update_rings(&mut self) {
        self.rings.retain_mut(|r| {
            r.radius += r.expand_speed;
            r.life = r.life.saturating_sub(1);
            r.life > 0
        });
    }

    fn update_banners(&mut self) {
        self.banners.retain_mut(|b| {
            b.timer = b.timer.saturating_sub(1);
            b.y_offset -= 0.12;
            b.timer > 0
        });
    }

    fn update_camera_follow(&mut self, extra_roll: f32) {
        let (cx, cy, _) = self.web.sample_lane_center(self.claw_lane_f);
        let target_x = self.web.center_x * 0.65 + (cx - self.web.center_x) * 0.25;
        let target_y = self.web.center_y * 0.35 + (cy - self.web.center_y) * 0.22 - 5.0;
        let jump_z_pull = (self.claw_z - WEB_NEAR_Z) * 0.55;
        let target_z = -10.0 + jump_z_pull;

        let shake_x = if self.shake > 0.0 {
            (self.rng.f32() - 0.5) * self.shake
        } else {
            0.0
        };
        let shake_y = if self.shake > 0.0 {
            (self.rng.f32() - 0.5) * self.shake
        } else {
            0.0
        };

        self.cam.x += (target_x - self.cam.x) * 0.16 + shake_x;
        self.cam.y += (target_y - self.cam.y) * 0.16 + shake_y;
        self.cam.z += (target_z - self.cam.z) * 0.18;
        self.cam.roll = extra_roll;
        self.cam.pitch = 0.0;
        self.cam.yaw = 0.0;
    }

    // -------------------------------------------------------------------------
    // Rendering
    // -------------------------------------------------------------------------

    pub fn render(&self, fb: &mut Framebuffer, assets: &Assets) {
        if self.state == GameState::BonusRound {
            if let Some(ref b) = self.bonus {
                b.render(fb, assets);
                for (i, ban) in self.banners.iter().enumerate() {
                    let y = 52 + (i as i32 * 22) + ban.y_offset as i32;
                    fb.draw_text_centered(assets, &AFONT, y, &ban.text);
                }
                return;
            }
        }

        if self.melt_timer > 0 {
            fb.melt_o_vision(self.tick, 86);
        } else if self.state == GameState::WebWarpOut {
            fb.fade(1);
        } else if self.szap_flash > 0 {
            let bg = if (self.tick / 2) % 2 == 0 {
                cry_to_xrgb(0x02, 70)
            } else {
                cry_to_xrgb(0xF0, 60)
            };
            fb.clear(bg);
        } else {
            fb.clear(0x00000000);
        }

        self.render_stars(fb);

        let mut pulsar_lanes = vec![false; self.web.num_lanes];
        for e in &self.enemies {
            if e.kind == EnemyKind::Pulsar && e.pulsing && e.lane < pulsar_lanes.len() {
                pulsar_lanes[e.lane] = true;
            }
        }

        let web_cry = Web::cry_color_for_level(
            if self.state == GameState::Title {
                self.title_start_level
            } else if self.state == GameState::RotarySetup {
                1
            } else {
                self.level
            },
            self.tick,
        );
        let hl_lane = match self.state {
            GameState::Title
            | GameState::GameOver
            | GameState::HighScores
            | GameState::EnterInitials => usize::MAX,
            _ => self.current_player_lane(),
        };
        self.web.render(
            fb,
            &self.cam,
            self.web_z_offset,
            self.solid_web,
            web_cry,
            hl_lane,
            &pulsar_lanes,
            self.szap_flash,
            self.tick,
        );

        match self.state {
            GameState::RotarySetup => {
                self.render_claw(fb);
                self.render_rotary_setup_overlay(fb, assets);
                return;
            }
            GameState::Title => {
                self.render_title_overlay(fb, assets);
                return;
            }
            GameState::GameOver => {
                self.render_game_over_overlay(fb, assets);
                return;
            }
            GameState::HighScores => {
                self.render_high_scores_overlay(fb, assets);
                return;
            }
            GameState::EnterInitials => {
                self.render_enter_initials_overlay(fb, assets);
                return;
            }
            _ => {}
        }

        self.render_spikes(fb);
        self.render_powerups(fb);
        self.render_enemies(fb);
        self.render_shots(fb);

        if self.mode == GameMode::TempestDuel {
            self.render_duel_p2_claw(fb);
        }
        if self.has_ai_droid {
            self.render_ai_droid(fb);
        }
        if self.state == GameState::ClawCaptured {
            self.render_captured_claw(fb);
        } else if self.state != GameState::PlayerDying {
            let blink_hide = self.invuln_timer > 0 && (self.tick / 3) % 2 == 0;
            if !blink_hide {
                self.render_claw(fb);
            }
        }

        self.render_rings(fb);
        self.render_particles(fb);
        self.render_hud(fb, assets);
    }

    fn render_stars(&self, fb: &mut Framebuffer) {
        let dot_sz = (fb.scale().round() as i32).clamp(1, 3);
        for st in &self.stars {
            if let Some((sx, sy, vz)) =
                self.cam
                    .project_to(Vec3::new(st.x, st.y, st.z), fb.width, fb.height)
            {
                let inten = ((1.0 - vz / 260.0) * 235.0).clamp(35.0, 255.0) as u8;
                let col = cry_to_xrgb(st.cry_color, inten);
                let px = sx.round() as i32;
                let py = sy.round() as i32;
                if vz < 100.0 {
                    fb.fill_rect_native(px, py, dot_sz, dot_sz, col);
                } else {
                    fb.put_pixel(px, py, col);
                }
            }
        }
    }

    fn render_spikes(&self, fb: &mut Framebuffer) {
        let tip_r = (fb.scale().round() as i32).clamp(1, 3);
        for (lane, &front_z) in self.spikes.iter().enumerate() {
            if front_z >= WEB_FAR_Z - 2.0 {
                continue;
            }
            let (mx, my) = self.web.lane_midpoint(lane);
            let a = Vec3::new(mx, my, front_z + self.web_z_offset);
            let b = Vec3::new(mx, my, WEB_FAR_Z + self.web_z_offset);
            fb.draw_line_3d(&self.cam, a, b, 0x0F, 240.0, true, true);
            if let Some((sx, sy, _)) = self.cam.project_to(a, fb.width, fb.height) {
                let px = sx.round() as i32;
                let py = sy.round() as i32;
                let tip = cry_to_xrgb(0xFF, 255);
                fb.fill_rect_native(px - tip_r, py - tip_r, tip_r * 2 + 1, tip_r * 2 + 1, tip);
            }
        }
    }

    fn render_powerups(&self, fb: &mut Framebuffer) {
        let wire = !self.solid_web;
        for pu in &self.powerups {
            let (mx, my) = self.web.lane_midpoint(pu.lane);
            let pos = Vec3::new(mx, my, pu.z + self.web_z_offset);
            let (model, col) = match pu.kind {
                PowerUpKind::ParticleLaser => (&MODEL_PWRLASER, Some(0xFF)),
                PowerUpKind::Jump => (&MODEL_ARR, Some(0x0F)),
                PowerUpKind::AiDroid => (&MODEL_ADROID, Some(0x88)),
                PowerUpKind::SuperzapperRecharge => (&MODEL_DCHEV, Some(0xF0)),
                PowerUpKind::WarpToken => (&MODEL_EPYR, Some(0xA0)),
                PowerUpKind::Bonus2000 => (&MODEL_EPYR, Some(0xFF)),
                PowerUpKind::ExtraLife => (&MODEL_SCLAW4, Some(0x0F)),
            };
            let ring_r = 4.2 + (self.tick as f32 * 0.22).sin() * 1.4;
            fb.draw_ring_3d(&self.cam, pos, ring_r, 12, col.unwrap_or(0xFF), 210.0, false);
            let pulse = 0.34 + (self.tick as f32 * 0.2).sin() * 0.05;
            fb.draw_poly_model_3d(&self.cam, model, pos, pu.spin, pulse, 1.0, col, wire);
        }
    }

    fn render_enemies(&self, fb: &mut Framebuffer) {
        let mut order: Vec<usize> = (0..self.enemies.len()).collect();
        order.sort_by(|&a, &b| self.enemies[b].z.total_cmp(&self.enemies[a].z));

        let wave_flip_col =
            FLIPPER_CRY_COLORS[((self.level.saturating_sub(1)) / 4) % FLIPPER_CRY_COLORS.len()];
        let wire = !self.solid_web;

        for idx in order {
            let e = &self.enemies[idx];
            let (x, y, lane_angle) = self.web.sample_lane_center(e.lane_visual);
            // Rail-tumbling 180° flip arc (`run_flipper` in `yak.s`)!
            let tumble_angle = e.flip_progress * PI * e.flip_dir as f32;
            let hop_z = (e.flip_progress * PI).sin() * -4.0;
            let pos = Vec3::new(x, y, e.z + hop_z + self.web_z_offset);
            let base_scale = (self.web.lane_width(e.lane) / 11.5).clamp(0.36, 0.62);

            match e.kind {
                EnemyKind::Flipper => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_S_FLIPPER,
                        pos,
                        lane_angle + tumble_angle + (e.spin * 0.25).sin() * 0.15,
                        base_scale,
                        1.0,
                        Some(wave_flip_col),
                        wire,
                    );
                }
                EnemyKind::BlueFlipper => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_BLUEFLIPPER,
                        pos,
                        lane_angle + tumble_angle,
                        base_scale,
                        1.0,
                        None,
                        wire,
                    );
                }
                EnemyKind::SuperFlipper1 => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_S_FLIP1,
                        pos,
                        lane_angle + tumble_angle + e.spin * 0.2,
                        base_scale * 1.05,
                        1.0,
                        None,
                        wire,
                    );
                }
                EnemyKind::SuperFlipper2 => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_S_FLIP2,
                        pos,
                        lane_angle + tumble_angle - e.spin * 0.2,
                        base_scale * 1.08,
                        1.0,
                        None,
                        wire,
                    );
                }
                EnemyKind::FlipperTanker => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_S_FLIPTANK,
                        pos,
                        e.spin * 0.4,
                        base_scale * 1.15,
                        1.0,
                        None,
                        wire,
                    );
                }
                EnemyKind::FuseTanker => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_S_FLIPTANK2,
                        pos,
                        e.spin * 0.5,
                        base_scale * 1.1,
                        1.0,
                        Some(0x0F),
                        wire,
                    );
                }
                EnemyKind::PulsarTanker => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_S_FLIPTANK,
                        pos,
                        e.spin * 0.5,
                        base_scale * 1.15,
                        1.0,
                        Some(0xA0),
                        wire,
                    );
                }
                EnemyKind::Spiker => {
                    let col = if (self.tick / 3) % 2 == 0 { 0x0F } else { 0xFF };
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_PSHOT,
                        pos,
                        e.spin * 1.8,
                        base_scale * 1.05,
                        1.0,
                        Some(col),
                        wire,
                    );
                }
                EnemyKind::Fuseball => {
                    for arm in 0..4 {
                        let a = e.spin * 1.5 + (arm as f32) * (PI * 0.5);
                        let m = if arm % 2 == 0 {
                            &MODEL_FBPIECE1
                        } else {
                            &MODEL_FBPIECE2
                        };
                        let col = [0xFF, 0xF0, 0x0F, 0x88][(arm + (self.tick as usize / 2)) % 4];
                        fb.draw_poly_model_3d(
                            &self.cam,
                            m,
                            pos,
                            a,
                            base_scale * 1.1,
                            1.0,
                            Some(col),
                            wire,
                        );
                    }
                }
                EnemyKind::Pulsar => {
                    let frames = [
                        &MODEL_SPULS1,
                        &MODEL_SPULS2,
                        &MODEL_SPULS3,
                        &MODEL_SPULS4,
                        &MODEL_SPULS5,
                        &MODEL_SPULS6,
                    ];
                    let fi = ((self.tick / 3) as usize) % frames.len();
                    let col = if e.pulsing { Some(0x88) } else { None };
                    fb.draw_poly_model_3d(
                        &self.cam,
                        frames[fi],
                        pos,
                        lane_angle,
                        base_scale * 1.05,
                        1.0,
                        col,
                        wire,
                    );
                }
                EnemyKind::Mirror => {
                    let col = if (self.tick / 3) % 2 == 0 {
                        Some(0x88)
                    } else {
                        None
                    };
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_MIRR,
                        pos,
                        e.spin * 0.7,
                        base_scale * 1.15,
                        1.0,
                        col,
                        wire,
                    );
                }
                EnemyKind::EnemyDroid => {
                    fb.draw_poly_model_3d(
                        &self.cam,
                        &MODEL_ADROID,
                        pos,
                        lane_angle + e.spin,
                        base_scale * 1.05,
                        1.0,
                        Some(0xF0),
                        wire,
                    );
                }
                EnemyKind::DemonHead => {
                    let m = if (self.tick / 6) % 2 == 0 {
                        &MODEL_HORNM1
                    } else {
                        &MODEL_HORNM3
                    };
                    fb.draw_poly_model_3d(
                        &self.cam,
                        m,
                        pos,
                        lane_angle + tumble_angle,
                        base_scale * 1.25,
                        1.0,
                        None,
                        wire,
                    );
                }
            }
        }
    }

    fn render_shots(&self, fb: &mut Framebuffer) {
        let wire = !self.solid_web;
        for s in &self.shots {
            let (mx, my) = self.web.lane_midpoint(s.lane);
            let p0 = Vec3::new(mx, my, s.z + self.web_z_offset);
            let p1 = Vec3::new(mx, my, (s.z + 9.0).min(WEB_FAR_Z) + self.web_z_offset);
            let col = if s.powered {
                if (self.tick / 2) % 2 == 0 { 0x0F } else { 0xFF }
            } else {
                0xFF
            };
            fb.draw_line_3d(&self.cam, p0, p1, col, 255.0, true, true);
            fb.draw_poly_model_3d(
                &self.cam,
                &MODEL_PSHOT,
                p0,
                self.tick as f32 * 0.3,
                0.16,
                1.0,
                Some(col),
                wire,
            );
        }

        for es in &self.enemy_shots {
            let (mx, my) = self.web.lane_midpoint(es.lane);
            let pos = Vec3::new(mx, my, es.z + self.web_z_offset);
            let col = if es.reflected {
                if (self.tick / 2) % 2 == 0 { 0x0F } else { 0xA0 }
            } else if (self.tick / 2) % 2 == 0 {
                0xF0
            } else {
                0x88
            };
            fb.draw_poly_model_3d(
                &self.cam,
                &MODEL_PSHOT,
                pos,
                self.tick as f32 * 0.25,
                if es.reflected { 0.28 } else { 0.22 },
                1.0,
                Some(col),
                wire,
            );
        }
    }

    fn render_ai_droid(&self, fb: &mut Framebuffer) {
        let (x, y, angle) = self.web.sample_lane_center(self.droid_lane_f);
        let hover_z = WEB_NEAR_Z - 6.0 + (self.tick as f32 * 0.12).sin() * 2.5 + self.web_z_offset;
        fb.draw_poly_model_3d(
            &self.cam,
            &MODEL_ADROID,
            Vec3::new(x, y, hover_z),
            angle + self.tick as f32 * 0.08,
            0.28,
            1.0,
            Some(0x0F),
            !self.solid_web,
        );
    }

    fn render_duel_p2_claw(&self, fb: &mut Framebuffer) {
        let lane = self.web.normalize_lane(self.duel.p2_lane_f.floor() as i32);
        let (x, y) = self.web.lane_midpoint(lane);
        let angle = self.web.lane_orient_rad(lane) + PI;
        let pos = Vec3::new(x, y, WEB_FAR_Z - 2.0);
        let scale = (self.web.lane_width(lane) / 11.5).clamp(0.40, 0.72);
        fb.draw_poly_model_3d(
            &self.cam,
            &MODEL_SCLAW4,
            pos,
            angle,
            scale,
            1.0,
            Some(0xA0),
            !self.solid_web,
        );
    }

    fn render_captured_claw(&self, fb: &mut Framebuffer) {
        let (x, y) = self.web.lane_midpoint(self.capture_lane);
        let pos = Vec3::new(x, y, self.capture_z);
        let spin = self.tick as f32 * 0.35;
        fb.draw_poly_model_3d(
            &self.cam,
            &MODEL_SCLAW4,
            pos,
            spin,
            0.44,
            1.0,
            Some(0xFF),
            !self.solid_web,
        );
        fb.draw_poly_model_3d(
            &self.cam,
            &MODEL_S_FLIPPER,
            Vec3::new(x, y, self.capture_z + 2.5),
            -spin,
            0.52,
            1.0,
            Some(0xF0),
            !self.solid_web,
        );
    }

    fn render_claw(&self, fb: &mut Framebuffer) {
        let lane = self.current_player_lane();
        let (x, y) = self.web.lane_midpoint(lane);
        let angle = self.web.lane_orient_rad(lane);
        let pos = Vec3::new(x, y, self.claw_z + self.web_z_offset);
        let scale = (self.web.lane_width(lane) / 14.5).clamp(0.32, 0.56);

        let frac = self.claw_lane_f.rem_euclid(1.0);
        let pose_idx = ((frac * 8.0) as usize).min(7);

        let sclaws = [
            &MODEL_SCLAW0,
            &MODEL_SCLAW1,
            &MODEL_SCLAW2,
            &MODEL_SCLAW3,
            &MODEL_SCLAW4,
            &MODEL_SCLAW5,
            &MODEL_SCLAW6,
            &MODEL_SCLAW7,
        ];
        let gsclaws = [
            &MODEL_GSCLAW0,
            &MODEL_GSCLAW1,
            &MODEL_GSCLAW2,
            &MODEL_GSCLAW3,
            &MODEL_GSCLAW4,
            &MODEL_GSCLAW5,
            &MODEL_GSCLAW6,
            &MODEL_GSCLAW7,
        ];
        let model = if self.has_particle_laser {
            gsclaws[pose_idx]
        } else {
            sclaws[pose_idx]
        };
        let color = if self.has_particle_laser {
            Some(0x0F)
        } else {
            None
        };
        fb.draw_poly_model_3d(&self.cam, model, pos, angle, scale, 1.0, color, !self.solid_web);
    }

    fn render_rings(&self, fb: &mut Framebuffer) {
        for r in &self.rings {
            let inten = (r.life as f32 / r.max_life.max(1) as f32) * 255.0;
            fb.draw_ring_3d(&self.cam, r.pos, r.radius, 14, r.cry_color, inten, false);
        }
    }

    fn render_particles(&self, fb: &mut Framebuffer) {
        let p_sz = (fb.scale().round() as i32).clamp(1, 3);
        for p in &self.particles {
            if let Some((sx, sy, _)) = self.cam.project_to(p.pos, fb.width, fb.height) {
                let ratio = p.life as f32 / p.max_life.max(1) as f32;
                let col = cry_to_xrgb(p.cry_color, (ratio * 255.0) as u8);
                let px = sx.round() as i32;
                let py = sy.round() as i32;
                let sz = if ratio > 0.45 { p_sz + 1 } else { p_sz };
                for dy in 0..sz {
                    for dx in 0..sz {
                        fb.put_pixel_add(px + dx, py + dy, col);
                    }
                }
            }
        }
    }

    fn render_hud(&self, fb: &mut Framebuffer, assets: &Assets) {
        let score_str = format!("{:07}", self.score);
        fb.draw_text(assets, &AFONT, 8, 4, &score_str);

        let lvl_str = if self.mode == GameMode::TempestDuel {
            format!("P1:{}  P2:{}", self.duel.p1_wins, self.duel.p2_wins)
        } else {
            format!("LVL {:02}", self.level)
        };
        fb.draw_text_centered(assets, &CFONT, 6, &lvl_str);

        let hi_str = format!("HI {:07}", self.high_score);
        fb.draw_text(
            assets,
            &CFONT,
            VIRTUAL_W as i32 - (hi_str.len() as i32 * CFONT.width as i32) - 8,
            6,
            &hi_str,
        );

        let lives_str = format!("LIVES {}", self.lives.max(0));
        fb.draw_text(assets, &CFONT, 8, 24, &lives_str);

        let mut status = String::new();
        if self.has_particle_laser {
            status.push_str("LASER ");
        }
        if self.has_jump {
            status.push_str("JUMP ");
        }
        if self.has_ai_droid {
            status.push_str("DROID ");
        }
        if self.szap_avail > 0 {
            status.push_str(&format!("ZAP:{} ", self.szap_avail));
        }
        if self.warp_tokens > 0 {
            status.push_str(&format!("WARP:{}/3 ", self.warp_tokens));
        }
        if self.rotary_enabled {
            status.push_str("[ROT] ");
        }
        if fb.is_hires() {
            status.push_str("[HI-RES]");
        } else {
            status.push_str("[240P]");
        }
        if !status.is_empty() {
            fb.draw_text(assets, &CFONT, 8, VIRTUAL_H as i32 - 12, &status);
        }

        if self.attract_mode && (self.tick / 25) % 2 == 0 {
            fb.draw_text_centered(assets, &AFONT, 182, "DEMO - PRESS ANY KEY");
        }

        for (i, b) in self.banners.iter().enumerate() {
            let y = 48 + (i as i32 * 22) + b.y_offset as i32;
            fb.draw_text_centered(assets, &AFONT, y, &b.text);
        }

        if self.paused {
            fb.fill_rect_alpha(92, 98, 200, 44, 0x00000000, 190);
            fb.draw_text_centered(assets, &AFONT, 111, "PAUSED");
        }
    }

    fn render_title_overlay(&self, fb: &mut Framebuffer, assets: &Assets) {
        fb.blit_cry_sheet(assets, 0, 2, 2, 286, 93, (VIRTUAL_W as i32 - 286) / 2, 8);
        fb.draw_text_centered(assets, &AFONT, 106, "2000");

        let mode_str = format!("MODE: {} (TAB)", self.mode.name());
        fb.draw_text_centered(assets, &CFONT, 134, &mode_str);

        let res_tag = if fb.is_hires() { "HI-RES" } else { "240P" };
        let view_tag = if self.solid_web { "SOLID" } else { "VECTOR" };
        let disp_str = format!("VIEW: {} (V)   RES: {} (H)", view_tag, res_tag);
        fb.draw_text_centered(assets, &CFONT, 148, &disp_str);

        let lvl_str = format!(
            "START LVL: {:02} ({})  KEY:{:02}",
            self.title_start_level,
            self.web.def.name.to_uppercase(),
            self.eeprom.max_unlocked_level
        );
        fb.draw_text_centered(assets, &CFONT, 162, &lvl_str);

        let ctrl_str = if self.rotary_enabled {
            "ROTARY ON (R)  F1:SCORES  F2:SPINNER"
        } else {
            "KEYBOARD (R:ROT) F1:SCORES F2:SPINNER"
        };
        fb.draw_text_centered(assets, &CFONT, 176, ctrl_str);

        if (self.tick / 20) % 2 == 0 {
            fb.draw_text_centered(assets, &AFONT, 196, "PRESS SPACE TO PLAY");
        }

        fb.draw_text_centered(
            assets,
            &CFONT,
            224,
            "ARROWS:MOVE SPACE:FIRE C:ZAP X:JUMP T:TUNE",
        );
    }

    fn render_game_over_overlay(&self, fb: &mut Framebuffer, assets: &Assets) {
        fb.fill_rect_alpha(44, 52, 296, 136, 0x00000000, 185);
        fb.draw_text_centered(assets, &AFONT, 70, "GAME OVER");
        let sc = format!("FINAL SCORE {:07}", self.score);
        fb.draw_text_centered(assets, &CFONT, 106, &sc);
        let hi = format!("HIGH SCORE  {:07}", self.high_score);
        fb.draw_text_centered(assets, &CFONT, 122, &hi);
        let lv = format!("REACHED LEVEL {:02}", self.level);
        fb.draw_text_centered(assets, &CFONT, 138, &lv);
        if (self.tick / 20) % 2 == 0 {
            fb.draw_text_centered(assets, &CFONT, 162, "PRESS ENTER FOR SCORES");
        }
    }

    fn render_enter_initials_overlay(&self, fb: &mut Framebuffer, assets: &Assets) {
        fb.fill_rect_alpha(32, 36, 320, 168, 0x00000000, 205);
        fb.draw_text_centered(assets, &AFONT, 46, "NEW HIGH SCORE!");
        let sc = format!("SCORE {:07}   LEVEL {:02}", self.score, self.level);
        fb.draw_text_centered(assets, &CFONT, 74, &sc);

        let ini: String = self.initials_buf.iter().collect();
        fb.draw_text_centered(assets, &AFONT, 104, &ini);

        // Cursor underline under active letter
        let mut marker = [' ', ' ', ' '];
        marker[self.initials_cursor] = '^';
        let mstr: String = marker.iter().collect();
        fb.draw_text_centered(assets, &AFONT, 124, &mstr);

        fb.draw_text_centered(assets, &CFONT, 158, "TYPE LETTERS OR UP/DOWN");
        fb.draw_text_centered(assets, &CFONT, 174, "PRESS ENTER TO SAVE");
    }

    fn render_high_scores_overlay(&self, fb: &mut Framebuffer, assets: &Assets) {
        fb.fill_rect_alpha(32, 16, 320, 208, 0x00000000, 200);
        fb.draw_text_centered(assets, &AFONT, 22, "HIGH SCORES");

        for (i, entry) in self.eeprom.scores.iter().take(10).enumerate() {
            let mark = if self.last_rank_idx == Some(i) { ">" } else { " " };
            let line = format!(
                "{}{:02}. {}  {:07}  LVL {:02}",
                mark,
                i + 1,
                entry.initials_str(),
                entry.score,
                entry.level
            );
            fb.draw_text_centered(assets, &CFONT, 50 + (i as i32 * 14), &line);
        }

        if (self.tick / 20) % 2 == 0 {
            fb.draw_text_centered(assets, &CFONT, 202, "PRESS ENTER OR SPACE FOR TITLE");
        }
    }

    fn render_rotary_setup_overlay(&self, fb: &mut Framebuffer, assets: &Assets) {
        fb.fill_rect_alpha(8, 4, 368, 96, 0x00000000, 195);
        fb.draw_text_centered(assets, &AFONT, 6, "ROTARY CALIBRATION");

        let mode_s = format!(
            "MODE: {} (R)  AXIS: {} (A)",
            self.spinner_mode.label(),
            self.spinner_axis.label()
        );
        fb.draw_text_centered(assets, &CFONT, 28, &mode_s);

        let sens_s = format!(
            "SENS:{:.4}(L/R) INV:{}(I) SNAP:{}(S)",
            self.cal_sensitivity,
            if self.cal_invert { "Y" } else { "N" },
            if self.rotary_lane_snap { "Y" } else { "N" }
        );
        fb.draw_text_centered(assets, &CFONT, 41, &sens_s);

        let ppr = if self.cal_sensitivity > 1e-5 {
            (16.0 / self.cal_sensitivity).round() as i32
        } else {
            0
        };
        let pulse_s = format!(
            "DX:{:+.0} DY:{:+.0}  CPR:{} (C/B1:1-TURN)",
            self.cal_total_dx, self.cal_total_dy, ppr
        );
        fb.draw_text_centered(assets, &CFONT, 54, &pulse_s);

        // Live FightBox R5 USB joystick status & Sanwa button monitor!
        let pad_label = if self.pad_connected {
            let short_name: String = self.pad_name.chars().take(24).collect();
            format!("PAD: {}", short_name.to_uppercase())
        } else {
            "PAD: NOT DETECTED (MOUSE/KEY OK)".to_string()
        };
        fb.draw_text_centered(assets, &CFONT, 68, &pad_label);

        let mut btns = String::from("BTNS:");
        for &b in &[0u8, 1, 2, 3, 8, 9] {
            if (self.pad_held_mask & (1u32 << b)) != 0 {
                btns.push_str(&format!(" [B{}]", b));
            } else {
                btns.push_str(&format!("  B{} ", b));
            }
        }
        fb.draw_text_centered(assets, &CFONT, 82, &btns);

        if self.cal_wizard_active {
            fb.fill_rect_alpha(20, 178, 344, 54, 0x00000000, 215);
            fb.draw_text_centered(assets, &CFONT, 186, "SPIN KNOB 1 FULL TURN CLOCKWISE");
            let prog = format!(
                "CAPTURED DX:{:+.0}  DY:{:+.0}",
                self.cal_wizard_dx, self.cal_wizard_dy
            );
            fb.draw_text_centered(assets, &CFONT, 200, &prog);
            fb.draw_text_centered(assets, &CFONT, 214, "THEN PRESS FIRE / B0 / ENTER");
        } else {
            fb.fill_rect_alpha(18, 212, 348, 22, 0x00000000, 185);
            fb.draw_text_centered(
                assets,
                &CFONT,
                219,
                "B0:FIRE B1:ZAP B2/3:JUMP B8:STRT B9:CAL",
            );
        }

        for (i, b) in self.banners.iter().enumerate() {
            let y = 104 + (i as i32 * 22) + b.y_offset as i32;
            fb.draw_text_centered(assets, &AFONT, y, &b.text);
        }
    }
}

fn cycle_initial_char(c: char, dir: i32) -> char {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 ";
    let cur = ALPHABET
        .iter()
        .position(|&b| b == c as u8)
        .unwrap_or(0) as i32;
    let next = (cur + dir).rem_euclid(ALPHABET.len() as i32) as usize;
    ALPHABET[next] as char
}

fn enemy_points(kind: EnemyKind) -> u32 {
    match kind {
        EnemyKind::Flipper => 150,
        EnemyKind::BlueFlipper => 200,
        EnemyKind::SuperFlipper1 => 350,
        EnemyKind::SuperFlipper2 => 500,
        EnemyKind::FlipperTanker => 100,
        EnemyKind::FuseTanker => 150,
        EnemyKind::PulsarTanker => 200,
        EnemyKind::Spiker => 50,
        EnemyKind::Fuseball => 500,
        EnemyKind::Pulsar => 200,
        EnemyKind::Mirror => 1000,
        EnemyKind::EnemyDroid => 600,
        EnemyKind::DemonHead => 750,
    }
}

fn enemy_explosion_color(kind: EnemyKind) -> u8 {
    match kind {
        EnemyKind::Flipper | EnemyKind::DemonHead | EnemyKind::EnemyDroid => 0xF0,
        EnemyKind::BlueFlipper | EnemyKind::SuperFlipper1 => 0x02,
        EnemyKind::SuperFlipper2 | EnemyKind::Fuseball => 0xFF,
        EnemyKind::FlipperTanker | EnemyKind::PulsarTanker => 0xA0,
        EnemyKind::FuseTanker | EnemyKind::Spiker => 0x0F,
        EnemyKind::Pulsar | EnemyKind::Mirror => 0x88,
    }
}

fn shortest_lane_diff_f(from: f32, to: f32, n: f32, connected: bool) -> f32 {
    let mut d = to - from;
    if connected {
        d = d.rem_euclid(n);
        if d > n * 0.5 {
            d -= n;
        }
    }
    d
}
