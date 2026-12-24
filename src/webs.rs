//! Tempest 2000 web geometry, lane interpolation, and 3D solid + wireframe rendering.
//!
//! Faithfully uses all 37 authentic web shapes (`web1`–`web37`) and `raw_webs` ordering
//! extracted from `reference/tempest2k/src/yak.s`.

use std::f32::consts::TAU;

use crate::generated_data::{RAW_WEBS, WebDef};
use crate::video::{Camera, Framebuffer, Vec3};

/// Exact Z coordinates from `yak.s` (`webz = 110`, half-depth `80`).
pub const WEB_NEAR_Z: f32 = 30.0;
pub const WEB_FAR_Z: f32 = 190.0;
#[allow(dead_code)]
pub const WEB_DEPTH: f32 = WEB_FAR_Z - WEB_NEAR_Z;

/// Authentic `webcols` palette table from `yak.s:23639`:
/// `dc.w 2, 240, $ff, 1, 160, $f8, $88`
pub const WEB_CRY_COLORS: [u8; 7] = [
    0x02, // Classic electric Tempest blue
    0xF0, // Crimson red
    0xFF, // Bright gold/yellow
    0x01, // Deep cobalt blue
    0xA0, // Psychedelic magenta/purple
    0xF8, // Fiery orange
    0x88, // Silver/white (psychedelic)
];

/// Authentic `flipcols` enemy color table from `yak.s:23645`:
/// `dc.w 240, $48, $cb, $2b, $88, $fb, $80`
pub const FLIPPER_CRY_COLORS: [u8; 7] = [0xF0, 0x48, 0xCB, 0x2B, 0x88, 0xFB, 0x80];

#[derive(Clone, Debug)]
pub struct Web {
    pub def: &'static WebDef,
    /// Pre-scaled world `(x, y)` coordinates matching `webinfo` in `yak.s`: `(pt - 8) * 4`.
    pub verts: Vec<(f32, f32)>,
    /// Number of playable lanes.
    pub num_lanes: usize,
    /// Center of mass `(cx, cy)` for smooth camera framing.
    pub center_x: f32,
    pub center_y: f32,
}

impl Web {
    pub fn for_level(level_1based: usize) -> Self {
        let idx = (level_1based.saturating_sub(1)) % RAW_WEBS.len();
        Self::from_def(RAW_WEBS[idx])
    }

    pub fn from_def(def: &'static WebDef) -> Self {
        let verts: Vec<(f32, f32)> = def
            .points
            .iter()
            .map(|&(x, y)| ((x as f32 - 8.0) * 4.0, (y as f32 - 8.0) * 4.0))
            .collect();

        let num_lanes = if def.connected {
            verts.len()
        } else {
            verts.len().saturating_sub(1).max(1)
        };

        let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
        for &(vx, vy) in &verts {
            min_x = min_x.min(vx);
            max_x = max_x.max(vx);
            min_y = min_y.min(vy);
            max_y = max_y.max(vy);
        }

        Self {
            def,
            verts,
            num_lanes,
            center_x: (min_x + max_x) * 0.5,
            center_y: (min_y + max_y) * 0.5,
        }
    }

    #[inline]
    pub fn connected(&self) -> bool {
        self.def.connected
    }

    #[inline]
    pub fn start_lane(&self) -> usize {
        self.def.start_lane.min(self.num_lanes.saturating_sub(1))
    }

    /// Return `+1.0` or `-1.0` so positive input (spinning FightBox R5 clockwise / pressing Right)
    /// ALWAYS moves clockwise around closed webs and left-to-right across open webs.
    pub fn cw_sign(&self) -> f32 {
        if !self.def.connected {
            if let (Some(first), Some(last)) = (self.verts.first(), self.verts.last()) {
                if last.0 >= first.0 { 1.0 } else { -1.0 }
            } else {
                1.0
            }
        } else {
            // Shoelace signed area in screen space (+X right, +Y down):
            // positive area = CW vertex winding -> +1.0 moves CW;
            // negative area = CCW vertex winding (e.g. web5 circle) -> -1.0 moves CW.
            let n = self.verts.len();
            let mut area2 = 0.0f32;
            for i in 0..n {
                let (x0, y0) = self.verts[i];
                let (x1, y1) = self.verts[(i + 1) % n];
                area2 += x0 * y1 - x1 * y0;
            }
            if area2 >= 0.0 { 1.0 } else { -1.0 }
        }
    }

