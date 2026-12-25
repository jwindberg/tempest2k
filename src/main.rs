//! Tempest 2000 (1994 Atari Jaguar) — native cross-platform Rust recreation.
//!
//! Native stack matching `loderunner` and `bdc` (`winit` + `softbuffer` + `cpal`):
//! - Dynamic Hi-Res sharp software renderer (up to 1920x1200) with Xiaolin Wu AA vector glow,
//!   arcade vector stroke HUD, fast scanline Gouraud 3D webs, Melt-O-Vision transitions, and
//!   instant `H` toggle back to authentic 1994 Jaguar 384x240
//! - All 7 original `.mod` soundtracks + 30 PCM SFX/voice clips over `cpal`
//! - All 37 webs, 100 T2K + 16 Traditional waves, 3 Bonus Rounds, Duel & Attract modes,
//!   persistent EEPROM High Scores, and interactive Rotary/Spinner calibration (`F2`)

mod assets;
mod audio;
mod bonus;
mod cry;
mod game;
mod gamepad;
mod generated_data;
mod highscores;
mod input;
mod modplayer;
mod vecfont;
mod video;
mod webs;

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::assets::Assets;
use crate::audio::{AudioEngine, MusicTrack};
use crate::bonus::BonusKind;
use crate::game::{Game, GameState};
use crate::gamepad::GamepadPoller;
use crate::highscores::EepromData;
use crate::input::InputState;
use crate::video::{Framebuffer, VIRTUAL_H, VIRTUAL_W};

/// Default window scale (3x = 1152x720 crisp high-res display).
const DEFAULT_SCALE: u32 = 3;
/// Cap Hi-Res software render size at crisp 720p HD (1152x720, 3x Jaguar) so maximized/HiDPI
/// windows stay under ~2-3 ms/frame with generous VSync headroom!
const MAX_HIRES_W: usize = 1152;
const MAX_HIRES_H: usize = 720;
/// Authentic 60 Hz Jaguar NTSC `Frame` cadence.
const FRAME_DURATION: Duration = Duration::from_nanos(16_666_667);

struct CliOpts {
    start_level: usize,
    classic_mode: bool,
    rotary_mode: bool,
    hi_res_override: Option<bool>,
    bonus_round: Option<usize>,
    perf: bool,
    screenshot: Option<String>,
    screenshot_title: Option<String>,
    screenshot_scores: Option<String>,
    screenshot_rotset: Option<String>,
}

impl CliOpts {
    fn parse() -> Self {
        let mut opts = Self {
            start_level: 1,
            classic_mode: false,
            rotary_mode: false,
            hi_res_override: None,
            bonus_round: None,
            perf: false,
            screenshot: None,
            screenshot_title: None,
            screenshot_scores: None,
            screenshot_rotset: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--level" => {
                    if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                        opts.start_level = v.clamp(1, 99);
                    }
                }
                "--classic" => opts.classic_mode = true,
                "--rotary" | "--spinner" => opts.rotary_mode = true,
                "--lores" => opts.hi_res_override = Some(false),
                "--hires" => opts.hi_res_override = Some(true),
                "--perf" => opts.perf = true,
                "--bonus" => {
                    if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                        opts.bonus_round = Some(v.clamp(1, 3));
                    }
                }
                "--screenshot" => opts.screenshot = args.next(),
                "--screenshot-title" => opts.screenshot_title = args.next(),
                "--screenshot-scores" => opts.screenshot_scores = args.next(),
                "--screenshot-rotset" => opts.screenshot_rotset = args.next(),
                "--help" | "-h" => {
                    println!("Tempest 2000 (Native Rust Recreation)");
                    println!("  --level N               Start at level 1..99 (default 1)");
                    println!("  --classic               Start in Classic Vector wireframe mode");
                    println!("  --rotary                Start with Rotary/Spinner control enabled");
                    println!("  --lores / --hires       Choose 384x240 Jaguar or native Hi-Res (H)");
                    println!("  --bonus 1|2|3           Launch directly into Bonus Round 1, 2, or 3");
                    println!("  --screenshot PATH       Render gameplay/bonus screenshot to PPM");
                    println!("  --screenshot-title P    Render title screen screenshot to PPM");
                    println!("  --screenshot-scores P   Render high-score table screenshot to PPM");
                    println!("  --screenshot-rotset P   Render rotary calibration screenshot to PPM");
                    std::process::exit(0);
                }
                _ => {}
            }
        }
        opts
    }
}

