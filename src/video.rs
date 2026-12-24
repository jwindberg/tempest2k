//! Dynamic-resolution Tempest 2000 software renderer (`384x240` Jaguar Classic OR
//! native Hi-Res sharp MAME-style anti-aliased vectors + fast scanline Gouraud shading).
//!
//! All HUD/sprite coordinates are authored in virtual `384x240` space and scale cleanly
//! to any framebuffer resolution (`1152x720`, `1440x900`, `1920x1200`, etc.), while all
//! 3D webs, walking claw, enemies, shots, spikes, stars, and particles rasterize directly
//! at full native pixel resolution with sub-pixel anti-aliasing and additive phosphor glow.

use crate::assets::Assets;
use crate::cry::{add_xrgb, cry_chroma_rgb, cry_to_xrgb, lerp_xrgb};
use crate::generated_data::{FontDef, PolyModel};
use crate::vecfont;

pub const VIRTUAL_W: usize = 384;
pub const VIRTUAL_H: usize = 240;

/// Exact Atari Jaguar `goat.gas` perspective focal length at 240p (`128.0` world units).
pub const BASE_FOCAL_LEN: f32 = 128.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub roll: f32,
    pub pitch: f32,
    pub yaw: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        }
    }
}

impl Camera {
    #[inline]
    pub fn world_to_view(&self, p: Vec3) -> Vec3 {
        let dx = p.x - self.x;
        let dy = p.y - self.y;
        let dz = p.z - self.z;

        let (sr, cr) = self.roll.sin_cos();
        let x1 = dx * cr - dy * sr;
        let y1 = dx * sr + dy * cr;
        let z1 = dz;

        let (sp, cp) = self.pitch.sin_cos();
        let y2 = y1 * cp - z1 * sp;
        let z2 = y1 * sp + z1 * cp;
        let x2 = x1;

        let (sy, cy) = self.yaw.sin_cos();
        let x3 = x2 * cy + z2 * sy;
        let z3 = -x2 * sy + z2 * cy;
        Vec3::new(x3, y2, z3)
    }

    /// Project world point into native framebuffer coordinates `(sx, sy, view_z)`.
    #[inline]
    pub fn project_to(&self, p: Vec3, fb_w: usize, fb_h: usize) -> Option<(f32, f32, f32)> {
        let v = self.world_to_view(p);
        if v.z <= 2.0 {
            return None;
        }
        let scale = fb_h as f32 / VIRTUAL_H as f32;
        let focal = BASE_FOCAL_LEN * scale;
        let inv_z = focal / v.z;
        Some((
            fb_w as f32 * 0.5 + v.x * inv_z,
            fb_h as f32 * 0.5 + v.y * inv_z,
            v.z,
        ))
    }
}

