//! Keyboard, mouse, and FightBox R5 USB arcade spinner & Sanwa button input handler.
//!
//! Specifically supports the **FightBox R5 USB Arcade Spinner Controller** (Arduino Pro Micro
//! HID `2341:8037`: Omron E6B2-CWZ6C high-resolution optical encoder on USB mouse X-axis +
//! 10-button USB joystick for Sanwa OBSF-24/30 push buttons `b0, b1, b2, b3, b8, b9`), as well
//! as any standard USB spinner, mouse, or keyboard.

use winit::event::{ElementState, MouseButton};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::game::FrameInput;
use crate::gamepad::{GamepadAxes, GamepadButtonEvent, PadLayout};
use crate::highscores::SpinnerAxis;

pub struct InputState {
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    pad_left: bool,
    pad_right: bool,
    pad_up: bool,
    pad_down: bool,
    pad_layout: PadLayout,
    fire_key: bool,
    fire_mouse: bool,
    fire_pad: bool,
    jump_pressed: bool,
    superzapper_pressed: bool,
    start_pressed: bool,
    up_pressed: bool,
    down_pressed: bool,
    left_pressed: bool,
    right_pressed: bool,
    toggle_view_pressed: bool,
    toggle_rotary_pressed: bool,
    tab_pressed: bool,
    f1_pressed: bool,
    f2_pressed: bool,
    invert_pressed: bool,
    snap_pressed: bool,
    axis_pressed: bool,
    calibrate_pressed: bool,
    space_pressed: bool,
    pause_pressed: bool,
    mute_pressed: bool,
    music_toggle_pressed: bool,
    next_track_pressed: bool,
    hires_toggle_pressed: bool,
    any_input: bool,
    pad_used: bool,

    // Player 2 Duel controls (A/D move, W fire)
    p2_left: bool,
    p2_right: bool,
    p2_fire: bool,

    // Typed letter for 3-letter initial entry
    typed_char: Option<char>,

    /// Raw accumulated relative X/Y motion (in HID counts) since previous 60 Hz frame.
    raw_dx_accum: f32,
    raw_dy_accum: f32,
    /// Lanes moved per raw HID mouse/spinner count (`0.0005..=0.25` for 600–2400 CPR optical encoders).
    pub rotary_sensitivity: f32,
    pub rotary_axis: SpinnerAxis,
    pub rotary_invert: bool,
    pub rotary_lane_snap: bool,
}

impl InputState {
    pub fn new() -> Self {
        Self {
            left: false,
            right: false,
            up: false,
            down: false,
            pad_left: false,
            pad_right: false,
            pad_up: false,
            pad_down: false,
            pad_layout: PadLayout::ArcadeSpinner,
            fire_key: false,
            fire_mouse: false,
            fire_pad: false,
            jump_pressed: false,
            superzapper_pressed: false,
            start_pressed: false,
            up_pressed: false,
            down_pressed: false,
            left_pressed: false,
            right_pressed: false,
            toggle_view_pressed: false,
            toggle_rotary_pressed: false,
            tab_pressed: false,
            f1_pressed: false,
            f2_pressed: false,
            invert_pressed: false,
            snap_pressed: false,
            axis_pressed: false,
            calibrate_pressed: false,
            space_pressed: false,
            pause_pressed: false,
            mute_pressed: false,
            music_toggle_pressed: false,
            next_track_pressed: false,
            hires_toggle_pressed: false,
            any_input: false,
            pad_used: false,
            p2_left: false,
            p2_right: false,
            p2_fire: false,
            typed_char: None,
            raw_dx_accum: 0.0,
            raw_dy_accum: 0.0,
            rotary_sensitivity: 0.025,
            rotary_axis: SpinnerAxis::X,
            rotary_invert: false,
            rotary_lane_snap: false,
        }
    }