struct App {
    assets: Assets,
    audio: AudioEngine,
    fb: Framebuffer,
    hi_res: bool,
    game: Game,
    input: InputState,
    gamepad: GamepadPoller,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    last_surface_size: Option<(NonZeroU32, NonZeroU32)>,
    next_tick: Instant,
    perf_enabled: bool,
    last_frame_instant: Instant,
    last_update_ms: f32,
    cursor_grabbed: bool,
    manual_track_override: Option<MusicTrack>,
    last_desired_music: Option<MusicTrack>,
}

impl App {
    fn new(opts: &CliOpts) -> Self {
        let assets = Assets::load();
        let eeprom = EepromData::load();
        let hi_res = opts.hi_res_override.unwrap_or(eeprom.hi_res);
        let mut input = InputState::new();
        input.rotary_sensitivity = eeprom.rotary.sensitivity;
        input.rotary_axis = eeprom.rotary.axis;
        input.rotary_invert = eeprom.rotary.invert;
        input.rotary_lane_snap = eeprom.rotary.lane_snap;
        let gamepad = GamepadPoller::new();

        let mut game = Game::with_eeprom(opts.start_level, opts.classic_mode, opts.rotary_mode, eeprom);
        if let Some(b) = opts.bonus_round {
            game.start_bonus_round(BonusKind::from_index(b - 1));
        }

        let mut audio = AudioEngine::new(&assets.assets_dir);
        let initial_music = game.desired_music();
        audio.play_music(initial_music);

        let (init_w, init_h) = if hi_res {
            (VIRTUAL_W * DEFAULT_SCALE as usize, VIRTUAL_H * DEFAULT_SCALE as usize)
        } else {
            (VIRTUAL_W, VIRTUAL_H)
        };
        Self {
            assets,
            audio,
            fb: Framebuffer::new(init_w, init_h),
            hi_res,
            game,
            input,
            gamepad,
            window: None,
            surface: None,
            last_surface_size: None,
            next_tick: Instant::now(),
            perf_enabled: opts.perf,
            last_frame_instant: Instant::now(),
            last_update_ms: 0.0,
            cursor_grabbed: false,
            manual_track_override: None,
            last_desired_music: Some(initial_music),
        }
    }

    fn sync_fb_resolution(&mut self) {
        if !self.hi_res {
            self.fb.resize(VIRTUAL_W, VIRTUAL_H);
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let dst_w = size.width as usize;
        let dst_h = size.height as usize;
        let scale = (dst_w as f32 / VIRTUAL_W as f32).min(dst_h as f32 / VIRTUAL_H as f32);
        let target_w = ((VIRTUAL_W as f32 * scale).round() as usize).clamp(VIRTUAL_W, MAX_HIRES_W);
        let target_h = ((VIRTUAL_H as f32 * scale).round() as usize).clamp(VIRTUAL_H, MAX_HIRES_H);
        let clamped_scale =
            (target_w as f32 / VIRTUAL_W as f32).min(target_h as f32 / VIRTUAL_H as f32);
        let final_w = ((VIRTUAL_W as f32 * clamped_scale).round() as usize).max(VIRTUAL_W);
        let final_h = ((VIRTUAL_H as f32 * clamped_scale).round() as usize).max(VIRTUAL_H);
        self.fb.resize(final_w, final_h);
    }

    fn sync_cursor_grab(&mut self) {
        let want_grab = (self.game.state == GameState::RotarySetup)
            || (self.game.rotary_enabled
                && !self.game.paused
                && matches!(
                    self.game.state,
                    GameState::Playing
                        | GameState::WebZoomIn
                        | GameState::WebWarpOut
                        | GameState::ClawCaptured
                        | GameState::BonusRound
                ));
        if want_grab == self.cursor_grabbed {
            return;
        }
        if let Some(win) = &self.window {
            if want_grab {
                let grabbed = win
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| win.set_cursor_grab(CursorGrabMode::Confined))
                    .is_ok();
                if grabbed {
                    win.set_cursor_visible(false);
                    self.cursor_grabbed = true;
                }
            } else {
                let _ = win.set_cursor_grab(CursorGrabMode::None);
                win.set_cursor_visible(true);
                self.cursor_grabbed = false;
            }
        }
    }

