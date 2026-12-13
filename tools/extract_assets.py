#!/usr/bin/env python3
"""
Extract authentic Tempest 2000 assets and data tables from reference/tempest2k/src/
into top-level assets/ and src/generated_data.rs.

Leaves reference/ completely untouched.
"""

import os
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REF_SRC = ROOT / "reference" / "tempest2k" / "src"
ASSETS = ROOT / "assets"


def parse_number(tok: str) -> int:
    tok = tok.strip()
    if tok.startswith("-$"):
        return -int(tok[2:], 16)
    if tok.startswith("$"):
        return int(tok[1:], 16)
    return int(tok, 10)


def strip_comment(line: str) -> str:
    # Strip ; comments
    idx = line.find(";")
    if idx != -1:
        line = line[:idx]
    return line.strip()


def extract_webs(yak_lines: list[str]):
    """Parse web1..web37 and raw_webs order from yak.s."""
    webs = {}
    # Find all webN: blocks
    i = 0
    while i < len(yak_lines):
        line = yak_lines[i]
        m = re.match(r"^(web\d+):(.*)", line)
        if m:
            name = m.group(1)
            rest = strip_comment(m.group(2))
            vals = []
            # Collect dc.w lines until next label or blank section with non-dc.w
            def collect_dcw(s: str):
                s = s.strip()
                if s.lower().startswith("dc.w"):
                    body = s[4:].strip()
                    for tok in body.split(","):
                        tok = tok.strip()
                        if tok:
                            vals.append(parse_number(tok))

            collect_dcw(rest)
            i += 1
            while i < len(yak_lines):
                raw = yak_lines[i]
                stripped = strip_comment(raw)
                if not stripped:
                    i += 1
                    continue
                if re.match(r"^[a-zA-Z_][a-zA-Z0-9_]*:", stripped):
                    break
                if stripped.lower().startswith("dc.w"):
                    collect_dcw(stripped)
                    i += 1
                else:
                    break

            # Decode web struct exactly as extrude() in yak.s does:
            # word 0: n_segs (d6 in extrude; extrude reads n_segs+1 (x,y) pairs!)
            # word 1: start_lane (web_firstseg)
            # then (n_segs + 1) pairs of (x, y)
            # then 3 words (6 bytes): extrude reads `move 4(a1),connect` and `lea 6(a1),a1`!
            # Wait: let's verify! In web1:
            # dc.w 11 (n_segs), 5 (firstseg) -> 12 pairs of (x,y) = 24 words, then (-3, 16, 0) = 3 words!
            # Word at offset 4 bytes (index 2 of those 3 words) is connect!
            # Then orientation table (n_lanes words, where n_lanes = n_segs + (1 if connect else 0))
            # Wait: let's check both open and closed webs!
            n_segs = vals[0]
            start_lane = vals[1]
            idx = 2
            pts = []
            for _ in range(n_segs + 1):
                pts.append((vals[idx], vals[idx + 1]))
                idx += 2
            # Next 3 words: extra_x, extra_y, connect
            # Wait: in extrude:
            #   dbra d6,xweb runs (n_segs + 1) times, EXCEPT on the last iteration (d6 == 0)
            #   `tst d6; beq lastpoint` branches BEFORE dbra, so it still read (n_segs + 1) pairs!
            #   Then `move 4(a1),connect` reads word at idx+2, and `lea 6(a1),a1` advances 3 words.
            # Wait: let's check closed webs like web5 or web11!
            extra0 = vals[idx]
            extra1 = vals[idx + 1]
            connect_val = vals[idx + 2]
            idx += 3
            connected = connect_val != 0
            n_lanes = n_segs + (1 if connected else 0)
            # Orientation table has n_lanes entries (or n_segs if open? Let's pad/read safely)
            orients = []
            for k in range(n_lanes):
                if idx + k < len(vals):
                    orients.append(vals[idx + k])
                else:
                    orients.append(0)
            webs[name] = {
                "name": name,
                "n_segs": n_segs,
                "n_lanes": n_lanes,
                "start_lane": start_lane,
                "connected": connected,
                "points": pts,
                "orients": orients,
                "raw_len": len(vals),
            }
        else:
            i += 1

    # Also parse raw_webs order (48 entries!)
    raw_order = []
    in_raw = False
    for line in yak_lines:
        if line.startswith("raw_webs:"):
            in_raw = True
            continue
        if in_raw:
            s = strip_comment(line)
            if not s:
                continue
            if s.lower().startswith("dc.l"):
                body = s[4:].strip()
                for tok in body.split(","):
                    tok = tok.strip()
                    if tok == "0":
                        in_raw = False
                        break
                    if tok:
                        raw_order.append(tok)
            else:
                break

    return webs, raw_order


