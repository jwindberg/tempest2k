//! Runtime asset loader for Tempest 2000 authentic Jaguar CRY sprite sheets and tables.
//!
//! Resolves `assets/` relative to the executable or working directory (matching `loderunner` and `bdc`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::cry::cry16_to_xrgb;

pub const SHEET_WIDTH: usize = 320;

/// A decoded Jaguar CRY sprite sheet (`beasty3..8.cry`), 320 pixels wide.
/// Preserves raw 16-bit CRY words so `0x0000` transparency matches Jaguar Object Processor behavior.
pub struct CrySheet {
    pub width: usize,
    pub height: usize,
    pub cry: Vec<u16>,
    pub xrgb: Vec<u32>,
}

impl CrySheet {
    fn from_bytes(bytes: &[u8]) -> Self {
        let pixel_count = bytes.len() / 2;
        let width = SHEET_WIDTH;
        let height = pixel_count / width;
        let mut cry = Vec::with_capacity(width * height);
        let mut xrgb = Vec::with_capacity(width * height);
        for chunk in bytes.chunks_exact(2).take(width * height) {
            let w = u16::from_be_bytes([chunk[0], chunk[1]]);
            cry.push(w);
            xrgb.push(cry16_to_xrgb(w));
        }
        Self {
            width,
            height,
            cry,
            xrgb,
        }
    }

    fn empty() -> Self {
        Self {
            width: SHEET_WIDTH,
            height: 200,
            cry: vec![0; SHEET_WIDTH * 200],
            xrgb: vec![0; SHEET_WIDTH * 200],
        }
    }
}

pub struct Assets {
    pub assets_dir: PathBuf,
    /// `sheets[0..6]` correspond to `beasty3.cry` (`pic`) through `beasty8.cry` (`pic6`).
    pub sheets: [CrySheet; 6],
}

impl Assets {
    pub fn load() -> Self {
        let assets_dir = find_assets_dir();
        let names = [
            "beasty3.cry",
            "beasty4.cry",
            "beasty5.cry",
            "beasty6.cry",
            "beasty7.cry",
            "beasty8.cry",
        ];
        let sheets = names.map(|name| {
            let p = assets_dir.join("images").join(name);
            match fs::read(&p) {
                Ok(bytes) => CrySheet::from_bytes(&bytes),
                Err(err) => {
                    eprintln!("warning: could not load {}: {}", p.display(), err);
                    CrySheet::empty()
                }
            }
        });
        Self { assets_dir, sheets }
    }
}

fn find_assets_dir() -> PathBuf {
    let candidates = [
        PathBuf::from("assets"),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("assets")))
            .unwrap_or_else(|| PathBuf::from("assets")),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().and_then(|d| d.parent()).map(|d| d.join("Resources/assets")))
            .unwrap_or_else(|| PathBuf::from("assets")),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
    ];
    for c in candidates {
        if c.is_dir() {
            return c;
        }
    }
    PathBuf::from("assets")
}
