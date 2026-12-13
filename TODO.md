# Tempest 2000 (Rust) — Feature Parity & Spinner Roadmap TODO

Tracks completed milestones and remaining work to reach full 1994 Atari Jaguar Tempest 2000 fidelity plus custom FightBox R5 arcade spinner tuning & packaging.

---

## Phase 1 — Foundation & Playable Core (Completed)
- [x] Project scaffold (`winit 0.30` + `softbuffer 0.4` + `cpal 0.15`), `.gitignore` excluding `reference/`.
- [x] Asset extractor (`tools/extract_assets.py`) extracting all 37 web geometries (`48` `raw_webs` slots), 100 T2K + 16 Traditional wave scripts, Joby bitmap fonts (`AFONT`/`BFONT`/`CFONT`), solid polygon models (`obj2d.s`), and copying `beasty3..8.cry`, `.mod` tracks, and PCM SFX into `assets/`.
- [x] Official Atari Jaguar 16-bit CRY (`CCCC RRRR YYYY YYYY`) → XRGB8888 lookup renderer (`src/cry.rs`, `src/video.rs`).
- [x] Core gameplay loop: all 37 webs / 99 levels, authentic 8-pose walking claw (`sclaw0..7` / `gsclaw0..7`), firing, Particle Laser, Jump, AI Droid, 2-stage Superzapper, Warp Tokens, all core enemies, and lethal-spike hyperspace warp exit.
- [x] Native rotary/spinner input hook (`DeviceEvent::MouseMotion` → `rot_cum` direct lane delta, toggleable with `R`, sensitivity `[` / `]`).

---

## Phase 2 — Authentic Audio (`cpal` Mixer, 7 MOD Tracks, 30 PCM SFX) (Completed)
- [x] Native 4-channel ProTracker `.mod` player (`src/modplayer.rs`) playing all 7 original Jaguar soundtracks (`tune1`, `tune3`, `tune5`, `tune7`, `tune12`, `tune13`, `rave4`) with authentic `webtunes` mapping + live track-cycle (`T`).
- [x] Real-time `cpal` stereo mixer (`src/audio.rs`) loading all 30 original signed 8-bit PCM SFX & double-tracked detuned voice clips (`"EXCELLENT!"`, `"SUPERZAPPER RECHARGE!"`, `"YES!"`, `"1UP!"`, scream) with stereo lane panning, mute (`M`), and music toggle (`N`).

---

## Phase 3 — Sharp Hi-Res Rendering, Visual Fidelity, Bonus Stages, Modes & EEPROM (Completed)
- [x] **Sharp Hi-Res Native Renderer (`H` toggle) & Arcade Vector Font (`src/vecfont.rs`):**
  - [x] Adaptive native window-resolution rendering (`1152×720` up to `1920×1200`) with Xiaolin Wu anti-aliased lines, additive CRT phosphor glow, fast scanline Gouraud rasterizer, glowing Classic Vector wireframes (`V`), alpha-aware bilinear `TEMPEST` logo, and razor-sharp Atari QuadraScan vector stroke HUD font (while preserving authentic 240p Joby bitmap fonts when toggled via `H`).
- [x] **Gameplay & Visual Polish:**
  - [x] Faster authentic power-up drop pacing (~every 4 kills), glowing `pring` energy rings around capsules & explosions, victory fireworks (`make_fw`), and `"JUMP: CATCH POWERUP!"` HUD hint.
  - [x] Flipper 180° rail-tumbling flip arcs (`run_flipper`) and authentic **Claw Capture** (`go_downc`/`go_downf` — rapid-fire or Superzap to break free before hitting the deep end!).
  - [x] **Mirror** enemy (`MODEL_MIRR`, pushes back & reflects shots straight down your lane!) and hostile **Enemy AI Droid**.
  - [x] Authentic **Melt-O-Vision** (`fade`/`pmfade`) psychedelic screen-melt feedback transitions.
- [x] **All 3 Bonus Rounds (`src/bonus.rs`, playing `tune3.mod` Reggaedelia):**
  - [x] Bonus 1: **Ring Tunnel** (`ox.gas` 3D hoops with rotary/keyboard steering).
  - [x] Bonus 2: **Starplane** (`donky.gas` neon perspective grid + `beasty6.cry` psychedelic sky swirl).
  - [x] Bonus 3: **Melt-O-Vision Warp** (psychedelic Melt-O-Vision warp gates + `+5` level warp skip).
- [x] **Game Modes & Attract Demo:**
  - [x] **Tempest 2000**, **Traditional (1981)** (16 authentic `_tm1.._tm16` waves), **Tempest Plus** (permanent AI Droid), **Tempest Duel (2P / AI)**, and unlockable **Beastly Mode** (`Tab` on Title).
  - [x] Live **Attract / Demo Mode** (`auto` AI launches automatically after 12 seconds idle on Title).
- [x] **EEPROM Persistence & High Scores (`src/highscores.rs`):**
  - [x] Persistent Top-10 High Score table (`F1`), 3-letter initial entry (`getinitials`), unlocked odd-level starting keys, and persisted display & rotary settings saved to OS user data dir (`save.json`).
- [x] **Interactive Rotary / Spinner Calibration Screen (`F2`, matching `rotset`):**
  - [x] Live raw pulse counter (`PULSES`, `LAST DX`, estimated pulses/rev), live animated walking-claw web preview, sensitivity, invert (`I`), lane-snap toggle (`S`), and instant save to `save.json`.

---

## Phase 4 — Physical FightBox R5 Spinner Tuning & Cross-Platform Packaging
- [ ] **FightBox R5 Hardware Verification & Fine-Tuning (once controller arrives):**
  - [ ] Measure exact raw pulses/revolution of the FightBox R5 optical dial in `F2` Rotary Calibration and set a tuned FightBox R5 preset.
  - [ ] Verify all FightBox R5 arcade pushbuttons (Mouse Left/Right/Middle already bound to Fire/Jump/Superzapper; add USB HID gamepad/evdev button mapping if extra buttons report as joystick buttons).
- [ ] **Cross-Platform Packaging (matching `loderunner` & `bdc`):**
  - [ ] `tools/install.sh`, `tools/install.ps1`, `tools/install_desktop.sh`, `tools/make_mac_app.sh` and `packaging/` icons + `.desktop` / macOS `.app` bundle metadata.