def extract_waves(yak_lines: list[str]):
    """Parse _nw1.._nw100 and _tm1.._tm16 wave scripts from yak.s."""
    wave_defs = {}
    i = 0
    while i < len(yak_lines):
        m = re.match(r"^(_(?:nw|tm)\d+):(.*)", yak_lines[i])
        if m:
            name = m.group(1)
            rest = strip_comment(m.group(2))
            vals = []

            def collect_dcw(s: str):
                s = s.strip()
                if s.lower().startswith("dc.w"):
                    for tok in s[4:].split(","):
                        tok = tok.strip()
                        if tok:
                            vals.append(parse_number(tok))

            collect_dcw(rest)
            i += 1
            while i < len(yak_lines):
                s = strip_comment(yak_lines[i])
                if not s:
                    i += 1
                    continue
                if re.match(r"^[a-zA-Z_][a-zA-Z0-9_]*:", s):
                    break
                if s.lower().startswith("dc.w"):
                    collect_dcw(s)
                    i += 1
                else:
                    break

            # Format of a wave definition:
            # First word: duration (in wave ticks / seconds-ish)
            # Then either:
            #   (max_time, enemy_init_idx) if first != 0 and first != -1
            #   (0, max_time, enemy_init_idx) if first == 0
            #   -1 terminator
            duration = vals[0] if vals else 30
            spawners = []
            k = 1
            while k < len(vals):
                v = vals[k]
                if v == -1:
                    break
                if v == 0:
                    if k + 2 < len(vals):
                        spawners.append((vals[k + 1], vals[k + 2], True))
                    k += 3
                else:
                    if k + 1 < len(vals):
                        spawners.append((v, vals[k + 1], False))
                    k += 2
            wave_defs[name] = {"duration": duration, "spawners": spawners}
        else:
            i += 1
    return wave_defs


def extract_font(path: Path):
    """Parse afont.s / bfont.s / cfont.s glyph coordinates (y<<16 | x)."""
    lines = path.read_text(errors="replace").splitlines()
    vals = []
    sheet = None
    for line in lines:
        s = strip_comment(line)
        if not s:
            continue
        if s.lower().startswith("dc.l"):
            tok = s[4:].strip()
            if tok in ("pic", "pic2", "pic3", "pic4", "pic5", "pic6"):
                sheet = tok
            else:
                for t in tok.split(","):
                    t = t.strip()
                    if t:
                        vals.append(parse_number(t))
    size_word = vals[0]
    height = (size_word >> 16) & 0xFFFF
    width = size_word & 0xFFFF
    glyphs = []
    for entry in vals[1:97]:  # ASCII 32..127 (96 chars)
        gy = (entry >> 16) & 0xFFFF
        gx = entry & 0xFFFF
        glyphs.append((gx, gy))
    return sheet, width, height, glyphs