    pub fn handle_key(&mut self, key: PhysicalKey, state: ElementState, repeat: bool) {
        let PhysicalKey::Code(code) = key else {
            return;
        };
        let down = state == ElementState::Pressed;
        let fresh = down && !repeat;
        if fresh {
            self.any_input = true;
            if let Some(ch) = keycode_to_alpha(code) {
                self.typed_char = Some(ch);
            }
        }

        match code {
            KeyCode::ArrowLeft => {
                self.left = down;
                if fresh {
                    self.left_pressed = true;
                }
            }
            KeyCode::ArrowRight => {
                self.right = down;
                if fresh {
                    self.right_pressed = true;
                }
            }
            KeyCode::ArrowUp => {
                self.up = down;
                if fresh {
                    self.up_pressed = true;
                    self.jump_pressed = true;
                }
            }
            KeyCode::ArrowDown => {
                self.down = down;
                if fresh {
                    self.down_pressed = true;
                }
            }
            KeyCode::KeyA => {
                self.left = down;
                self.p2_left = down;
                if fresh {
                    self.left_pressed = true;
                    self.axis_pressed = true;
                }
            }
            KeyCode::KeyD => {
                self.right = down;
                self.p2_right = down;
                if fresh {
                    self.right_pressed = true;
                }
            }
            KeyCode::KeyW => {
                self.up = down;
                self.p2_fire = down;
                if fresh {
                    self.up_pressed = true;
                    self.jump_pressed = true;
                }
            }
            KeyCode::KeyS => {
                self.down = down;
                if fresh {
                    self.down_pressed = true;
                    self.snap_pressed = true;
                }
            }
            KeyCode::Space => {
                self.fire_key = down;
                if fresh {
                    self.space_pressed = true;
                }
            }
            KeyCode::KeyZ => {
                self.fire_key = down;
                if fresh {
                    self.space_pressed = true;
                }
            }
            KeyCode::KeyX => {
                if fresh {
                    self.jump_pressed = true;
                }
            }
            KeyCode::KeyC => {
                if fresh {
                    self.superzapper_pressed = true;
                    self.calibrate_pressed = true;
                }
            }
            KeyCode::ShiftLeft | KeyCode::ShiftRight => {
                if fresh {
                    self.superzapper_pressed = true;
                }
            }
            KeyCode::Enter => {
                if fresh {
                    self.start_pressed = true;
                }
            }
            KeyCode::Tab => {
                if fresh {
                    self.tab_pressed = true;
                }
            }
            KeyCode::F1 => {
                if fresh {
                    self.f1_pressed = true;
                }
            }
            KeyCode::F2 => {
                if fresh {
                    self.f2_pressed = true;
                }
            }
            KeyCode::KeyI => {
                if fresh {
                    self.invert_pressed = true;
                }
            }
            KeyCode::KeyV => {
                if fresh {
                    self.toggle_view_pressed = true;
                }
            }
            KeyCode::KeyR => {
                if fresh {
                    self.toggle_rotary_pressed = true;
                }
            }
            KeyCode::KeyP => {
                if fresh {
                    self.pause_pressed = true;
                }
            }
            KeyCode::KeyM => {
                if fresh {
                    self.mute_pressed = true;
                }
            }
            KeyCode::KeyN => {
                if fresh {
                    self.music_toggle_pressed = true;
                }
            }
            KeyCode::KeyT => {
                if fresh {
                    self.next_track_pressed = true;
                }
            }
            KeyCode::KeyH => {
                if fresh {
                    self.hires_toggle_pressed = true;
                }
            }
            KeyCode::BracketLeft => {
                if fresh {
                    self.rotary_sensitivity = (self.rotary_sensitivity * 0.8).clamp(0.0005, 0.25);
                }
            }
            KeyCode::BracketRight => {
                if fresh {
                    self.rotary_sensitivity = (self.rotary_sensitivity * 1.25).clamp(0.0005, 0.25);
                }
            }
            _ => {}
        }
    }

    pub fn handle_mouse_button(&mut self, button: MouseButton, state: ElementState) {
        let down = state == ElementState::Pressed;
        if down {
            self.any_input = true;
        }
        match button {
            MouseButton::Left => {
                self.fire_mouse = down;
                if down {
                    self.space_pressed = true;
                }
            }
            MouseButton::Right => {
                if down {
                    self.jump_pressed = true;
                }
            }
            MouseButton::Middle => {
                if down {
                    self.superzapper_pressed = true;
                }
            }
            _ => {}
        }
    }

    /// Process USB gamepad D-pad / analog stick axes and update detected controller layout.
    pub fn handle_gamepad_axes(&mut self, axes: GamepadAxes) {
        self.pad_layout = axes.layout;
        self.pad_left = axes.left;
        self.pad_right = axes.right;
        self.pad_up = axes.up;
        self.pad_down = axes.down;
        if axes.menu_left {
            self.left_pressed = true;
            self.any_input = true;
        }
        if axes.menu_right {
            self.right_pressed = true;
            self.any_input = true;
        }
        if axes.menu_up {
            self.up_pressed = true;
            self.any_input = true;
        }
        if axes.menu_down {
            self.down_pressed = true;
            self.any_input = true;
        }
    }

