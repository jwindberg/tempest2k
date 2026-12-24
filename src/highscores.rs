//! Persistent Atari Jaguar EEPROM equivalent (`eeprim.s` recreation):
//! - Top-10 High Score table with 3-letter arcade initials (`getinitials`)
//! - Unlocked starting level keys (odd-level progression up to level 99) + Beastly Mode unlock
//! - Persisted Rotary/Spinner calibration settings (for FightBox R5 / custom optical encoders)
//!   and display preferences (`hi_res`, `solid_web`).
//!
//! Saves to standard cross-platform OS user data directory (zero extra dependencies,
//! matching `loderunner` and `bdc`):
//! - Linux:   `$XDG_DATA_HOME/tempest2k/save.json` or `~/.local/share/tempest2k/save.json`
//! - macOS:   `~/Library/Application Support/tempest2k/save.json`
//! - Windows: `%APPDATA%\tempest2k\save.json`

use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoreEntry {
    pub initials: [char; 3],
    pub score: u32,
    pub level: usize,
}

impl ScoreEntry {
    pub fn initials_str(&self) -> String {
        self.initials.iter().collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpinnerMode {
    Off,      // KEYBOARD ONLY
    Toggle,   // HYBRID (R)
    AlwaysOn, // SPINNER (R5)
}

impl SpinnerMode {
    pub fn label(self) -> &'static str {
        match self {
            SpinnerMode::Off => "KEYBOARD ONLY",
            SpinnerMode::Toggle => "HYBRID (R)",
            SpinnerMode::AlwaysOn => "SPINNER (R5)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SpinnerMode::Off => SpinnerMode::Toggle,
            SpinnerMode::Toggle => SpinnerMode::AlwaysOn,
            SpinnerMode::AlwaysOn => SpinnerMode::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SpinnerMode::Off => "off",
            SpinnerMode::Toggle => "toggle",
            SpinnerMode::AlwaysOn => "always_on",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "off" => SpinnerMode::Off,
            "always_on" => SpinnerMode::AlwaysOn,
            _ => SpinnerMode::Toggle,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpinnerAxis {
    X,
    Y,
    Auto,
}

impl SpinnerAxis {
    pub fn label(self) -> &'static str {
        match self {
            SpinnerAxis::X => "X-AXIS",
            SpinnerAxis::Y => "Y-AXIS",
            SpinnerAxis::Auto => "AUTO",
        }
    }

    pub fn next(self) -> Self {
        match self {
            SpinnerAxis::X => SpinnerAxis::Y,
            SpinnerAxis::Y => SpinnerAxis::Auto,
            SpinnerAxis::Auto => SpinnerAxis::X,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SpinnerAxis::X => "x",
            SpinnerAxis::Y => "y",
            SpinnerAxis::Auto => "auto",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "y" => SpinnerAxis::Y,
            "auto" => SpinnerAxis::Auto,
            _ => SpinnerAxis::X,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RotarySettings {
    pub enabled: bool,
    pub mode: SpinnerMode,
    pub axis: SpinnerAxis,
    /// Lanes moved per raw HID optical encoder count (`0.0005..=0.25`, supporting Omron 600–2400 CPR).
    pub sensitivity: f32,
    pub invert: bool,
    /// When true, claw gently centers onto the current lane when the spinner stops.
    pub lane_snap: bool,
}

impl Default for RotarySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: SpinnerMode::Off,
            axis: SpinnerAxis::X,
            sensitivity: 0.025,
            invert: false,
            lane_snap: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EepromData {
    pub scores: Vec<ScoreEntry>,
    pub max_unlocked_level: usize,
    pub beastly_unlocked: bool,
    pub rotary: RotarySettings,
    pub hi_res: bool,
    pub solid_web: bool,
}

impl Default for EepromData {
    fn default() -> Self {
        // Seeded with classic 1994 Llamasoft / Tempest 2000 default high-score initials!
        let defaults = [
            (['Y', 'A', 'K'], 50_000, 16),
            (['J', 'O', 'B'], 40_000, 13),
            (['I', 'A', 'N'], 35_000, 11),
            (['T', '2', 'K'], 30_000, 9),
            (['A', 'T', 'A'], 25_000, 7),
            (['J', 'A', 'G'], 20_000, 5),
            (['L', 'L', 'A'], 15_000, 4),
            (['M', 'A', 'S'], 12_000, 3),
            (['O', 'F', 'T'], 8_000, 2),
            (['Z', 'A', 'P'], 5_000, 1),
        ];
        Self {
            scores: defaults
                .into_iter()
                .map(|(initials, score, level)| ScoreEntry {
                    initials,
                    score,
                    level,
                })
                .collect(),
            max_unlocked_level: 1,
            beastly_unlocked: false,
            rotary: RotarySettings::default(),
            hi_res: true,
            solid_web: true,
        }
    }
}

impl EepromData {
    pub fn top_score(&self) -> u32 {
        self.scores.first().map(|s| s.score).unwrap_or(20_000)
    }

    pub fn qualifies_for_highscore(&self, score: u32) -> bool {
        if score == 0 {
            return false;
        }
        self.scores.len() < 10 || self.scores.last().is_none_or(|last| score > last.score)
    }

    pub fn insert_score(&mut self, initials: [char; 3], score: u32, level: usize) -> usize {
        self.scores.push(ScoreEntry {
            initials,
            score,
            level,
        });
        self.scores.sort_by(|a, b| b.score.cmp(&a.score));
        self.scores.truncate(10);
        self.scores
            .iter()
            .position(|e| e.initials == initials && e.score == score && e.level == level)
            .unwrap_or(0)
    }

    pub fn unlock_level(&mut self, level: usize) {
        // Authentic T2K EEPROM key unlock: remembers highest odd level reached!
        let odd_key = if level <= 1 { 1 } else if level % 2 == 1 { level } else { level - 1 };
        if odd_key > self.max_unlocked_level {
            self.max_unlocked_level = odd_key.min(99);
        }
    }

    pub fn load() -> Self {
        let Some(path) = save_file_path() else {
            return Self::default();
        };
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        Self::from_json(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = save_file_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&path, self.to_json());
    }

    pub fn to_json(&self) -> String {
        let mut s = String::from("{\n");
        s.push_str(&format!("  \"max_unlocked_level\": {},\n", self.max_unlocked_level));
        s.push_str(&format!("  \"beastly_unlocked\": {},\n", self.beastly_unlocked));
        s.push_str(&format!("  \"hi_res\": {},\n", self.hi_res));
        s.push_str(&format!("  \"solid_web\": {},\n", self.solid_web));
        s.push_str(&format!("  \"rotary_enabled\": {},\n", self.rotary.enabled));
        s.push_str(&format!("  \"spinner_mode\": \"{}\",\n", self.rotary.mode.as_str()));
        s.push_str(&format!("  \"spinner_axis\": \"{}\",\n", self.rotary.axis.as_str()));
        s.push_str(&format!("  \"rotary_sensitivity\": {:.5},\n", self.rotary.sensitivity));
        s.push_str(&format!("  \"rotary_invert\": {},\n", self.rotary.invert));
        s.push_str(&format!("  \"rotary_lane_snap\": {},\n", self.rotary.lane_snap));
        s.push_str("  \"scores\": [\n");
        for (i, e) in self.scores.iter().enumerate() {
            let comma = if i + 1 < self.scores.len() { "," } else { "" };
            s.push_str(&format!(
                "    {{\"initials\": \"{}\", \"score\": {}, \"level\": {}}}{}\n",
                e.initials_str(),
                e.score,
                e.level,
                comma
            ));
        }
        s.push_str("  ]\n}\n");
        s
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let mut data = Self::default();
        if let Some(v) = parse_json_u32(text, "max_unlocked_level") {
            data.max_unlocked_level = (v as usize).clamp(1, 99);
        }
        if let Some(v) = parse_json_bool(text, "beastly_unlocked") {
            data.beastly_unlocked = v;
        }
        if let Some(v) = parse_json_bool(text, "hi_res") {
            data.hi_res = v;
        }
        if let Some(v) = parse_json_bool(text, "solid_web") {
            data.solid_web = v;
        }
        if let Some(v) = parse_json_bool(text, "rotary_enabled") {
            data.rotary.enabled = v;
        }
        if let Some(v) = parse_json_str(text, "spinner_mode") {
            data.rotary.mode = SpinnerMode::from_str(v);
            if data.rotary.mode == SpinnerMode::AlwaysOn {
                data.rotary.enabled = true;
            }
        }
        if let Some(v) = parse_json_str(text, "spinner_axis") {
            data.rotary.axis = SpinnerAxis::from_str(v);
        }
        if let Some(v) = parse_json_f32(text, "rotary_sensitivity") {
            data.rotary.sensitivity = v.clamp(0.0005, 0.25);
        }
        if let Some(v) = parse_json_bool(text, "rotary_invert") {
            data.rotary.invert = v;
        }
        if let Some(v) = parse_json_bool(text, "rotary_lane_snap") {
            data.rotary.lane_snap = v;
        }

        // Parse score objects from `"scores": [ ... ]`
        if let Some(arr_start) = text.find("\"scores\"") {
            let sub = &text[arr_start..];
            let mut parsed = Vec::new();
            let mut pos = 0;
            while let Some(open) = sub[pos..].find('{') {
                let start = pos + open;
                let Some(close) = sub[start..].find('}') else {
                    break;
                };
                let obj = &sub[start..=start + close];
                if let (Some(ini), Some(score), Some(level)) = (
                    parse_json_str(obj, "initials"),
                    parse_json_u32(obj, "score"),
                    parse_json_u32(obj, "level"),
                ) {
                    let mut chars = ['A'; 3];
                    for (idx, c) in ini.chars().take(3).enumerate() {
                        chars[idx] = c.to_ascii_uppercase();
                    }
                    parsed.push(ScoreEntry {
                        initials: chars,
                        score,
                        level: (level as usize).clamp(1, 99),
                    });
                }
                pos = start + close + 1;
            }
            if !parsed.is_empty() {
                parsed.sort_by(|a, b| b.score.cmp(&a.score));
                parsed.truncate(10);
                data.scores = parsed;
            }
        }
        Some(data)
    }
}

fn save_file_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return Some(PathBuf::from(appdata).join("tempest2k").join("save.json"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return Some(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("tempest2k")
                    .join("save.json"),
            );
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join("tempest2k").join("save.json"));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return Some(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("tempest2k")
                    .join("save.json"),
            );
        }
    }
    None
}

fn find_value_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{}\"", key);
    let idx = text.find(&needle)?;
    let rest = &text[idx + needle.len()..];
    let colon = rest.find(':')?;
    Some(rest[colon + 1..].trim_start())
}

fn parse_json_u32(text: &str, key: &str) -> Option<u32> {
    let v = find_value_after(text, key)?;
    let digits: String = v.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn parse_json_f32(text: &str, key: &str) -> Option<f32> {
    let v = find_value_after(text, key)?;
    let tok: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    tok.parse().ok()
}

fn parse_json_bool(text: &str, key: &str) -> Option<bool> {
    let v = find_value_after(text, key)?;
    if v.starts_with("true") {
        Some(true)
    } else if v.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn parse_json_str<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let v = find_value_after(text, key)?;
    let rest = v.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}