def extract_obj2d_models(obj2d_path: Path):
    """Extract solid 2D/3D Gouraud polygon models from obj2d.s."""
    lines = obj2d_path.read_text(errors="replace").splitlines()
    # Map label -> list of (directive, values)
    blocks = []
    cur_label = None
    cur_items = []
    for line in lines:
        m = re.match(r"^([a-zA-Z_][a-zA-Z0-9_]*):(.*)", line)
        if m:
            if cur_label is not None:
                blocks.append((cur_label, cur_items))
            cur_label = m.group(1)
            cur_items = []
            rest = strip_comment(m.group(2))
            if rest:
                cur_items.append(rest)
        else:
            s = strip_comment(line)
            if s and cur_label is not None:
                cur_items.append(s)
    if cur_label is not None:
        blocks.append((cur_label, cur_items))

    # Parse polygon objects: label with `dc.l N` faces followed by vertex list (either inline after N faces or next block)
    models = {}
    for idx, (label, items) in enumerate(blocks):
        if not items:
            continue
        if items[0].lower().startswith("dc.l"):
            n_faces = parse_number(items[0][4:].split(",")[0])
            # Flatten all dc.w words in this block
            words = []
            for it in items[1:]:
                if it.lower().startswith("dc.w"):
                    for tok in it[4:].split(","):
                        tok = tok.strip()
                        if tok:
                            words.append(parse_number(tok))
            faces = []
            wpos = 0
            for _ in range(n_faces):
                if wpos >= len(words):
                    break
                color = words[wpos]
                wpos += 1
                fverts = []
                while wpos < len(words):
                    # Check if this word is the 0 terminator (only after at least 3 verts)
                    if words[wpos] == 0 and len(fverts) >= 3:
                        # Peek: if next word looks like an intensity (>= 0x1000) AND we aren't at end,
                        # wait: could vertex 0 appear as the 4th vertex? Check if words[wpos+1] is intensity
                        # In obj2d.s, faces are triangles (3 verts) or quads (4 verts), intensities are $4000..$ffff
                        if wpos + 1 < len(words) and (words[wpos + 1] & 0xFFFF) >= 0x2000 and len(fverts) < 4:
                            # Wait: could the next face's color be >= 0x2000? NO! Face colors are 0..255 ($00..$ff)!
                            fverts.append((words[wpos], words[wpos + 1]))
                            wpos += 2
                            continue
                        wpos += 1
                        break
                    if wpos + 1 < len(words):
                        fverts.append((words[wpos], words[wpos + 1]))
                        wpos += 2
                    else:
                        wpos += 1
                        break
                if len(fverts) >= 3:
                    faces.append((color, fverts))

            # Remaining words in this block are inline vertices (like sclaw0..7),
            # otherwise vertices come from the next dc.w-only block!
            verts = []
            rem = words[wpos:]
            if len(rem) >= 6:
                for k in range(0, len(rem) - 1, 2):
                    verts.append((rem[k], rem[k + 1]))
            elif idx + 1 < len(blocks):
                nlabel, nitems = blocks[idx + 1]
                if nitems and nitems[0].lower().startswith("dc.w"):
                    vnums = []
                    for it in nitems:
                        if it.lower().startswith("dc.w"):
                            for tok in it[4:].split(","):
                                tok = tok.strip()
                                if tok:
                                    vnums.append(parse_number(tok))
                    for k in range(0, len(vnums) - 1, 2):
                        verts.append((vnums[k], vnums[k + 1]))
            models[label] = {"faces": faces, "verts": verts}

    return models


def copy_assets():
    """Copy authentic binary assets from reference/tempest2k/src/ to assets/."""
    (ASSETS / "images").mkdir(parents=True, exist_ok=True)
    (ASSETS / "dat").mkdir(parents=True, exist_ok=True)
    (ASSETS / "sounds" / "samples").mkdir(parents=True, exist_ok=True)

    for img in [
        "beasty3.cry",
        "beasty4.cry",
        "beasty5.cry",
        "beasty6.cry",
        "beasty7.cry",
        "beasty8.cry",
    ]:
        shutil.copy2(REF_SRC / "images" / img, ASSETS / "images" / img)

    for dat in [
        "afont.dat",
        "bfont.dat",
        "cfont.dat",
        "digits.dat",
        "moomoo.dat",
        "obj2d.dat",
        "rantab.dat",
        "sines.dat",
    ]:
        shutil.copy2(REF_SRC / "dat" / dat, ASSETS / "dat" / dat)

    for mod in (REF_SRC / "sounds").glob("*.mod"):
        shutil.copy2(mod, ASSETS / "sounds" / mod.name)

    for smp in (REF_SRC / "sounds" / "samples").iterdir():
        if smp.is_file():
            shutil.copy2(smp, ASSETS / "sounds" / "samples" / smp.name)

    shutil.copy2(
        REF_SRC / "incbin" / "sound_samples_table.bin",
        ASSETS / "sounds" / "sound_samples_table.bin",
    )