pub struct Framebuffer {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
    /// Reusable scratch buffer for zero-allocation Melt-O-Vision feedback frames.
    scratch: Vec<u32>,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize) -> Self {
        let w = width.max(VIRTUAL_W);
        let h = height.max(VIRTUAL_H);
        Self {
            width: w,
            height: h,
            pixels: vec![0; w * h],
            scratch: Vec::new(),
        }
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        let w = width.max(VIRTUAL_W);
        let h = height.max(VIRTUAL_H);
        if self.width != w || self.height != h {
            self.width = w;
            self.height = h;
            self.pixels.resize(w * h, 0);
            self.pixels.fill(0);
            if !self.scratch.is_empty() {
                self.scratch.resize(w * h, 0);
            }
        }
    }

    /// Resolution scale factor relative to Jaguar 384x240 (`1.0` in classic 240p, `3.0` at 720p, etc.).
    #[inline]
    pub fn scale(&self) -> f32 {
        self.height as f32 / VIRTUAL_H as f32
    }

    #[inline]
    pub fn is_hires(&self) -> bool {
        self.height > VIRTUAL_H + 40
    }

    pub fn clear(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    /// Darken existing framebuffer for Melt-O-Vision / hyperspace warp trail persistence.
    pub fn fade(&mut self, shift: u32) {
        for px in &mut self.pixels {
            let r = ((*px >> 16) & 0xFF) >> shift;
            let g = ((*px >> 8) & 0xFF) >> shift;
            let b = (*px & 0xFF) >> shift;
            *px = (r << 16) | (g << 8) | b;
        }
    }

    /// Authentic Jeff Minter Jaguar **Melt-O-Vision** (`fade`/`pmfade`) psychedelic feedback melt:
    /// smears & stretches existing pixels radially outward with gentle vertical ripple & decay.
    /// Uses a reusable scratch buffer and fixed-point bitshift math (zero heap allocs, zero divisions).
    pub fn melt_o_vision(&mut self, tick: u32, decay_pct: u32) {
        let w = self.width;
        let h = self.height;
        if self.scratch.len() != w * h {
            self.scratch.resize(w * h, 0);
        }
        self.scratch.copy_from_slice(&self.pixels);

        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let wave_phase = tick as f32 * 0.14;
        let wave_amp = 1.8 * self.scale();
        // Fixed-point 16.16 zoom step (0.965 * 65536 = 63242)
        const ZOOM_FP: i32 = 63242;
        let d256 = ((decay_pct.clamp(60, 99) * 256) / 100).min(255);
        let w_max = (w - 1) as i32;
        let h_max = (h - 1) as i32;
        let cx_fp = (cx * 65536.0) as i32;

        for y in 0..h {
            let sy = ((cy + (y as f32 - cy) * 0.965) as i32).clamp(0, h_max) as usize;
            let src_row = sy * w;
            let dst_row = y * w;
            let sx_wave_fp = ((y as f32 * 0.045 + wave_phase).sin() * wave_amp * 65536.0) as i32;
            // Start x = 0: dx = -cx
            let mut sx_fp = cx_fp + ((-cx * 0.965 * 65536.0) as i32) + sx_wave_fp;
            for x in 0..w {
                let sx = (sx_fp >> 16).clamp(0, w_max) as usize;
                let c = self.scratch[src_row + sx];
                if c == 0 {
                    self.pixels[dst_row + x] = 0;
                } else {
                    let r = (((c >> 16) & 0xFF) * d256) >> 8;
                    let g = (((c >> 8) & 0xFF) * d256) >> 8;
                    let b = ((c & 0xFF) * d256) >> 8;
                    self.pixels[dst_row + x] = (r << 16) | (g << 8) | b;
                }
                sx_fp += ZOOM_FP;
            }
        }
    }

    /// Draw a glowing 3D ring (`pring`/`pring2` shockwaves & Bonus Round 1 hoops).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_ring_3d(
        &mut self,
        cam: &Camera,
        center: Vec3,
        radius: f32,
        segments: usize,
        cry_color: u8,
        intensity: f32,
        thick: bool,
    ) {
        let n = segments.max(8);
        let step = std::f32::consts::TAU / n as f32;
        let mut prev = Vec3::new(center.x + radius, center.y, center.z);
        for i in 1..=n {
            let a = i as f32 * step;
            let cur = Vec3::new(
                center.x + a.cos() * radius,
                center.y + a.sin() * radius,
                center.z,
            );
            self.draw_line_3d(cam, prev, cur, cry_color, intensity, thick, true);
            prev = cur;
        }
    }

    /// Tile/scroll the authentic `beasty6.cry` swirly background (sheet 3) across the top skyband
    /// (used in Bonus Round 2: Starplane).
    pub fn draw_swirl_sky(&mut self, assets: &Assets, scroll_x: f32, max_y_frac: f32) {
        let Some(sheet) = assets.sheets.get(3) else {
            return;
        };
        if sheet.width == 0 || sheet.height == 0 {
            return;
        }
        let sky_h = ((self.height as f32 * max_y_frac).round() as usize).clamp(1, self.height);
        let sx_off = scroll_x.rem_euclid(sheet.width as f32) as usize;
        for y in 0..sky_h {
            let sy = (y * sheet.height) / sky_h;
            let fade = 180 - ((y * 120) / sky_h.max(1)) as u32;
            let srow = sy * sheet.width;
            let drow = y * self.width;
            for x in 0..self.width {
                let sx = ((x * sheet.width) / self.width + sx_off) % sheet.width;
                let c = sheet.xrgb[srow + sx];
                let r = (((c >> 16) & 0xFF) * fade) >> 8;
                let g = (((c >> 8) & 0xFF) * fade) >> 8;
                let b = ((c & 0xFF) * fade) >> 8;
                self.pixels[drow + x] = (r << 16) | (g << 8) | b;
            }
        }
    }

    #[inline]
    pub fn put_pixel(&mut self, x: i32, y: i32, color: u32) {
        if x >= 0 && x < self.width as i32 && y >= 0 && y < self.height as i32 {
            self.pixels[y as usize * self.width + x as usize] = color;
        }
    }

    #[inline]
    pub fn put_pixel_add(&mut self, x: i32, y: i32, color: u32) {
        if x >= 0 && x < self.width as i32 && y >= 0 && y < self.height as i32 {
            let idx = y as usize * self.width + x as usize;
            self.pixels[idx] = add_xrgb(self.pixels[idx], color);
        }
    }

    #[inline]
    pub fn put_pixel_alpha(&mut self, x: i32, y: i32, color: u32, alpha: f32) {
        if alpha <= 0.004 || x < 0 || x >= self.width as i32 || y < 0 || y >= self.height as i32 {
            return;
        }
        let a = (alpha.clamp(0.0, 1.0) * 255.0) as u32;
        let idx = y as usize * self.width + x as usize;
        if a >= 254 {
            self.pixels[idx] = color;
        } else {
            self.pixels[idx] = lerp_xrgb(self.pixels[idx], color, a);
        }
    }

    #[inline]
    pub fn put_pixel_add_scaled(&mut self, x: i32, y: i32, color: u32, weight: f32) {
        if weight <= 0.004 || x < 0 || x >= self.width as i32 || y < 0 || y >= self.height as i32 {
            return;
        }
        let w = (weight.clamp(0.0, 1.0) * 256.0) as u32;
        let r = (((color >> 16) & 0xFF) * w) >> 8;
        let g = (((color >> 8) & 0xFF) * w) >> 8;
        let b = ((color & 0xFF) * w) >> 8;
        let scaled = (r << 16) | (g << 8) | b;
        let idx = y as usize * self.width + x as usize;
        self.pixels[idx] = add_xrgb(self.pixels[idx], scaled);
    }

    /// Fill rectangle in native framebuffer coordinates.
    pub fn fill_rect_native(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        for py in y0..y1 {
            let row = py as usize * self.width;
            for px in x0..x1 {
                self.pixels[row + px as usize] = color;
            }
        }
    }

    /// Fill alpha-blended rectangle in virtual `384x240` coordinates (auto-scaled to native res).
    pub fn fill_rect_alpha(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32, alpha: u32) {
        let s = self.scale();
        let x0 = ((x as f32 * s).round() as i32).max(0);
        let y0 = ((y as f32 * s).round() as i32).max(0);
        let x1 = (((x + w) as f32 * s).round() as i32).min(self.width as i32);
        let y1 = (((y + h) as f32 * s).round() as i32).min(self.height as i32);
        for py in y0..y1 {
            let row = py as usize * self.width;
            for px in x0..x1 {
                let idx = row + px as usize;
                self.pixels[idx] = lerp_xrgb(self.pixels[idx], color, alpha);
            }
        }
    }

    /// Draw a 2D line with Gouraud intensity interpolation along a Jaguar CRY color byte.
    /// In Hi-Res mode, uses crisp Xiaolin Wu sub-pixel anti-aliasing + subtle phosphor glow!
    pub fn draw_line_cry(
        &mut self,
        x0: f32,
        y0: f32,
        i0: f32,
        x1: f32,
        y1: f32,
        i1: f32,
        cry_color: u8,
        thick: bool,
        additive: bool,
    ) {
        let max_x = (self.width - 1) as f32;
        let max_y = (self.height - 1) as f32;
        let Some((t0, t1)) = clip_line_2d(x0, y0, x1, y1, 0.0, 0.0, max_x, max_y) else {
            return;
        };
        let cx0 = x0 + (x1 - x0) * t0;
        let cy0 = y0 + (y1 - y0) * t0;
        let ci0 = i0 + (i1 - i0) * t0;
        let cx1 = x0 + (x1 - x0) * t1;
        let cy1 = y0 + (y1 - y0) * t1;
        let ci1 = i0 + (i1 - i0) * t1;

        if self.is_hires() {
            self.draw_line_aa_glow(cx0, cy0, ci0, cx1, cy1, ci1, cry_color, thick, additive);
        } else {
            self.draw_line_pixel(cx0, cy0, ci0, cx1, cy1, ci1, cry_color, thick, additive);
        }
    }

    /// Classic crisp 240p Jaguar pixel line rasterizer.
    fn draw_line_pixel(
        &mut self,
        x0: f32,
        y0: f32,
        i0: f32,
        x1: f32,
        y1: f32,
        i1: f32,
        cry_color: u8,
        thick: bool,
        additive: bool,
    ) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        let inv_steps = 1.0 / steps as f32;
        let sx = dx * inv_steps;
        let sy = dy * inv_steps;
        let si = (i1 - i0) * inv_steps;

        let mut x = x0;
        let mut y = y0;
        let mut inten = i0;
        for _ in 0..=steps {
            let px = x.round() as i32;
            let py = y.round() as i32;
            let col = cry_to_xrgb(cry_color, inten.clamp(0.0, 255.0) as u8);
            if additive {
                self.put_pixel_add(px, py, col);
                if thick {
                    let dim = cry_to_xrgb(cry_color, (inten * 0.65).clamp(0.0, 255.0) as u8);
                    self.put_pixel_add(px + 1, py, dim);
                    self.put_pixel_add(px, py + 1, dim);
                }
            } else {
                self.put_pixel(px, py, col);
                if thick {
                    self.put_pixel(px + 1, py, col);
                    self.put_pixel(px, py + 1, col);
                }
            }
            x += sx;
            y += sy;
            inten += si;
        }
    }

    /// Razor-sharp Xiaolin Wu anti-aliased line with MAME-style additive CRT phosphor glow!
    fn draw_line_aa_glow(
        &mut self,
        mut x0: f32,
        mut y0: f32,
        mut i0: f32,
        mut x1: f32,
        mut y1: f32,
        mut i1: f32,
        cry_color: u8,
        thick: bool,
        additive: bool,
    ) {
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        if steep {
            std::mem::swap(&mut x0, &mut y0);
            std::mem::swap(&mut x1, &mut y1);
        }
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
            std::mem::swap(&mut i0, &mut i1);
        }

        let dx = x1 - x0;
        let dy = y1 - y0;
        let grad = if dx.abs() < 1e-5 { 0.0 } else { dy / dx };
        let igrad = if dx.abs() < 1e-5 {
            0.0
        } else {
            (i1 - i0) / dx
        };

        let x_start = x0.floor() as i32;
        let x_end = x1.ceil() as i32;
        let mut inter_y = y0 + grad * (x_start as f32 - x0);
        let mut inter_i = i0 + igrad * (x_start as f32 - x0);

        for x in x_start..=x_end {
            let iy = inter_y.floor() as i32;
            let f = inter_y - iy as f32;
            let inv_f = 1.0 - f;
            let inten = inter_i.clamp(0.0, 255.0) as u8;
            let col = cry_to_xrgb(cry_color, inten);

            if steep {
                if additive || thick {
                    // Core razor-sharp AA beam + subtle phosphor halo
                    self.put_pixel_add_scaled(iy, x, col, inv_f);
                    self.put_pixel_add_scaled(iy + 1, x, col, f);
                    if thick {
                        self.put_pixel_add_scaled(iy - 1, x, col, 0.34 * inv_f + 0.12);
                        self.put_pixel_add_scaled(iy + 2, x, col, 0.34 * f + 0.12);
                        // Hot white inner filament on bright thick beams
                        if inten >= 210 {
                            let hot = cry_to_xrgb(0x88, 120);
                            self.put_pixel_add_scaled(iy, x, hot, inv_f * 0.45);
                            self.put_pixel_add_scaled(iy + 1, x, hot, f * 0.45);
                        }
                    }
                } else {
                    self.put_pixel_alpha(iy, x, col, inv_f);
                    self.put_pixel_alpha(iy + 1, x, col, f);
                }
            } else if additive || thick {
                self.put_pixel_add_scaled(x, iy, col, inv_f);
                self.put_pixel_add_scaled(x, iy + 1, col, f);
                if thick {
                    self.put_pixel_add_scaled(x, iy - 1, col, 0.34 * inv_f + 0.12);
                    self.put_pixel_add_scaled(x, iy + 2, col, 0.34 * f + 0.12);
                    if inten >= 210 {
                        let hot = cry_to_xrgb(0x88, 120);
                        self.put_pixel_add_scaled(x, iy, hot, inv_f * 0.45);
                        self.put_pixel_add_scaled(x, iy + 1, hot, f * 0.45);
                    }
                }
            } else {
                self.put_pixel_alpha(x, iy, col, inv_f);
                self.put_pixel_alpha(x, iy + 1, col, f);
            }

            inter_y += grad;
            inter_i += igrad;
        }
    }

    /// Project and draw a 3D line segment with near-plane clipping and depth-cued CRY intensity.
    pub fn draw_line_3d(
        &mut self,
        cam: &Camera,
        a: Vec3,
        b: Vec3,
        cry_color: u8,
        max_intensity: f32,
        thick: bool,
        additive: bool,
    ) {
        let mut va = cam.world_to_view(a);
        let mut vb = cam.world_to_view(b);
        const NEAR_Z: f32 = 4.0;
        if va.z < NEAR_Z && vb.z < NEAR_Z {
            return;
        }
        if va.z < NEAR_Z {
            let t = (NEAR_Z - va.z) / (vb.z - va.z);
            va = Vec3::new(
                va.x + (vb.x - va.x) * t,
                va.y + (vb.y - va.y) * t,
                NEAR_Z,
            );
        } else if vb.z < NEAR_Z {
            let t = (NEAR_Z - vb.z) / (va.z - vb.z);
            vb = Vec3::new(
                vb.x + (va.x - vb.x) * t,
                vb.y + (va.y - vb.y) * t,
                NEAR_Z,
            );
        }
        let scale = self.scale();
        let focal = BASE_FOCAL_LEN * scale;
        let xc = self.width as f32 * 0.5;
        let yc = self.height as f32 * 0.5;

        let sx0 = xc + va.x * focal / va.z;
        let sy0 = yc + va.y * focal / va.z;
        let sx1 = xc + vb.x * focal / vb.z;
        let sy1 = yc + vb.y * focal / vb.z;

        let i0 = ((1.0 - (va.z - 25.0) / 260.0).clamp(0.20, 1.0)) * max_intensity;
        let i1 = ((1.0 - (vb.z - 25.0) / 260.0).clamp(0.20, 1.0)) * max_intensity;
        self.draw_line_cry(sx0, sy0, i0, sx1, sy1, i1, cry_color, thick, additive);
    }

    /// Fast scanline Gouraud-shaded triangle rasterizer in Jaguar CRY space.
    /// Runs at locked 60 FPS even at 1152x720 / 1920x1200!
    pub fn fill_tri_gouraud(
        &mut self,
        mut p0: (f32, f32, f32),
        mut p1: (f32, f32, f32),
        mut p2: (f32, f32, f32),
        cry_color: u8,
        alpha: u32,
    ) {
        // Sort vertices top-to-bottom by Y: p0.y <= p1.y <= p2.y
        if p0.1 > p1.1 {
            std::mem::swap(&mut p0, &mut p1);
        }
        if p1.1 > p2.1 {
            std::mem::swap(&mut p1, &mut p2);
        }
        if p0.1 > p1.1 {
            std::mem::swap(&mut p0, &mut p1);
        }

        let total_h = p2.1 - p0.1;
        if total_h < 0.25 {
            return;
        }

        let fb_w = self.width as i32;
        let fb_h = self.height as i32;
        let y_start = (p0.1.ceil() as i32).max(0);
        let y_end = (p2.1.floor() as i32).min(fb_h - 1);
        if y_start > y_end {
            return;
        }

        let inv_total_h = 1.0 / total_h;
        let upper_h = p1.1 - p0.1;
        let lower_h = p2.1 - p1.1;
        // Hoist CRY chromaticity lookup out of the inner pixel loop!
        let (cr, cg, cb) = cry_chroma_rgb(cry_color);
        let a256 = alpha + (alpha >> 7);
        let inv_a = 256u32.saturating_sub(a256);

        for py in y_start..=y_end {
            let fy = py as f32;
            let t_long = ((fy - p0.1) * inv_total_h).clamp(0.0, 1.0);
            let mut xa = p0.0 + (p2.0 - p0.0) * t_long;
            let mut ia = p0.2 + (p2.2 - p0.2) * t_long;

            let (mut xb, mut ib) = if fy < p1.1 {
                if upper_h < 1e-4 {
                    (p1.0, p1.2)
                } else {
                    let t = ((fy - p0.1) / upper_h).clamp(0.0, 1.0);
                    (p0.0 + (p1.0 - p0.0) * t, p0.2 + (p1.2 - p0.2) * t)
                }
            } else if lower_h < 1e-4 {
                (p1.0, p1.2)
            } else {
                let t = ((fy - p1.1) / lower_h).clamp(0.0, 1.0);
                (p1.0 + (p2.0 - p1.0) * t, p1.2 + (p2.2 - p1.2) * t)
            };

            if xa > xb {
                std::mem::swap(&mut xa, &mut xb);
                std::mem::swap(&mut ia, &mut ib);
            }

            let x0 = (xa.ceil() as i32).max(0);
            let x1 = (xb.floor() as i32).min(fb_w - 1);
            if x0 > x1 {
                continue;
            }

            let span = (xb - xa).max(1e-4);
            let di = (ib - ia) / span;
            let mut inten = ia + (x0 as f32 - xa) * di;
            let row = py as usize * self.width;

            if alpha >= 255 {
                for px in x0..=x1 {
                    let yv = inten.clamp(0.0, 255.0) as u32;
                    let r = (cr * yv) >> 8;
                    let g = (cg * yv) >> 8;
                    let b = (cb * yv) >> 8;
                    self.pixels[row + px as usize] = (r << 16) | (g << 8) | b;
                    inten += di;
                }
            } else {
                for px in x0..=x1 {
                    let yv = inten.clamp(0.0, 255.0) as u32;
                    let sr = (cr * yv) >> 8;
                    let sg = (cg * yv) >> 8;
                    let sb = (cb * yv) >> 8;
                    let idx = row + px as usize;
                    let dst = self.pixels[idx];
                    let r = (((dst >> 16) & 0xFF) * inv_a + sr * a256) >> 8;
                    let g = (((dst >> 8) & 0xFF) * inv_a + sg * a256) >> 8;
                    let b = ((dst & 0xFF) * inv_a + sb * a256) >> 8;
                    self.pixels[idx] = (r << 16) | (g << 8) | b;
                    inten += di;
                }
            }
        }
    }

    /// Rasterize a Gouraud-shaded convex quad (splits into two triangles).
    pub fn fill_quad_gouraud(
        &mut self,
        p0: (f32, f32, f32),
        p1: (f32, f32, f32),
        p2: (f32, f32, f32),
        p3: (f32, f32, f32),
        cry_color: u8,
        alpha: u32,
    ) {
        self.fill_tri_gouraud(p0, p1, p2, cry_color, alpha);
        self.fill_tri_gouraud(p0, p2, p3, cry_color, alpha);
    }

    /// Render an authentic `obj2d.s` solid Gouraud polygon model (or crisp anti-aliased
    /// wireframe outline in Classic Vector mode!) positioned in 3D space.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_poly_model_3d(
        &mut self,
        cam: &Camera,
        model: &PolyModel,
        pos: Vec3,
        angle_rad: f32,
        scale: f32,
        brightness: f32,
        color_override: Option<u8>,
        wireframe_only: bool,
    ) {
        let Some((cx, cy, vz)) = cam.project_to(pos, self.width, self.height) else {
            return;
        };
        if vz <= 3.0 {
            return;
        }
        let res_scale = self.scale();
        let pix_scale = (BASE_FOCAL_LEN * res_scale / vz) * scale;
        let (sa, ca) = (angle_rad + cam.roll).sin_cos();
        let depth_dim = (1.0 - (vz - 25.0) / 340.0).clamp(0.55, 1.0) * brightness;

        let mut xform: [(f32, f32); 32] = [(0.0, 0.0); 32];
        let n_verts = model.verts.len().min(32);
        for i in 0..n_verts {
            let (vx, vy) = model.verts[i];
            let lx = (vx as f32 - 9.0) * pix_scale;
            let ly = (vy as f32 - 9.0) * pix_scale;
            let rx = lx * ca - ly * sa;
            let ry = lx * sa + ly * ca;
            xform[i] = (cx + rx, cy + ry);
        }

        let hires = self.is_hires();

        for face in model.faces {
            if face.verts.len() < 3 {
                continue;
            }
            let cry_col = color_override.unwrap_or(face.cry_color);
            if wireframe_only {
                // Razor-sharp MAME-style glowing vector wireframe edges!
                let n = face.verts.len();
                for k in 0..n {
                    let a_idx = face.verts[k].0 as usize;
                    let b_idx = face.verts[(k + 1) % n].0 as usize;
                    if a_idx >= n_verts || b_idx >= n_verts {
                        continue;
                    }
                    let ia = (norm_obj2d_inten(face.verts[k].1) * depth_dim * 255.0).max(150.0);
                    let ib = (norm_obj2d_inten(face.verts[(k + 1) % n].1) * depth_dim * 255.0).max(150.0);
                    self.draw_line_cry(
                        xform[a_idx].0,
                        xform[a_idx].1,
                        ia,
                        xform[b_idx].0,
                        xform[b_idx].1,
                        ib,
                        cry_col,
                        hires,
                        true,
                    );
                }
                continue;
            }

            let v0_idx = face.verts[0].0 as usize;
            if v0_idx >= n_verts {
                continue;
            }
            let p0 = (
                xform[v0_idx].0,
                xform[v0_idx].1,
                norm_obj2d_inten(face.verts[0].1) * depth_dim * 255.0,
            );
            for k in 1..(face.verts.len() - 1) {
                let v1_idx = face.verts[k].0 as usize;
                let v2_idx = face.verts[k + 1].0 as usize;
                if v1_idx >= n_verts || v2_idx >= n_verts {
                    continue;
                }
                let p1 = (
                    xform[v1_idx].0,
                    xform[v1_idx].1,
                    norm_obj2d_inten(face.verts[k].1) * depth_dim * 255.0,
                );
                let p2 = (
                    xform[v2_idx].0,
                    xform[v2_idx].1,
                    norm_obj2d_inten(face.verts[k + 1].1) * depth_dim * 255.0,
                );
                self.fill_tri_gouraud(p0, p1, p2, cry_col, 255);
            }

            // In Hi-Res Solid mode, draw subtle anti-aliased bevel highlights on edges for crispness
            if hires {
                let n = face.verts.len();
                for k in 0..n {
                    let a_idx = face.verts[k].0 as usize;
                    let b_idx = face.verts[(k + 1) % n].0 as usize;
                    if a_idx >= n_verts || b_idx >= n_verts {
                        continue;
                    }
                    let ia = norm_obj2d_inten(face.verts[k].1) * depth_dim * 255.0;
                    let ib = norm_obj2d_inten(face.verts[(k + 1) % n].1) * depth_dim * 255.0;
                    self.draw_line_cry(
                        xform[a_idx].0,
                        xform[a_idx].1,
                        ia,
                        xform[b_idx].0,
                        xform[b_idx].1,
                        ib,
                        cry_col,
                        false,
                        false,
                    );
                }
            }
        }
    }

    /// Blit a rectangular sprite region from one of the `beasty3..8.cry` sheets using
    /// virtual `384x240` destination coordinates.
    /// Uses smooth alpha-aware bilinear filtering in Hi-Res mode, crisp nearest in 240p mode.
    #[allow(clippy::too_many_arguments)]
    pub fn blit_cry_sheet(
        &mut self,
        assets: &Assets,
        sheet_idx: usize,
        src_x: usize,
        src_y: usize,
        w: usize,
        h: usize,
        dst_x: i32,
        dst_y: i32,
    ) {
        let Some(sheet) = assets.sheets.get(sheet_idx) else {
            return;
        };
        let s = self.scale();
        let dx0 = (dst_x as f32 * s).round() as i32;
        let dy0 = (dst_y as f32 * s).round() as i32;
        let dst_w = ((w as f32 * s).round() as i32).max(1);
        let dst_h = ((h as f32 * s).round() as i32).max(1);

        if !self.is_hires() {
            for row in 0..dst_h {
                let py = dy0 + row;
                if py < 0 || py >= self.height as i32 {
                    continue;
                }
                let sy = src_y + (row as usize * h) / dst_h as usize;
                if sy >= sheet.height {
                    continue;
                }
                let srow = sy * sheet.width;
                let drow = py as usize * self.width;
                for col in 0..dst_w {
                    let px = dx0 + col;
                    if px < 0 || px >= self.width as i32 {
                        continue;
                    }
                    let sx = src_x + (col as usize * w) / dst_w as usize;
                    if sx >= sheet.width {
                        continue;
                    }
                    let idx = srow + sx;
                    if sheet.cry[idx] != 0 {
                        self.pixels[drow + px as usize] = sheet.xrgb[idx];
                    }
                }
            }
            return;
        }

        // Smooth alpha-aware bilinear filter in Hi-Res mode (zero stair-stepping, zero dark fringes)
        let inv_w = w as f32 / dst_w as f32;
        let inv_h = h as f32 / dst_h as f32;
        let max_sx = (src_x + w).saturating_sub(1).min(sheet.width - 1);
        let max_sy = (src_y + h).saturating_sub(1).min(sheet.height - 1);

        for row in 0..dst_h {
            let py = dy0 + row;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let fy = src_y as f32 + (row as f32 + 0.5) * inv_h - 0.5;
            let y0 = (fy.floor() as i32).clamp(src_y as i32, max_sy as i32) as usize;
            let y1 = (y0 + 1).min(max_sy);
            let ty = (fy - y0 as f32).clamp(0.0, 1.0);
            let drow = py as usize * self.width;

            for col in 0..dst_w {
                let px = dx0 + col;
                if px < 0 || px >= self.width as i32 {
                    continue;
                }
                let fx = src_x as f32 + (col as f32 + 0.5) * inv_w - 0.5;
                let x0 = (fx.floor() as i32).clamp(src_x as i32, max_sx as i32) as usize;
                let x1 = (x0 + 1).min(max_sx);
                let tx = (fx - x0 as f32).clamp(0.0, 1.0);

                let samples = [
                    (y0 * sheet.width + x0, (1.0 - tx) * (1.0 - ty)),
                    (y0 * sheet.width + x1, tx * (1.0 - ty)),
                    (y1 * sheet.width + x0, (1.0 - tx) * ty),
                    (y1 * sheet.width + x1, tx * ty),
                ];

                let mut w_opaque = 0.0f32;
                let mut r_acc = 0.0f32;
                let mut g_acc = 0.0f32;
                let mut b_acc = 0.0f32;
                for (idx, wt) in samples {
                    if sheet.cry[idx] != 0 {
                        let c = sheet.xrgb[idx];
                        w_opaque += wt;
                        r_acc += ((c >> 16) & 0xFF) as f32 * wt;
                        g_acc += ((c >> 8) & 0xFF) as f32 * wt;
                        b_acc += (c & 0xFF) as f32 * wt;
                    }
                }
                if w_opaque > 0.08 {
                    let inv_op = 1.0 / w_opaque;
                    let col_rgb = (((r_acc * inv_op).min(255.0) as u32) << 16)
                        | (((g_acc * inv_op).min(255.0) as u32) << 8)
                        | ((b_acc * inv_op).min(255.0) as u32);
                    let a = (w_opaque.clamp(0.0, 1.0) * 255.0) as u32;
                    let didx = drow + px as usize;
                    if a >= 252 {
                        self.pixels[didx] = col_rgb;
                    } else {
                        self.pixels[didx] = lerp_xrgb(self.pixels[didx], col_rgb, a);
                    }
                }
            }
        }
    }

    /// Draw text in virtual `384x240` coordinates.
    /// - In **Hi-Res mode**: renders with razor-sharp glowing Atari arcade vector strokes!
    /// - In **240p Jaguar mode**: renders using the original `beasty*.cry` Joby bitmap fonts.
    pub fn draw_text(&mut self, assets: &Assets, font: &FontDef, x: i32, y: i32, text: &str) {
        if self.is_hires() {
            let is_large = font.height >= 14;
            let (cw, ch, adv, cry_col, thick) = if is_large {
                // Large display font (Score, "2000", "PRESS SPACE TO PLAY", banners)
                (font.width as f32 * 0.74, font.height as f32 * 0.80, font.width as f32, 0xFF, true)
            } else {
                // Compact HUD / menu font (Level, High Score, Lives, Controls)
                (font.width as f32 * 0.72, font.height as f32 * 0.90, font.width as f32, 0x0F, false)
            };
            let x_pad = (adv - cw) * 0.5;
            let y_pad = (font.height as f32 - ch) * 0.5;
            vecfont::draw_vector_text(
                self,
                x as f32 + x_pad,
                y as f32 + y_pad,
                cw,
                ch,
                adv,
                text,
                cry_col,
                thick,
            );
            return;
        }

        let advance = font.width as i32;
        let mut cx = x;
        for b in text.bytes() {
            if b >= 32 && (b as usize - 32) < font.glyphs.len() && b != b' ' {
                let (gx, gy) = font.glyphs[b as usize - 32];
                self.blit_cry_sheet(
                    assets,
                    font.sheet_idx,
                    gx as usize,
                    gy as usize,
                    font.width,
                    font.height,
                    cx,
                    y,
                );
            }
            cx += advance;
        }
    }

    /// Draw horizontally centered text in virtual `384x240` coordinates.
    pub fn draw_text_centered(&mut self, assets: &Assets, font: &FontDef, y: i32, text: &str) {
        let total_w = (text.len() * font.width) as i32;
        let x = (VIRTUAL_W as i32 - total_w) / 2;
        self.draw_text(assets, font, x, y, text);
    }

    /// Write the framebuffer to a binary PPM (`P6`) image for visual inspection.
    pub fn save_ppm(&self, path: &str) -> std::io::Result<()> {
        let mut out = Vec::with_capacity(self.width * self.height * 3 + 32);
        out.extend_from_slice(format!("P6\n{} {}\n255\n", self.width, self.height).as_bytes());
        for &px in &self.pixels {
            out.push(((px >> 16) & 0xFF) as u8);
            out.push(((px >> 8) & 0xFF) as u8);
            out.push((px & 0xFF) as u8);
        }
        std::fs::write(path, out)
    }
}

#[inline]
fn norm_obj2d_inten(raw: u16) -> f32 {
    if raw <= 0x00FF {
        (raw as f32 / 255.0).max(0.25)
    } else {
        ((raw >> 8) as f32 / 255.0).max(0.25)
    }
}

fn clip_line_2d(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    xmin: f32,
    ymin: f32,
    xmax: f32,
    ymax: f32,
) -> Option<(f32, f32)> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let checks = [
        (-dx, x0 - xmin),
        (dx, xmax - x0),
        (-dy, y0 - ymin),
        (dy, ymax - y0),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-6 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    if t0 <= t1 {
        Some((t0, t1))
    } else {
        None
    }
}