    /// Process USB joystick / gamepad / FightBox R5 Sanwa push button events.
    pub fn handle_gamepad_events(
        &mut self,
        events: &[GamepadButtonEvent],
        held_mask: u32,
        in_gameplay: bool,
    ) {
        for &ev in events {
            if ev.pressed {
                self.any_input = true;
                if self.pad_layout == PadLayout::ArcadeSpinner {
                    self.pad_used = true;
                }
            }
            match self.pad_layout {
                PadLayout::ArcadeSpinner => {
                    // Default FightBox R5 layout for Tempest 2000:
                    // - b0:      Fire (and Confirm / Calibration trigger in menus)
                    // - b1:      Superzapper (and 1-turn calibration trigger in F2)
                    // - b2 / b3: Jump
                    // - b4 / b8: Start game (Title/Scores) or Pause (in gameplay)
                    // - b9:      Open/Close Rotary Calibration (F2)
                    match ev.button {
                        0 => {
                            if ev.pressed {
                                self.space_pressed = true;
                            }
                        }
                        1 => {
                            if ev.pressed {
                                self.superzapper_pressed = true;
                                self.calibrate_pressed = true;
                            }
                        }
                        2 | 3 => {
                            if ev.pressed {
                                self.jump_pressed = true;
                            }
                        }
                        4 | 8 => {
                            if ev.pressed {
                                if in_gameplay {
                                    self.pause_pressed = true;
                                } else {
                                    self.start_pressed = true;
                                }
                            }
                        }
                        9 => {
                            if ev.pressed {
                                self.f2_pressed = true;
                            }
                        }
                        _ => {}
                    }
                }
                PadLayout::Retro10Btn => {
                    // Retro-Bit Sega / SNES / SWITCH CO.,LTD. 10-button USB pad (0079:0011):
                    // - b2 (B) / b3 (Y): Fire (held + pressed)
                    // - b1 (A) / b5 (R): Jump
                    // - b0 (X) / b4 (L): Superzapper (and 1-turn calibration trigger in F2)
                    // - b9 (Start):      Start game (Title/Scores) or Pause (in gameplay)
                    // - b8 (Select):     Cycle game mode (Tab) on Title
                    match ev.button {
                        2 | 3 => {
                            if ev.pressed {
                                self.space_pressed = true;
                            }
                        }
                        1 | 5 => {
                            if ev.pressed {
                                self.jump_pressed = true;
                            }
                        }
                        0 | 4 => {
                            if ev.pressed {
                                self.superzapper_pressed = true;
                                self.calibrate_pressed = true;
                            }
                        }
                        9 => {
                            if ev.pressed {
                                if in_gameplay {
                                    self.pause_pressed = true;
                                } else {
                                    self.start_pressed = true;
                                }
                            }
                        }
                        8 => {
                            if ev.pressed && !in_gameplay {
                                self.tab_pressed = true;
                            }
                        }
                        _ => {}
                    }
                }
                PadLayout::Modern => {
                    // Standard Xbox / PlayStation / Switch Pro USB gamepad:
                    // - b0 (A/Cross) / b2 (X/Square): Fire (held + pressed)
                    // - b1 (B/Circle) / b5 (RB):      Jump
                    // - b3 (Y/Triangle) / b4 (LB):    Superzapper (and calibration trigger in F2)
                    // - b7 / b9 (Start/Menu):         Start game (Title/Scores) or Pause (in gameplay)
                    // - b6 / b8 (Back/Select):        Cycle game mode (Tab) on Title
                    match ev.button {
                        0 | 2 => {
                            if ev.pressed {
                                self.space_pressed = true;
                            }
                        }
                        1 | 5 => {
                            if ev.pressed {
                                self.jump_pressed = true;
                            }
                        }
                        3 | 4 => {
                            if ev.pressed {
                                self.superzapper_pressed = true;
                                self.calibrate_pressed = true;
                            }
                        }
                        7 | 9 => {
                            if ev.pressed {
                                if in_gameplay {
                                    self.pause_pressed = true;
                                } else {
                                    self.start_pressed = true;
                                }
                            }
                        }
                        6 | 8 => {
                            if ev.pressed && !in_gameplay {
                                self.tab_pressed = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        // Continuous held-fire for primary Fire button(s) of the active controller layout
        self.fire_pad = match self.pad_layout {
            PadLayout::ArcadeSpinner => (held_mask & (1 << 0)) != 0,
            PadLayout::Retro10Btn => (held_mask & ((1 << 2) | (1 << 3))) != 0,
            PadLayout::Modern => (held_mask & ((1 << 0) | (1 << 2))) != 0,
        };
    }

    /// Feed raw HID relative X/Y motion `(dx, dy)` from `DeviceEvent::MouseMotion`.
    pub fn handle_rotary_motion(&mut self, dx: f64, dy: f64) {
        self.raw_dx_accum += dx as f32;
        self.raw_dy_accum += dy as f32;
    }

    pub fn take_pause_pressed(&mut self) -> bool {
        std::mem::take(&mut self.pause_pressed)
    }

    pub fn take_mute_pressed(&mut self) -> bool {
        std::mem::take(&mut self.mute_pressed)
    }

    pub fn take_music_toggle_pressed(&mut self) -> bool {
        std::mem::take(&mut self.music_toggle_pressed)
    }

    pub fn take_next_track_pressed(&mut self) -> bool {
        std::mem::take(&mut self.next_track_pressed)
    }

    pub fn take_hires_toggle_pressed(&mut self) -> bool {
        std::mem::take(&mut self.hires_toggle_pressed)
    }

    /// Snapshot and clear per-frame edge-triggered inputs & accumulated rotary delta.
    pub fn sample_frame(&mut self) -> FrameInput {
        let raw_dx = std::mem::take(&mut self.raw_dx_accum);
        let raw_dy = std::mem::take(&mut self.raw_dy_accum);
        let raw_axis = match self.rotary_axis {
            SpinnerAxis::X => raw_dx,
            SpinnerAxis::Y => raw_dy,
            SpinnerAxis::Auto => {
                if raw_dx.abs() >= raw_dy.abs() {
                    raw_dx
                } else {
                    raw_dy
                }
            }
        };
        let sign = if self.rotary_invert { -1.0 } else { 1.0 };
        let rotary_delta = raw_axis * self.rotary_sensitivity * sign;

        FrameInput {
            left: self.left || self.pad_left,
            right: self.right || self.pad_right,
            up: self.up || self.pad_up,
            down: self.down || self.pad_down,
            fire: self.fire_key || self.fire_mouse || self.fire_pad,
            fire_pressed: std::mem::take(&mut self.space_pressed),
            superzapper_pressed: std::mem::take(&mut self.superzapper_pressed),
            jump_pressed: std::mem::take(&mut self.jump_pressed),
            start_pressed: std::mem::take(&mut self.start_pressed),
            up_pressed: std::mem::take(&mut self.up_pressed),
            down_pressed: std::mem::take(&mut self.down_pressed),
            left_pressed: std::mem::take(&mut self.left_pressed),
            right_pressed: std::mem::take(&mut self.right_pressed),
            toggle_view_pressed: std::mem::take(&mut self.toggle_view_pressed),
            toggle_rotary_pressed: std::mem::take(&mut self.toggle_rotary_pressed),
            tab_pressed: std::mem::take(&mut self.tab_pressed),
            f1_pressed: std::mem::take(&mut self.f1_pressed),
            f2_pressed: std::mem::take(&mut self.f2_pressed),
            invert_pressed: std::mem::take(&mut self.invert_pressed),
            snap_pressed: std::mem::take(&mut self.snap_pressed),
            axis_pressed: std::mem::take(&mut self.axis_pressed),
            calibrate_pressed: std::mem::take(&mut self.calibrate_pressed),
            any_input: std::mem::take(&mut self.any_input),
            pad_used: std::mem::take(&mut self.pad_used),
            p2_left: self.p2_left,
            p2_right: self.p2_right,
            p2_fire: self.p2_fire,
            typed_char: self.typed_char.take(),
            raw_rotary_dx: raw_dx,
            raw_rotary_dy: raw_dy,
            rotary_delta,
        }
    }
}

fn keycode_to_alpha(code: KeyCode) -> Option<char> {
    Some(match code {
        KeyCode::KeyA => 'A',
        KeyCode::KeyB => 'B',
        KeyCode::KeyC => 'C',
        KeyCode::KeyD => 'D',
        KeyCode::KeyE => 'E',
        KeyCode::KeyF => 'F',
        KeyCode::KeyG => 'G',
        KeyCode::KeyH => 'H',
        KeyCode::KeyI => 'I',
        KeyCode::KeyJ => 'J',
        KeyCode::KeyK => 'K',
        KeyCode::KeyL => 'L',
        KeyCode::KeyM => 'M',
        KeyCode::KeyN => 'N',
        KeyCode::KeyO => 'O',
        KeyCode::KeyP => 'P',
        KeyCode::KeyQ => 'Q',
        KeyCode::KeyR => 'R',
        KeyCode::KeyS => 'S',
        KeyCode::KeyT => 'T',
        KeyCode::KeyU => 'U',
        KeyCode::KeyV => 'V',
        KeyCode::KeyW => 'W',
        KeyCode::KeyX => 'X',
        KeyCode::KeyY => 'Y',
        KeyCode::KeyZ => 'Z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        _ => return None,
    })
}