def main():
    copy_assets()

    yak_lines = (REF_SRC / "yak.s").read_text(errors="replace").splitlines()
    webs, raw_order = extract_webs(yak_lines)
    wave_defs = extract_waves(yak_lines)
    afont = extract_font(REF_SRC / "afont.s")
    bfont = extract_font(REF_SRC / "bfont.s")
    cfont = extract_font(REF_SRC / "cfont.s")
    models = extract_obj2d_models(REF_SRC / "obj2d.s")

    print(f"Extracted {len(webs)} webs, {len(raw_order)} raw_webs entries")
    print(f"Extracted {len(wave_defs)} wave scripts")
    print(f"Extracted {len(models)} obj2d solid models")

    # Verify closed/open webs look sane
    for wname in ["web1", "web2", "web5", "web11", "web16", "web27", "web37"]:
        w = webs[wname]
        print(
            f"  {wname}: n_lanes={w['n_lanes']} connected={w['connected']} start={w['start_lane']} pts={len(w['points'])} orients={len(w['orients'])}"
        )

    # Generate src/generated_data.rs
    out = []
    out.append("// Auto-generated by tools/extract_assets.py from Tempest 2000 reference source.")
    out.append("// Do not edit by hand; re-run tools/extract_assets.py to regenerate.")
    out.append("#![allow(dead_code)]")
    out.append("")
    out.append("#[derive(Clone, Copy, Debug)]")
    out.append("pub struct WebDef {")
    out.append("    pub name: &'static str,")
    out.append("    pub start_lane: usize,")
    out.append("    pub connected: bool,")
    out.append("    pub points: &'static [(i16, i16)],")
    out.append("    pub orients: &'static [i16],")
    out.append("}")
    out.append("")

    # Emit each web in raw_order (48 level slots, mapped cleanly)
    unique_names = sorted(webs.keys(), key=lambda s: int(s[3:]))
    for wname in unique_names:
        w = webs[wname]
        pts_str = ", ".join(f"({x}, {y})" for x, y in w["points"])
        ori_str = ", ".join(str(o) for o in w["orients"])
        const_name = wname.upper()
        out.append(f"pub const {const_name}: WebDef = WebDef {{")
        out.append(f'    name: "{wname}",')
        out.append(f"    start_lane: {w['start_lane']},")
        out.append(f"    connected: {'true' if w['connected'] else 'false'},")
        out.append(f"    points: &[{pts_str}],")
        out.append(f"    orients: &[{ori_str}],")
        out.append("};")
        out.append("")

    order_refs = ", ".join(f"&{n.upper()}" for n in raw_order)
    out.append(f"pub const RAW_WEBS: &[&WebDef] = &[{order_refs}];")
    out.append("")

    # Emit wave scripts (_nw1.._nw100)
    out.append("#[derive(Clone, Copy, Debug)]")
    out.append("pub struct WaveSpawner {")
    out.append("    pub interval: u16,")
    out.append("    pub enemy_kind: u8,")
    out.append("    pub delayed: bool,")
    out.append("}")
    out.append("")
    out.append("#[derive(Clone, Copy, Debug)]")
    out.append("pub struct WaveDef {")
    out.append("    pub duration: u16,")
    out.append("    pub spawners: &'static [WaveSpawner],")
    out.append("}")
    out.append("")

    nw_names = [f"_nw{i}" for i in range(1, 101) if f"_nw{i}" in wave_defs]
    out.append("pub const WAVES_T2K: &[WaveDef] = &[")
    for name in nw_names:
        wd = wave_defs[name]
        sp = ", ".join(
            f"WaveSpawner {{ interval: {max(1, iv)}, enemy_kind: {ek}, delayed: {'true' if dl else 'false'} }}"
            for iv, ek, dl in wd["spawners"]
        )
        out.append(f"    WaveDef {{ duration: {max(10, wd['duration'])}, spawners: &[{sp}] }},")
    out.append("];")
    out.append("")

    tm_names = [f"_tm{i}" for i in range(1, 17) if f"_tm{i}" in wave_defs]
    out.append("pub const WAVES_TRAD: &[WaveDef] = &[")
    for name in tm_names:
        wd = wave_defs[name]
        sp = ", ".join(
            f"WaveSpawner {{ interval: {max(1, iv)}, enemy_kind: {ek}, delayed: {'true' if dl else 'false'} }}"
            for iv, ek, dl in wd["spawners"]
        )
        out.append(f"    WaveDef {{ duration: {max(10, wd['duration'])}, spawners: &[{sp}] }},")
    out.append("];")
    out.append("")

    # Emit font glyph tables
    out.append("#[derive(Clone, Copy, Debug)]")
    out.append("pub struct FontDef {")
    out.append("    pub sheet_idx: usize,")
    out.append("    pub width: usize,")
    out.append("    pub height: usize,")
    out.append("    pub glyphs: &'static [(u16, u16)],")
    out.append("}")
    out.append("")
    sheet_map = {"pic": 0, "pic2": 1, "pic3": 2, "pic4": 3, "pic5": 4, "pic6": 5}
    for fname, (sheet, fw, fh, glyphs) in [("AFONT", afont), ("BFONT", bfont), ("CFONT", cfont)]:
        gstr = ", ".join(f"({gx}, {gy})" for gx, gy in glyphs)
        out.append(f"pub const {fname}: FontDef = FontDef {{")
        out.append(f"    sheet_idx: {sheet_map[sheet]},")
        out.append(f"    width: {fw},")
        out.append(f"    height: {fh},")
        out.append(f"    glyphs: &[{gstr}],")
        out.append("};")
        out.append("")

    # Emit selected solid 2D polygon models from obj2d.s
    out.append("#[derive(Clone, Copy, Debug)]")
    out.append("pub struct PolyFace {")
    out.append("    pub cry_color: u8,")
    out.append("    pub verts: &'static [(u8, u16)],")
    out.append("}")
    out.append("")
    out.append("#[derive(Clone, Copy, Debug)]")
    out.append("pub struct PolyModel {")
    out.append("    pub verts: &'static [(i16, i16)],")
    out.append("    pub faces: &'static [PolyFace],")
    out.append("}")
    out.append("")

    selected_models = [
        "s_flipper",
        "blueflipper",
        "s_flip1",
        "s_flip2",
        "s_fliptank",
        "s_fliptank2",
        "fbpiece1",
        "fbpiece2",
        "spuls1",
        "spuls2",
        "spuls3",
        "spuls4",
        "spuls5",
        "spuls6",
        "pshot",
        "pwrlaser",
        "arr",
        "dchev",
        "epyr",
        "hornm1",
        "hornm2",
        "hornm3",
        "adroid",
        "mirr",
        "sclaw0",
        "sclaw1",
        "sclaw2",
        "sclaw3",
        "sclaw4",
        "sclaw5",
        "sclaw6",
        "sclaw7",
        "gsclaw0",
        "gsclaw1",
        "gsclaw2",
        "gsclaw3",
        "gsclaw4",
        "gsclaw5",
        "gsclaw6",
        "gsclaw7",
    ]
    for mname in selected_models:
        if mname not in models:
            continue
        m = models[mname]
        if not m["verts"] or not m["faces"]:
            continue
        vstr = ", ".join(f"({vx}, {vy})" for vx, vy in m["verts"])
        fstrs = []
        for col, fverts in m["faces"]:
            fvstr = ", ".join(f"({vi}, 0x{inten & 0xFFFF:04x})" for vi, inten in fverts)
            fstrs.append(f"PolyFace {{ cry_color: 0x{col & 0xFF:02x}, verts: &[{fvstr}] }}")
        out.append(f"pub const MODEL_{mname.upper()}: PolyModel = PolyModel {{")
        out.append(f"    verts: &[{vstr}],")
        out.append(f"    faces: &[{', '.join(fstrs)}],")
        out.append("};")
        out.append("")

    dest = ROOT / "src" / "generated_data.rs"
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text("\n".join(out) + "\n")
    print(f"Wrote {dest} ({len(out)} lines)")


if __name__ == "__main__":
    main()
