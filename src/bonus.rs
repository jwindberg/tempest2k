//! All 3 authentic Tempest 2000 Bonus Rounds (triggered by collecting 3 Warp Tokens,
//! playing `tune3.mod` Reggaedelia):
//! 1. **Ring Tunnel** (`ox.gas`): fly through glowing 3D hoops along a curving space tunnel.
//! 2. **Starplane** (`donky.gas` + `beasty6.cry`): swoop over a scrolling 3D psychedelic starplane
//!    through floating bonus gates.
//! 3. **Melt-O-Vision Warp**: high-speed Melt-O-Vision color-trail tunnel with concentric warp gates.
//!
//! Supports both keyboard steering and native rotary/spinner horizontal control (`m7run`/`iii`).

use std::f32::consts::TAU;

use crate::assets::Assets;
use crate::audio::SoundEvent;
use crate::cry::cry_to_xrgb;
use crate::generated_data::{AFONT, CFONT};
use crate::video::{Camera, Framebuffer, VIRTUAL_H, VIRTUAL_W, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BonusKind {
    RingTunnel = 0,
    Starplane = 1,
    MeltWarp = 2,
}

impl BonusKind {
    pub fn from_index(i: usize) -> Self {
        match i % 3 {
            0 => BonusKind::RingTunnel,
            1 => BonusKind::Starplane,
            _ => BonusKind::MeltWarp,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            BonusKind::RingTunnel => "BONUS 1: RING TUNNEL",
            BonusKind::Starplane => "BONUS 2: STARPLANE",
            BonusKind::MeltWarp => "BONUS 3: MELT-O-VISION WARP",
        }
    }
}

#[derive(Clone, Debug)]
struct BonusGate {
    x: f32,
    y: f32,
    z: f32,
    radius: f32,
    cry_color: u8,
    passed: bool,
    missed: bool,
}

#[derive(Clone, Debug)]
pub struct BonusRound {
    pub kind: BonusKind,
    pub tick: u32,
    pub duration_ticks: u32,
    pub ship_x: f32,
    pub ship_y: f32,
    pub vx: f32,
    pub vy: f32,
    pub roll: f32,
    pub gates_hit: u32,
    pub gates_total: u32,
    pub bonus_score: u32,
    pub combo: u32,
    gates: Vec<BonusGate>,
    scroll: f32,
}

pub struct BonusUpdateOutcome {
    pub finished: bool,
    pub score_delta: u32,
    pub sounds: Vec<SoundEvent>,
    pub banner: Option<String>,
}

impl BonusRound {
    pub fn new(kind: BonusKind) -> Self {
        let mut gates = Vec::with_capacity(28);
        let total = 24u32;
        let palette = [0xFF, 0x0F, 0xA0, 0x02, 0xF8, 0xF0, 0x88];

        for i in 0..total {
            let fi = i as f32;
            let (gx, gy, radius) = match kind {
                BonusKind::RingTunnel => {
                    let x = (fi * 0.55).sin() * 28.0;
                    let y = (fi * 0.42).cos() * 18.0;
                    (x, y, 16.5)
                }
                BonusKind::Starplane => {
                    let x = (fi * 0.65).sin() * 34.0;
                    let y = -4.0 + (fi * 0.35).cos() * 12.0;
                    (x, y, 15.0)
                }
                BonusKind::MeltWarp => {
                    let a = fi * 0.6;
                    let x = a.cos() * 26.0;
                    let y = a.sin() * 16.0;
                    (x, y, 15.5)
                }
            };
            gates.push(BonusGate {
                x: gx,
                y: gy,
                z: 95.0 + fi * 38.0,
                radius,
                cry_color: palette[(i as usize) % palette.len()],
                passed: false,
                missed: false,
            });
        }

        Self {
            kind,
            tick: 0,
            duration_ticks: 680,
            ship_x: 0.0,
            ship_y: 0.0,
            vx: 0.0,
            vy: 0.0,
            roll: 0.0,
            gates_hit: 0,
            gates_total: total,
            bonus_score: 0,
            combo: 0,
            gates,
            scroll: 0.0,
        }
    }

    /// Advance 1 frame (60 Hz) using keyboard & optional rotary/spinner delta (`m7run`/`iii`).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        left: bool,
        right: bool,
        up: bool,
        down: bool,
        rotary_enabled: bool,
        rotary_delta: f32,
    ) -> BonusUpdateOutcome {
        self.tick += 1;
        let mut sounds = Vec::new();
        let mut score_delta = 0u32;
        let mut banner = None;

        // Horizontal steering: rotary spinner gives silky direct control + subtle inertia (`iii`)
        if rotary_enabled && rotary_delta.abs() > 1e-5 {
            self.vx = (self.vx * 0.4 + rotary_delta * 14.0).clamp(-3.4, 3.4);
        } else {
            let accel = 0.28;
            if left && !right {
                self.vx = (self.vx - accel).max(-2.6);
            } else if right && !left {
                self.vx = (self.vx + accel).min(2.6);
            } else {
                self.vx *= 0.86;
            }
        }

        // Vertical steering (auto-centers gently if player only uses spinner + buttons)
        if up && !down {
            self.vy = (self.vy - 0.24).max(-2.1);
        } else if down && !up {
            self.vy = (self.vy + 0.24).min(2.1);
        } else {
            // Gently track upcoming gate's Y when using pure 1-axis spinner!
            if rotary_enabled {
                if let Some(next) = self.gates.iter().find(|g| !g.passed && !g.missed && g.z > 20.0) {
                    let dy = (next.y - self.ship_y) * 0.04;
                    self.vy = self.vy * 0.84 + dy.clamp(-0.65, 0.65);
                } else {
                    self.vy *= 0.86;
                }
            } else {
                self.vy *= 0.86;
            }
        }

        self.ship_x = (self.ship_x + self.vx).clamp(-44.0, 44.0);
        self.ship_y = (self.ship_y + self.vy).clamp(-26.0, 22.0);
        self.roll += (-self.vx * 0.14 - self.roll) * 0.15;

        let speed = match self.kind {
            BonusKind::RingTunnel => 1.55,
            BonusKind::Starplane => 1.75,
            BonusKind::MeltWarp => 1.95,
        };
        self.scroll += speed * 2.2;

        // Advance all gates toward the camera (`z = 22.0` is the pass plane)
        let mut all_resolved = true;
        for g in &mut self.gates {
            g.z -= speed;
            if !g.passed && !g.missed {
                if g.z <= 22.0 {
                    let dist = (g.x - self.ship_x).hypot(g.y - self.ship_y);
                    if dist <= g.radius * 1.15 {
                        g.passed = true;
                        self.gates_hit += 1;
                        self.combo += 1;
                        let pts = 500 + (self.combo.min(10) * 100);
                        self.bonus_score += pts;
                        score_delta += pts;
                        if self.combo % 5 == 0 {
                            sounds.push(SoundEvent::VoiceExcellent);
                            banner = Some(format!("EXCELLENT! {}X", self.combo));
                        } else {
                            sounds.push(SoundEvent::VoiceYes);
                        }
                    } else {
                        g.missed = true;
                        self.combo = 0;
                    }
                } else {
                    all_resolved = false;
                }
            }
        }

        let finished = self.tick >= self.duration_ticks || (all_resolved && self.tick > 120);
        if finished {
            let perfect = self.gates_hit == self.gates_total;
            if perfect {
                score_delta += 10_000;
                self.bonus_score += 10_000;
                sounds.push(SoundEvent::VoiceExcellent);
                banner = Some("PERFECT WARP! +10000".into());
            } else {
                sounds.push(SoundEvent::LevelCleared);
            }
        }

        BonusUpdateOutcome {
            finished,
            score_delta,
            sounds,
            banner,
        }
    }

    pub fn render(&self, fb: &mut Framebuffer, assets: &Assets) {
        match self.kind {
            BonusKind::RingTunnel => {
                fb.fade(1); // subtle glowing tunnel trail
            }
            BonusKind::Starplane => {
                fb.clear(0x00000000);
                // Authentic `beasty6.cry` swirly psychedelic sky across top half!
                fb.draw_swirl_sky(assets, self.scroll * 0.8, 0.50);
            }
            BonusKind::MeltWarp => {
                // Iconic Jaguar Melt-O-Vision psychedelic warping feedback!
                fb.melt_o_vision(self.tick, 88);
            }
        }

        let cam = Camera {
            x: self.ship_x * 0.72,
            y: self.ship_y * 0.72,
            z: 0.0,
            roll: self.roll,
            pitch: 0.0,
            yaw: 0.0,
        };

        // Background geometry per bonus round type
        match self.kind {
            BonusKind::RingTunnel => self.render_ring_tunnel_bg(fb, &cam),
            BonusKind::Starplane => self.render_starplane_bg(fb, &cam),
            BonusKind::MeltWarp => self.render_melt_warp_bg(fb, &cam),
        }

        // Render active bonus gates back-to-front
        let mut vis: Vec<&BonusGate> = self
            .gates
            .iter()
            .filter(|g| !g.passed && g.z > 6.0 && g.z < 260.0)
            .collect();
        vis.sort_by(|a, b| b.z.total_cmp(&a.z));

        for g in vis {
            let center = Vec3::new(g.x, g.y, g.z);
            match self.kind {
                BonusKind::RingTunnel => {
                    fb.draw_ring_3d(&cam, center, g.radius, 20, g.cry_color, 255.0, true);
                    fb.draw_ring_3d(&cam, center, g.radius * 0.88, 12, 0x88, 170.0, false);
                }
                BonusKind::Starplane => {
                    // Glowing hexagonal floating starplane portal
                    fb.draw_ring_3d(&cam, center, g.radius, 6, g.cry_color, 255.0, true);
                    // Vertical ground pillar down to y = +28
                    fb.draw_line_3d(
                        &cam,
                        Vec3::new(g.x, g.y + g.radius, g.z),
                        Vec3::new(g.x, 28.0, g.z),
                        g.cry_color,
                        180.0,
                        false,
                        true,
                    );
                }
                BonusKind::MeltWarp => {
                    // Spinning psychedelic diamond/octagon warp gate
                    let segs = if (self.tick / 12) % 2 == 0 { 8 } else { 4 };
                    fb.draw_ring_3d(&cam, center, g.radius, segs, g.cry_color, 255.0, true);
                }
            }
        }

        // Draw aiming crosshair / ship reticle at `(ship_x, ship_y, 22.0)`
        let ship_pos = Vec3::new(self.ship_x, self.ship_y, 22.0);
        fb.draw_ring_3d(&cam, ship_pos, 4.2, 8, 0xFF, 255.0, true);
        fb.draw_line_3d(
            &cam,
            Vec3::new(self.ship_x - 6.5, self.ship_y, 22.0),
            Vec3::new(self.ship_x + 6.5, self.ship_y, 22.0),
            0x0F,
            255.0,
            false,
            true,
        );
        fb.draw_line_3d(
            &cam,
            Vec3::new(self.ship_x, self.ship_y - 4.5, 22.0),
            Vec3::new(self.ship_x, self.ship_y + 4.5, 22.0),
            0x0F,
            255.0,
            false,
            true,
        );

        // HUD overlay
        fb.draw_text_centered(assets, &CFONT, 6, self.kind.title());
        let stat = format!(
            "GATES {:02}/{:02}   BONUS {:06}",
            self.gates_hit, self.gates_total, self.bonus_score
        );
        fb.draw_text_centered(assets, &CFONT, VIRTUAL_H as i32 - 14, &stat);
        if self.tick < 90 {
            fb.draw_text_centered(assets, &AFONT, 36, "FLY THROUGH RINGS!");
        }
        let _ = VIRTUAL_W;
    }

    fn render_ring_tunnel_bg(&self, fb: &mut Framebuffer, cam: &Camera) {
        // Longitudinal glowing tunnel guide lines receding into deep space
        let z_shift = (self.scroll * 0.5) % 30.0;
        for i in 0..8 {
            let a = (i as f32 / 8.0) * TAU + self.tick as f32 * 0.008;
            let x = a.cos() * 58.0;
            let y = a.sin() * 42.0;
            fb.draw_line_3d(
                cam,
                Vec3::new(x, y, 12.0),
                Vec3::new(x, y, 220.0),
                0x02,
                160.0,
                false,
                true,
            );
        }
        for k in 0..7 {
            let z = 30.0 + k as f32 * 30.0 - z_shift;
            if z > 8.0 {
                fb.draw_ring_3d(cam, Vec3::new(0.0, 0.0, z), 54.0, 16, 0x02, 115.0, false);
            }
        }
    }

    fn render_starplane_bg(&self, fb: &mut Framebuffer, cam: &Camera) {
        // 3D perspective scrolling neon checkerboard floor (`donky.gas` `starplane`!)
        let y_floor = 28.0;
        let z_off = (self.scroll * 0.7) % 18.0;
        let col = if (self.tick / 20) % 2 == 0 { 0xA0 } else { 0x02 };

        for xi in -6..=6 {
            let x = xi as f32 * 18.0;
            fb.draw_line_3d(
                cam,
                Vec3::new(x, y_floor, 14.0),
                Vec3::new(x, y_floor, 220.0),
                col,
                185.0,
                false,
                true,
            );
        }
        for zi in 0..12 {
            let z = 16.0 + zi as f32 * 18.0 - z_off;
            if z > 8.0 {
                fb.draw_line_3d(
                    cam,
                    Vec3::new(-110.0, y_floor, z),
                    Vec3::new(110.0, y_floor, z),
                    0x0F,
                    190.0,
                    false,
                    true,
                );
            }
        }
    }

    fn render_melt_warp_bg(&self, fb: &mut Framebuffer, cam: &Camera) {
        // Pulsing psychedelic star spokes for Melt-O-Vision Warp!
        let phase = ((self.tick / 4) % 16) as u8;
        let cyc_col = (phase << 4) | (15 - phase);
        for i in 0..12 {
            let a = (i as f32 / 12.0) * TAU + self.tick as f32 * 0.03;
            let r = 46.0 + (self.tick as f32 * 0.07 + i as f32).sin() * 8.0;
            let p = Vec3::new(a.cos() * r, a.sin() * r * 0.7, 35.0 + ((i as f32 * 21.0 + self.scroll) % 160.0));
            if let Some((sx, sy, _)) = cam.project_to(p, fb.width, fb.height) {
                let c = cry_to_xrgb(cyc_col, 255);
                fb.fill_rect_native(sx.round() as i32 - 1, sy.round() as i32 - 1, 3, 3, c);
            }
        }
    }
}