    /// Wrap or clamp a floating-point lane coordinate depending on whether this web is closed.
    #[inline]
    pub fn normalize_lane_f(&self, lane_f: f32) -> f32 {
        let n = self.num_lanes as f32;
        if self.def.connected {
            lane_f.rem_euclid(n)
        } else {
            lane_f.clamp(0.0, n - 0.001)
        }
    }

    /// Wrap or clamp an integer lane index.
    #[inline]
    pub fn normalize_lane(&self, lane: i32) -> usize {
        let n = self.num_lanes as i32;
        if self.def.connected {
            lane.rem_euclid(n) as usize
        } else {
            lane.clamp(0, n - 1) as usize
        }
    }

    /// Step one lane left (`dir = -1`) or right (`dir = +1`), returning `None` at open-web boundary.
    pub fn step_lane(&self, lane: usize, dir: i32) -> Option<usize> {
        let next = lane as i32 + dir;
        if self.def.connected {
            Some(next.rem_euclid(self.num_lanes as i32) as usize)
        } else if next >= 0 && next < self.num_lanes as i32 {
            Some(next as usize)
        } else {
            None
        }
    }

    /// Shortest signed lane distance from `from` to `to` (handles wrap-around on closed webs).
    pub fn lane_delta(&self, from: usize, to: usize) -> i32 {
        let diff = to as i32 - from as i32;
        if !self.def.connected {
            return diff;
        }
        let n = self.num_lanes as i32;
        let mut d = diff.rem_euclid(n);
        if d > n / 2 {
            d -= n;
        }
        d
    }

    /// World `(x, y)` coordinates of the two vertices bounding `lane`.
    #[inline]
    pub fn lane_endpoints(&self, lane: usize) -> ((f32, f32), (f32, f32)) {
        let i0 = lane % self.verts.len();
        let i1 = (lane + 1) % self.verts.len();
        (self.verts[i0], self.verts[i1])
    }

    /// World `(x, y)` midpoint of `lane`.
    #[inline]
    pub fn lane_midpoint(&self, lane: usize) -> (f32, f32) {
        let ((x0, y0), (x1, y1)) = self.lane_endpoints(lane);
        ((x0 + x1) * 0.5, (y0 + y1) * 0.5)
    }

    /// World `(x, y)` interpolated position for a fractional lane coordinate (`lane_f` in `0..num_lanes`).
    /// Integer `lane_f + 0.5` sits right at the midpoint of `lane`; integer `lane_f` sits on the left rail.
    /// Wait: to make integer `lane` sit directly at the lane center (matching `yak.s` where `16(a6)` is lane index
    /// and fractional part moves smoothly between lane `k` and lane `k+1`), `0.0` = center of lane 0!
    pub fn sample_lane_center(&self, lane_f: f32) -> (f32, f32, f32) {
        let lf = self.normalize_lane_f(lane_f);
        let i0 = (lf.floor() as usize).min(self.num_lanes - 1);
        let frac = lf - lf.floor();
        let i1 = if self.def.connected {
            (i0 + 1) % self.num_lanes
        } else {
            (i0 + 1).min(self.num_lanes - 1)
        };
        let (x0, y0) = self.lane_midpoint(i0);
        let (x1, y1) = self.lane_midpoint(i1);
        let x = x0 + (x1 - x0) * frac;
        let y = y0 + (y1 - y0) * frac;
        let a0 = self.lane_orient_rad(i0);
        let a1 = self.lane_orient_rad(i1);
        let angle = lerp_angle(a0, a1, frac);
        (x, y, angle)
    }