    fn present(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = window.inner_size();
        let (Some(win_w), Some(win_h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if self.last_surface_size != Some((win_w, win_h)) {
            if surface.resize(win_w, win_h).is_err() {
                return;
            }
            self.last_surface_size = Some((win_w, win_h));
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };

        let dst_w = win_w.get() as usize;
        let dst_h = win_h.get() as usize;
        let src_w = self.fb.width;
        let src_h = self.fb.height;

        let scale_x = dst_w as f32 / src_w as f32;
        let scale_y = dst_h as f32 / src_h as f32;
        let scale = scale_x.min(scale_y);
        let draw_w = ((src_w as f32 * scale).round() as usize).clamp(1, dst_w);
        let draw_h = ((src_h as f32 * scale).round() as usize).clamp(1, dst_h);
        let off_x = (dst_w - draw_w) / 2;
        let off_y = (dst_h - draw_h) / 2;

        if draw_w == src_w && draw_h == src_h {
            if off_x > 0 || off_y > 0 {
                buf.fill(0x00000000);
            }
            for dy in 0..draw_h {
                let src_row = dy * src_w;
                let dst_row = (off_y + dy) * dst_w + off_x;
                buf[dst_row..dst_row + draw_w]
                    .copy_from_slice(&self.fb.pixels[src_row..src_row + src_w]);
            }
        } else {
            buf.fill(0x00000000);
            for dy in 0..draw_h {
                let sy = (dy * src_h) / draw_h;
                let src_row = sy * src_w;
                let dst_row = (off_y + dy) * dst_w + off_x;
                for dx in 0..draw_w {
                    let sx = (dx * src_w) / draw_w;
                    buf[dst_row + dx] = self.fb.pixels[src_row + sx];
                }
            }
        }
        let _ = buf.present();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Tempest 2000")
            .with_inner_size(LogicalSize::new(
                VIRTUAL_W as u32 * DEFAULT_SCALE,
                VIRTUAL_H as u32 * DEFAULT_SCALE,
            ));
        let window = Rc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        );
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface =
            softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
        self.window = Some(window);
        self.surface = Some(surface);
        self.last_surface_size = None;
        self.sync_fb_resolution();
        self.next_tick = Instant::now();
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            if self.game.rotary_enabled || self.game.state == GameState::RotarySetup {
                self.input.handle_rotary_motion(dx, dy);
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key,
                        state,
                        repeat,
                        ..
                    },
                ..
            } => {
                if state == ElementState::Pressed
                    && !repeat
                    && matches!(physical_key, PhysicalKey::Code(KeyCode::Escape))
                {
                    if self.game.state == GameState::RotarySetup {
                        self.game.save_rotary_and_exit();
                        self.sync_cursor_grab();
                    } else if self.cursor_grabbed {
                        self.game.rotary_enabled = false;
                        self.sync_cursor_grab();
                    } else if self.game.state == GameState::Title {
                        event_loop.exit();
                    } else {
                        self.game.attract_mode = false;
                        self.game.state = GameState::Title;
                    }
                    return;
                }
                self.input.handle_key(physical_key, state, repeat);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.input.handle_mouse_button(button, state);
            }
            WindowEvent::Resized(_) => {
                self.last_surface_size = None;
                self.sync_fb_resolution();
            }
            WindowEvent::RedrawRequested => {
                let t0 = Instant::now();
                let gap_ms = t0.duration_since(self.last_frame_instant).as_secs_f32() * 1000.0;
                self.last_frame_instant = t0;
                self.game.render(&mut self.fb, &self.assets);
                let t1 = Instant::now();
                self.present();
                let t2 = Instant::now();
                if self.perf_enabled {
                    let render_ms = t1.duration_since(t0).as_secs_f32() * 1000.0;
                    let present_ms = t2.duration_since(t1).as_secs_f32() * 1000.0;
                    if gap_ms > 22.0 || render_ms > 8.0 || self.last_update_ms > 4.0 {
                        eprintln!(
                            "[PERF] gap={:5.1}ms  upd={:4.2}ms  ren={:5.2}ms  pres={:5.2}ms  fb={}x{}  state={:?}",
                            gap_ms,
                            self.last_update_ms,
                            render_ms,
                            present_ms,
                            self.fb.width,
                            self.fb.height,
                            self.game.state
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_tick {
            let upd_t0 = Instant::now();
            // Poll FightBox R5 / USB gamepad buttons & axes every 60 Hz frame
            let pad_events = self.gamepad.poll();
            let pad_axes = self.gamepad.axes();
            let in_gameplay = matches!(
                self.game.state,
                GameState::Playing
                    | GameState::WebZoomIn
                    | GameState::WebWarpOut
                    | GameState::ClawCaptured
                    | GameState::BonusRound
            );
            self.input.handle_gamepad_axes(pad_axes);
            self.input
                .handle_gamepad_events(&pad_events, self.gamepad.held_mask(), in_gameplay);
            self.game.set_gamepad_status(
                self.gamepad.is_connected(),
                self.gamepad.device_name(),
                self.gamepad.held_mask(),
            );

            if self.input.take_pause_pressed()
                && matches!(
                    self.game.state,
                    GameState::Playing | GameState::BonusRound | GameState::ClawCaptured
                )
            {
                self.game.paused = !self.game.paused;
            }
            if self.input.take_mute_pressed() {
                let muted = self.audio.toggle_mute();
                self.game.push_banner(
                    if muted {
                        "AUDIO MUTED".into()
                    } else {
                        "AUDIO ON".into()
                    },
                    70,
                );
            }
            if self.input.take_music_toggle_pressed() {
                let on = self.audio.toggle_music();
                self.game.push_banner(
                    if on {
                        "MUSIC ON".into()
                    } else {
                        "MUSIC OFF".into()
                    },
                    70,
                );
            }
            if self.input.take_next_track_pressed() {
                let track = self.audio.next_track();
                self.manual_track_override = Some(track);
                self.game
                    .push_banner(format!("TRACK: {}", track.display_name()), 90);
            }
            if self.input.take_hires_toggle_pressed() {
                self.hi_res = !self.hi_res;
                self.game.eeprom.hi_res = self.hi_res;
                self.game.eeprom_dirty = true;
                self.sync_fb_resolution();
                self.game.push_banner(
                    if self.hi_res {
                        "HI-RES SHARP MODE".into()
                    } else {
                        "CLASSIC 240P MODE".into()
                    },
                    75,
                );
            }

            // Keep live rotary sensitivity & axis synced between `[`/`]` hotkeys & `rotset` screen
            if self.game.state == GameState::RotarySetup {
                self.input.rotary_sensitivity = self.game.cal_sensitivity;
                self.input.rotary_axis = self.game.spinner_axis;
                self.input.rotary_invert = self.game.cal_invert;
                self.input.rotary_lane_snap = self.game.rotary_lane_snap;
            } else {
                self.game.cal_sensitivity = self.input.rotary_sensitivity;
                self.game.cal_invert = self.input.rotary_invert;
            }

            let frame_in = self.input.sample_frame();
            self.game.update(frame_in);

            // Sync rotary settings back to input after `RotarySetup` updates
            if self.game.state == GameState::RotarySetup {
                self.input.rotary_sensitivity = self.game.cal_sensitivity;
                self.input.rotary_axis = self.game.spinner_axis;
                self.input.rotary_invert = self.game.cal_invert;
                self.input.rotary_lane_snap = self.game.rotary_lane_snap;
            }

            // Persist EEPROM asynchronously on a background thread so disk I/O NEVER stalls a frame!
            if self.game.eeprom_dirty {
                self.game.eeprom_dirty = false;
                let snapshot = self.game.eeprom.clone();
                std::thread::spawn(move || snapshot.save());
            }

            // Sync music track on state/level transitions
            let desired = self.game.desired_music();
            if self.last_desired_music != Some(desired) {
                self.last_desired_music = Some(desired);
                self.manual_track_override = None;
                self.audio.play_music(desired);
            } else if self.manual_track_override.is_none()
                && self.audio.current_track() != Some(desired)
            {
                self.audio.play_music(desired);
            }

            for ev in self.game.take_sound_events() {
                self.audio.play_event(ev);
            }

            self.sync_cursor_grab();
            self.last_update_ms = upd_t0.elapsed().as_secs_f32() * 1000.0;
            if let Some(win) = &self.window {
                win.request_redraw();
            }
            // Pace smoothly from `now` if slightly behind so we never beat against compositor VSync
            self.next_tick += FRAME_DURATION;
            if now > self.next_tick + FRAME_DURATION {
                self.next_tick = now + FRAME_DURATION;
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
    }
}

fn main() {
    let opts = CliOpts::parse();

    let hi_res = opts.hi_res_override.unwrap_or(true);
    let (shot_w, shot_h) = if hi_res {
        (VIRTUAL_W * DEFAULT_SCALE as usize, VIRTUAL_H * DEFAULT_SCALE as usize)
    } else {
        (VIRTUAL_W, VIRTUAL_H)
    };

    if let Some(path) = opts.screenshot_title {
        let assets = Assets::load();
        let mut fb = Framebuffer::new(shot_w, shot_h);
        let mut game = Game::new(opts.start_level, opts.classic_mode, opts.rotary_mode);
        for _ in 0..10 {
            game.update(Default::default());
        }
        game.render(&mut fb, &assets);
        fb.save_ppm(&path).expect("save title screenshot");
        println!("Saved title screenshot ({}x{}) to {}", shot_w, shot_h, path);
        return;
    }

    if let Some(path) = opts.screenshot_scores {
        let assets = Assets::load();
        let mut fb = Framebuffer::new(shot_w, shot_h);
        let mut game = Game::new(opts.start_level, opts.classic_mode, opts.rotary_mode);
        game.open_high_scores();
        for _ in 0..10 {
            game.update(Default::default());
        }
        game.render(&mut fb, &assets);
        fb.save_ppm(&path).expect("save scores screenshot");
        println!("Saved high scores screenshot ({}x{}) to {}", shot_w, shot_h, path);
        return;
    }

    if let Some(path) = opts.screenshot_rotset {
        let assets = Assets::load();
        let mut fb = Framebuffer::new(shot_w, shot_h);
        let mut pad = GamepadPoller::new();
        let _ = pad.poll();
        let mut game = Game::new(opts.start_level, opts.classic_mode, true);
        game.set_gamepad_status(pad.is_connected(), pad.device_name(), pad.held_mask());
        game.open_rotary_setup();
        game.update(game::FrameInput {
            raw_rotary_dx: 42.0,
            ..Default::default()
        });
        game.render(&mut fb, &assets);
        fb.save_ppm(&path).expect("save rotset screenshot");
        println!("Saved rotary calibration screenshot ({}x{}) to {}", shot_w, shot_h, path);
        return;
    }

    if let Some(path) = opts.screenshot {
        let assets = Assets::load();
        let mut fb = Framebuffer::new(shot_w, shot_h);
        let mut game = Game::new(opts.start_level, opts.classic_mode, opts.rotary_mode);
        if let Some(b) = opts.bonus_round {
            game.start_bonus_round(BonusKind::from_index(b - 1));
            game.melt_timer = 0;
            for _ in 0..40 {
                game.update(Default::default());
                game.render(&mut fb, &assets);
            }
        } else {
            game.start_immediately_at_level(opts.start_level);
            for step in 0..45 {
                let mut fi = game::FrameInput::default();
                if step % 9 == 0 {
                    fi.fire = true;
                }
                game.update(fi);
            }
            game.render(&mut fb, &assets);
        }
        fb.save_ppm(&path).expect("save gameplay screenshot");
        println!("Saved gameplay screenshot ({}x{}) to {}", shot_w, shot_h, path);
        return;
    }

    let event_loop = EventLoop::new().expect("create event loop");
    let mut app = App::new(&opts);
    event_loop.run_app(&mut app).expect("run app");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cry::cry_to_xrgb;
    use crate::generated_data::{RAW_WEBS, WAVES_T2K, WAVES_TRAD};
    use crate::webs::Web;

    #[test]
    fn cry_primary_colors_match_jaguar_lut() {
        let blue = cry_to_xrgb(0x00, 255);
        assert_eq!(blue >> 16, 0);
        assert_eq!((blue >> 8) & 0xFF, 0);
        assert!(blue & 0xFF >= 250);

        let red = cry_to_xrgb(0xF0, 255);
        assert!(red >> 16 >= 250);
        assert_eq!(red & 0xFF, 0);

        let green = cry_to_xrgb(0x0F, 255);
        assert!((green >> 8) & 0xFF >= 250);

        let yellow = cry_to_xrgb(0xFF, 255);
        assert!(yellow >> 16 >= 250);
        assert!((yellow >> 8) & 0xFF >= 250);
        assert_eq!(yellow & 0xFF, 0);
    }

    #[test]
    fn all_48_raw_webs_100_t2k_and_16_trad_waves_are_valid() {
        assert_eq!(RAW_WEBS.len(), 48);
        assert_eq!(WAVES_T2K.len(), 100);
        assert_eq!(WAVES_TRAD.len(), 16);
        for lvl in 1..=48 {
            let w = Web::for_level(lvl);
            assert!(w.num_lanes >= 7, "web {} has too few lanes", w.def.name);
            assert!(w.start_lane() < w.num_lanes);
            let (x, y, _) = w.sample_lane_center(w.start_lane() as f32);
            assert!(x.is_finite() && y.is_finite());
        }
    }

    #[test]
    fn rotary_input_wraps_closed_web_and_clamps_open_web() {
        // Level 1 is web5 (circle, CCW winding -> cw_sign() = -1.0, so +1.0 CW wraps 0.5 -> 15.5)
        let mut g_closed = Game::new(1, false, true);
        g_closed.start_immediately_at_level(1);
        g_closed.claw_lane_f = 0.5;
        g_closed.update(game::FrameInput {
            rotary_delta: 1.0,
            ..Default::default()
        });
        assert!(
            g_closed.claw_lane_f > 15.0,
            "closed CCW web should move clockwise and wrap past lane 0 to 15.5, got {}",
            g_closed.claw_lane_f
        );

        let mut g_open = Game::new(3, false, true);
        g_open.start_immediately_at_level(3);
        g_open.claw_lane_f = 0.2;
        g_open.update(game::FrameInput {
            rotary_delta: -5.0,
            ..Default::default()
        });
        assert!(
            g_open.claw_lane_f >= 0.0 && g_open.claw_lane_f < 0.01,
            "open web should clamp at lane 0, got {}",
            g_open.claw_lane_f
        );
    }

    #[test]
    fn superzapper_clears_enemies_and_scores() {
        let mut g = Game::new(1, false, false);
        g.start_immediately_at_level(1);
        assert_eq!(g.szap_avail, 2);
        let before_score = g.score;
        g.update(game::FrameInput {
            superzapper_pressed: true,
            ..Default::default()
        });
        assert_eq!(g.szap_avail, 1);
        assert!(g.score > before_score);
        assert!(!g.take_sound_events().is_empty());
    }

    #[test]
    fn all_7_mods_and_30_sfx_decode_and_synthesize_cleanly() {
        let assets = Assets::load();
        let bank = audio::AudioBank::load(&assets.assets_dir);
        assert_eq!(bank.sfx.len(), 30);
        for (i, smp) in bank.sfx.iter().enumerate() {
            assert!(!smp.data.is_empty(), "SFX {} ({}) missing PCM data", i, smp.name);
            assert!(smp.period >= 60, "SFX {} invalid period {}", i, smp.period);
        }

        for track in MusicTrack::ALL {
            let song = bank.mods[track as usize]
                .as_ref()
                .unwrap_or_else(|| panic!("Failed to load {}", track.filename()));
            assert!(!song.patterns.is_empty());
            let mut player = modplayer::ModPlayer::new(44100.0);
            player.set_song(Some(song.clone()));
            let mut peak = 0.0f32;
            for _ in 0..44100 {
                let (l, r) = player.next_stereo();
                assert!(l.is_finite() && r.is_finite(), "NaN/Inf in {}", track.filename());
                peak = peak.max(l.abs()).max(r.abs());
            }
            assert!(
                peak > 0.02,
                "MOD {} produced silent output (peak={})",
                track.filename(),
                peak
            );
        }
    }

    #[test]
    fn all_3_bonus_rounds_run_and_score() {
        for kind in [BonusKind::RingTunnel, BonusKind::Starplane, BonusKind::MeltWarp] {
            let mut g = Game::new(1, false, true);
            g.start_bonus_round(kind);
            assert_eq!(g.state, GameState::BonusRound);
            assert_eq!(g.desired_music(), MusicTrack::Reggadelia);
            for _ in 0..150 {
                g.update(Default::default());
            }
            assert!(g.tick >= 150);
        }
    }

    #[test]
    fn eeprom_json_round_trip_and_high_score_ranking() {
        let mut ee = EepromData::default();
        assert!(ee.qualifies_for_highscore(99_999));
        let rank = ee.insert_score(['J', 'A', 'G'], 99_999, 25);
        assert_eq!(rank, 0);
        ee.unlock_level(14);
        assert_eq!(ee.max_unlocked_level, 13); // odd key progression!
        ee.beastly_unlocked = true;
        ee.rotary.enabled = true;
        ee.rotary.sensitivity = 0.0185;
        ee.rotary.invert = true;

        let json = ee.to_json();
        let parsed = EepromData::from_json(&json).expect("parse eeprom json");
        assert_eq!(parsed.scores[0].initials_str(), "JAG");
        assert_eq!(parsed.scores[0].score, 99_999);
        assert_eq!(parsed.max_unlocked_level, 13);
        assert!(parsed.beastly_unlocked);
        assert!(parsed.rotary.enabled);
        assert!(parsed.rotary.invert);
        assert!((parsed.rotary.sensitivity - 0.0185).abs() < 1e-4);
    }

    #[test]
    fn rotary_calibration_counts_pulses_and_moves_claw() {
        let mut g = Game::new(1, false, true);
        g.open_rotary_setup();
        assert_eq!(g.state, GameState::RotarySetup);
        let before_lane = g.claw_lane_f;
        g.update(game::FrameInput {
            raw_rotary_dx: 100.0,
            ..Default::default()
        });
        assert!((g.cal_total_dx - 100.0).abs() < 1e-3);
        assert!((g.claw_lane_f - before_lane).abs() > 0.1);

        // One-turn auto-calibration wizard (e.g. 1200 CPR Omron optical encoder!)
        g.update(game::FrameInput {
            calibrate_pressed: true,
            ..Default::default()
        });
        assert!(g.cal_wizard_active);
        g.update(game::FrameInput {
            raw_rotary_dx: 1200.0,
            ..Default::default()
        });
        g.update(game::FrameInput {
            fire_pressed: true,
            ..Default::default()
        });
        assert!(!g.cal_wizard_active);
        assert!((g.cal_sensitivity - (16.0 / 1200.0)).abs() < 1e-4);
    }

    #[test]
    fn fightbox_r5_gamepad_buttons_trigger_t2k_actions() {
        use crate::gamepad::GamepadButtonEvent;

        let mut inp = InputState::new();
        inp.handle_gamepad_events(
            &[
                GamepadButtonEvent { button: 0, pressed: true },
                GamepadButtonEvent { button: 1, pressed: true },
                GamepadButtonEvent { button: 2, pressed: true },
                GamepadButtonEvent { button: 9, pressed: true },
            ],
            (1 << 0) | (1 << 1) | (1 << 2) | (1 << 9),
            true,
        );
        let fi = inp.sample_frame();
        assert!(fi.fire && fi.fire_pressed, "b0 should fire");
        assert!(fi.superzapper_pressed, "b1 should trigger superzapper");
        assert!(fi.jump_pressed, "b2 should trigger jump");
        assert!(fi.f2_pressed, "b9 should open rotary calibration");
        assert!(fi.pad_used);

        // Verify b3 also maps to Jump (both side buttons b2 & b3 = Jump)
        inp.handle_gamepad_events(&[GamepadButtonEvent { button: 3, pressed: true }], 1 << 3, true);
        let fi2 = inp.sample_frame();
        assert!(fi2.jump_pressed, "b3 should also trigger jump");
        assert!(!fi2.superzapper_pressed, "b3 should not duplicate superzapper");
    }

    #[test]
    fn usb_gamepad_axes_and_retro10btn_modern_layouts_work() {
        use crate::gamepad::{GamepadAxes, GamepadButtonEvent, PadLayout};

        // Retro 2-axis 10-button pad (SWITCH CO.,LTD. USB Gamepad 0079:0011):
        let mut inp = InputState::new();
        inp.handle_gamepad_axes(GamepadAxes {
            left: true,
            up: true,
            menu_left: true,
            layout: PadLayout::Retro10Btn,
            ..Default::default()
        });
        inp.handle_gamepad_events(
            &[
                GamepadButtonEvent { button: 2, pressed: true },
                GamepadButtonEvent { button: 1, pressed: true },
                GamepadButtonEvent { button: 0, pressed: true },
                GamepadButtonEvent { button: 9, pressed: true },
                GamepadButtonEvent { button: 8, pressed: true },
            ],
            (1 << 2) | (1 << 1) | (1 << 0) | (1 << 9) | (1 << 8),
            false,
        );
        let fi = inp.sample_frame();
        assert!(fi.left && fi.left_pressed && fi.up, "D-pad axes should steer and navigate");
        assert!(fi.fire && fi.fire_pressed, "Retro b2 (B) should fire");
        assert!(fi.jump_pressed, "Retro b1 (A) should jump");
        assert!(fi.superzapper_pressed, "Retro b0 (X) should trigger superzapper");
        assert!(fi.start_pressed, "Retro b9 (Start) should start game on Title");
        assert!(fi.tab_pressed, "Retro b8 (Select) should cycle mode on Title");
        assert!(!fi.pad_used, "Standard gamepad should not force FightBox rotary mode");

        // Modern dual-stick pad (Xbox/PlayStation/Switch Pro):
        let mut inp2 = InputState::new();
        inp2.handle_gamepad_axes(GamepadAxes {
            right: true,
            down: true,
            menu_right: true,
            layout: PadLayout::Modern,
            ..Default::default()
        });
        inp2.handle_gamepad_events(
            &[
                GamepadButtonEvent { button: 0, pressed: true },
                GamepadButtonEvent { button: 1, pressed: true },
                GamepadButtonEvent { button: 3, pressed: true },
                GamepadButtonEvent { button: 7, pressed: true },
            ],
            (1 << 0) | (1 << 1) | (1 << 3) | (1 << 7),
            true,
        );
        assert!(inp2.take_pause_pressed(), "Modern b7 (Start) should pause in gameplay");
        let fi2 = inp2.sample_frame();
        assert!(fi2.right && fi2.right_pressed && fi2.down);
        assert!(fi2.fire && fi2.fire_pressed, "Modern b0 (A) should fire");
        assert!(fi2.jump_pressed, "Modern b1 (B) should jump");
        assert!(fi2.superzapper_pressed, "Modern b3 (Y) should trigger superzapper");
        assert!(!fi2.pad_used, "Modern gamepad should not force FightBox rotary mode");
    }
}