    /// Orientation angle (radians) for an object sitting in `lane`, derived directly from the lane edge vector.
    /// Guarantees claws & enemies always align tangentially to the lane rim on all 37 webs!
    pub fn lane_orient_rad(&self, lane: usize) -> f32 {
        let ((x0, y0), (x1, y1)) = self.lane_endpoints(lane);
        (y1 - y0).atan2(x1 - x0)
    }

    /// Approximate screen-space scale width of a lane (so objects size naturally on narrow vs wide webs).
    pub fn lane_width(&self, lane: usize) -> f32 {
        let ((x0, y0), (x1, y1)) = self.lane_endpoints(lane);
        ((x1 - x0).hypot(y1 - y0)).max(4.0)
    }

    /// Primary Jaguar CRY color for a given 1-based level (from `webcols`).
    pub fn cry_color_for_level(level_1based: usize, tick: u32) -> u8 {
        let idx = ((level_1based.saturating_sub(1)) / 4) % WEB_CRY_COLORS.len();
        let base = WEB_CRY_COLORS[idx];
        // Psychedelic web color cycling on silver/high-tier levels (matching `swebpsych` in yak.s)
        if base == 0x88 && level_1based >= 16 {
            let phase = ((tick / 6) % 16) as u8;
            (phase << 4) | (15 - phase)
        } else {
            base
        }
    }

    /// Render the web into the framebuffer in either Tempest 2000 Solid Gouraud mode (`donky.gas`)
    /// or Classic Vector Wireframe mode (`goat.gas`).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        fb: &mut Framebuffer,
        cam: &Camera,
        z_offset: f32,
        solid_mode: bool,
        base_cry: u8,
        player_lane: usize,
        pulsar_lanes: &[bool],
        superzapper_flash: u8,
        tick: u32,
    ) {
        let near_z = WEB_NEAR_Z + z_offset;
        let far_z = WEB_FAR_Z + z_offset;

        let web_cry = if superzapper_flash > 0 {
            if (tick / 2) % 2 == 0 { 0xFF } else { 0x0F }
        } else {
            base_cry
        };

        // 1. Solid Gouraud-shaded lane panels in Tempest 2000 mode (matching `donky.gas` `web3d`)
        if solid_mode {
            for lane in 0..self.num_lanes {
                let ((x0, y0), (x1, y1)) = self.lane_endpoints(lane);
                let p_n0 = cam.project_to(Vec3::new(x0, y0, near_z), fb.width, fb.height);
                let p_n1 = cam.project_to(Vec3::new(x1, y1, near_z), fb.width, fb.height);
                let p_f1 = cam.project_to(Vec3::new(x1, y1, far_z), fb.width, fb.height);
                let p_f0 = cam.project_to(Vec3::new(x0, y0, far_z), fb.width, fb.height);

                if let (Some((nx0, ny0, _)), Some((nx1, ny1, _)), Some((fx1, fy1, _)), Some((fx0, fy0, _))) =
                    (p_n0, p_n1, p_f1, p_f0)
                {
                    let is_player = lane == player_lane;
                    let is_pulsar = pulsar_lanes.get(lane).copied().unwrap_or(false);

                    // Opaque Gouraud fill (equivalent brightness to 210/255 alpha over black,
                    // avoiding ~500k read-modify-write alpha blends per frame!)
                    let (panel_col, near_i, far_i) = if is_pulsar {
                        let flash = if (tick / 2) % 2 == 0 { 0x0F } else { 0x88 };
                        (flash, 185.0, 74.0)
                    } else if is_player {
                        (web_cry, 132.0, 40.0)
                    } else {
                        let shade = if lane % 2 == 0 { 94.0 } else { 72.0 };
                        (web_cry, shade, 18.0)
                    };

                    fb.fill_quad_gouraud(
                        (nx0, ny0, near_i),
                        (nx1, ny1, near_i),
                        (fx1, fy1, far_i),
                        (fx0, fy0, far_i),
                        panel_col,
                        255,
                    );
                }
            }
        }

        // 2. Depth-cued wireframe rails, far rim, and near rim
        let edge_col = if solid_mode {
            // Crisp bright edges over solid shaded lanes
            if superzapper_flash > 0 { 0x88 } else { web_cry }
        } else {
            web_cry
        };
        let edge_bright = if solid_mode { 255.0 } else { 255.0 };
        let vector_glow = !solid_mode;

        // Draw far rim and longitudinal rails
        let n_rails = self.verts.len();
        for i in 0..n_rails {
            let (vx, vy) = self.verts[i];
            fb.draw_line_3d(
                cam,
                Vec3::new(vx, vy, near_z),
                Vec3::new(vx, vy, far_z),
                edge_col,
                edge_bright,
                vector_glow && fb.is_hires(),
                vector_glow,
            );
        }

        // Draw near & far cross-segments
        for lane in 0..self.num_lanes {
            let ((x0, y0), (x1, y1)) = self.lane_endpoints(lane);
            let is_pulsar = pulsar_lanes.get(lane).copied().unwrap_or(false);
            let seg_col = if is_pulsar { 0x88 } else { edge_col };
            // Far segment
            fb.draw_line_3d(
                cam,
                Vec3::new(x0, y0, far_z),
                Vec3::new(x1, y1, far_z),
                seg_col,
                edge_bright * 0.9,
                vector_glow && fb.is_hires(),
                vector_glow,
            );
            // Near rim segment (thick glowing rim!)
            fb.draw_line_3d(
                cam,
                Vec3::new(x0, y0, near_z),
                Vec3::new(x1, y1, near_z),
                seg_col,
                255.0,
                true,
                vector_glow,
            );
        }

        // 3. Player active lane highlight (iconic bright yellow side rails & rim!)
        if player_lane < self.num_lanes {
            let ((x0, y0), (x1, y1)) = self.lane_endpoints(player_lane);
            let hl_col = 0xFF; // Bright yellow
            fb.draw_line_3d(
                cam,
                Vec3::new(x0, y0, near_z),
                Vec3::new(x0, y0, far_z),
                hl_col,
                255.0,
                true,
                true,
            );
            fb.draw_line_3d(
                cam,
                Vec3::new(x1, y1, near_z),
                Vec3::new(x1, y1, far_z),
                hl_col,
                255.0,
                true,
                true,
            );
            fb.draw_line_3d(
                cam,
                Vec3::new(x0, y0, near_z),
                Vec3::new(x1, y1, near_z),
                hl_col,
                255.0,
                true,
                true,
            );
        }

        // 4. Pulsar electrified lane zig-zag bolts
        for (lane, &electrified) in pulsar_lanes.iter().enumerate() {
            if !electrified || lane >= self.num_lanes {
                continue;
            }
            let ((x0, y0), (x1, y1)) = self.lane_endpoints(lane);
            let steps = 8;
            let mut prev = Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, far_z);
            for s in 1..=steps {
                let t = s as f32 / steps as f32;
                let z = far_z + (near_z - far_z) * t;
                let jitter = if ((s as u32 + tick) % 2) == 0 { 0.2 } else { 0.8 };
                let x = x0 + (x1 - x0) * jitter;
                let y = y0 + (y1 - y0) * jitter;
                let cur = Vec3::new(x, y, z);
                fb.draw_line_3d(cam, prev, cur, 0x88, 255.0, true, true);
                prev = cur;
            }
        }
    }
}

fn lerp_angle(a0: f32, a1: f32, t: f32) -> f32 {
    let mut diff = (a1 - a0) % TAU;
    if diff > std::f32::consts::PI {
        diff -= TAU;
    } else if diff < -std::f32::consts::PI {
        diff += TAU;
    }
    a0 + diff * t
}
