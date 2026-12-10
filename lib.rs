use std::sync::{Mutex, atomic::{AtomicBool, Ordering}};
use mod_api::{self, ClientHost, CrosshairTarget, GuiRenderPostEvent, Hooks, HostSide, KeyRegistration, LevelTickPostEvent, Registrar, RegistrationContext};

#[derive(Clone)]
struct Info {
    id: u32,
    hp: f32,
    max: f32,
    trail: f32,
    name: String,
    blink: u8,
    linger: u8,
}

static WANTED: Mutex<Option<u32>> = Mutex::new(None);
static INFO: Mutex<Option<Info>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(true);
static WAS_DOWN: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Mod;

fn format_name(raw: &str) -> String {
    let base = raw.split(':').last().unwrap_or(raw);
    base.split('_').filter(|w| !w.is_empty()).map(|w| {
        let mut c = w.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    }).collect::<Vec<_>>().join(" ")
}

fn scale_alpha(argb: u32, alpha_scale: f32) -> u32 {
    let base_a = ((argb >> 24) & 0xFF) as f32 / 255.0;
    let a = (base_a * alpha_scale.clamp(0.0, 1.0) * 255.0).round() as u32;
    (a << 24) | (argb & 0x00FF_FFFF)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)).round() as u8
}

fn lerp_rgb(c1: u32, c2: u32, t: f32) -> u32 {
    let r = lerp_u8(((c1 >> 16) & 0xFF) as u8, ((c2 >> 16) & 0xFF) as u8, t);
    let g = lerp_u8(((c1 >> 8) & 0xFF) as u8, ((c2 >> 8) & 0xFF) as u8, t);
    let b = lerp_u8((c1 & 0xFF) as u8, (c2 & 0xFF) as u8, t);
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

fn bar_palette(frac: f32) -> (u32, u32, u32, u32, u32) {
    let f = frac.clamp(0.0, 1.0);
    if f >= 0.5 {
        let t = (f - 0.5) * 2.0;
        (
            lerp_rgb(0xFF_E6_B8_19, 0xFF_3E_F0_28, t),
            lerp_rgb(0xFF_96_6A_06, 0xFF_16_A8_12, t),
            lerp_rgb(0xFF_FF_E8_85, 0xFF_9C_FF_7A, t),
            lerp_rgb(0xFF_36_27_06, 0xFF_14_3D_14, t),
            lerp_rgb(0xFF_1C_13_03, 0xFF_0B_24_0B, t),
        )
    } else {
        let t = f * 2.0;
        (
            lerp_rgb(0xFF_C4_12_1C, 0xFF_E6_B8_19, t),
            lerp_rgb(0xFF_6E_05_0B, 0xFF_96_6A_06, t),
            lerp_rgb(0xFF_FF_7A_85, 0xFF_FF_E8_85, t),
            lerp_rgb(0xFF_2E_04_08, 0xFF_36_27_06, t),
            lerp_rgb(0xFF_17_02_04, 0xFF_1C_13_03, t),
        )
    }
}

fn draw_bracket(event: &mut GuiRenderPostEvent<'_>, x: f32, y: f32, w: f32, h: f32, fade: f32) {
    event.batch.fill([x, y, w, h], scale_alpha(0xFF10_1215, fade));
    event.batch.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], scale_alpha(0xFF62_6872, fade));
    event.batch.fill([x + 1.0, y + 1.0, 1.0, 1.0], scale_alpha(0xFF1C_1F24, fade));
    event.batch.fill([x + w - 2.0, y + 1.0, 1.0, 1.0], scale_alpha(0xFF1C_1F24, fade));
    event.batch.fill([x + 1.0, y + h - 2.0, 1.0, 1.0], scale_alpha(0xFF1C_1F24, fade));
    event.batch.fill([x + w - 2.0, y + h - 2.0, 1.0, 1.0], scale_alpha(0xFF1C_1F24, fade));
}

fn draw_skull_heart(event: &mut GuiRenderPostEvent<'_>, ox: f32, oy: f32, red_flash: bool, fade: f32) {
    const SPRITE: [&[u8; 9]; 8] = [
        &[0,1,1,0,0,0,1,1,0], &[1,3,2,1,0,1,3,2,1], &[1,2,1,2,1,2,1,2,1], &[1,2,1,2,2,2,1,2,1],
        &[0,1,2,2,1,2,2,1,0], &[0,0,1,2,2,2,1,0,0], &[0,0,0,1,2,1,0,0,0], &[0,0,0,0,1,0,0,0,0],
    ];
    for (ry, row) in SPRITE.iter().enumerate() {
        for (rx, &px) in row.iter().enumerate() {
            let col = if red_flash {
                match px { 1 => 0xFF28_0606, 2 => 0xFFFF_2424, 3 => 0xFFFF_9E9E, _ => continue }
            } else {
                match px { 1 => 0xFF0C_1A0C, 2 => 0xFF28_C81E, 3 => 0xFF7A_FF5C, _ => continue }
            };
            event.batch.fill([ox + rx as f32, oy + ry as f32, 1.0, 1.0], scale_alpha(col, fade));
        }
    }
}

fn mini_glyph(ch: char) -> Option<[&'static str; 5]> {
    match ch.to_ascii_uppercase() {
        '0' => Some(["111", "101", "101", "101", "111"]),
        '1' => Some(["010", "110", "010", "010", "111"]),
        '2' => Some(["111", "001", "111", "100", "111"]),
        '3' => Some(["111", "001", "111", "001", "111"]),
        '4' => Some(["101", "101", "111", "001", "001"]),
        '5' => Some(["111", "100", "111", "001", "111"]),
        '6' => Some(["111", "100", "111", "101", "111"]),
        '7' => Some(["111", "001", "010", "010", "010"]),
        '8' => Some(["111", "101", "111", "101", "111"]),
        '9' => Some(["111", "101", "111", "001", "111"]),
        '/' => Some(["001", "001", "010", "100", "100"]),
        '-' => Some(["000", "000", "111", "000", "000"]),
        'A' => Some(["010", "101", "111", "101", "101"]),
        'B' => Some(["110", "101", "110", "101", "110"]),
        'C' => Some(["111", "100", "100", "100", "111"]),
        'D' => Some(["110", "101", "101", "101", "110"]),
        'E' => Some(["111", "100", "110", "100", "111"]),
        'F' => Some(["111", "100", "110", "100", "100"]),
        'G' => Some(["111", "100", "101", "101", "111"]),
        'H' => Some(["101", "101", "111", "101", "101"]),
        'I' => Some(["111", "010", "010", "010", "111"]),
        'J' => Some(["001", "001", "001", "101", "111"]),
        'K' => Some(["101", "101", "110", "101", "101"]),
        'L' => Some(["100", "100", "100", "100", "111"]),
        'M' => Some(["101", "111", "111", "101", "101"]),
        'N' => Some(["101", "111", "111", "101", "101"]),
        'O' => Some(["111", "101", "101", "101", "111"]),
        'P' => Some(["111", "101", "111", "100", "100"]),
        'Q' => Some(["111", "101", "101", "111", "001"]),
        'R' => Some(["110", "101", "110", "101", "101"]),
        'S' => Some(["111", "100", "111", "001", "111"]),
        'T' => Some(["111", "010", "010", "010", "010"]),
        'U' => Some(["101", "101", "101", "101", "111"]),
        'V' => Some(["101", "101", "101", "101", "010"]),
        'W' => Some(["101", "101", "111", "111", "101"]),
        'X' => Some(["101", "101", "010", "101", "101"]),
        'Y' => Some(["101", "101", "010", "010", "010"]),
        'Z' => Some(["111", "001", "010", "100", "111"]),
        ' ' => Some(["000", "000", "000", "000", "000"]),
        _ => None,
    }
}

fn mini_text_width_scaled(s: &str, scale: f32) -> f32 {
    if s.is_empty() { return 0.0; }
    ((s.chars().count() as f32) * 4.0 - 1.0) * scale
}

fn draw_mini_text_scaled(event: &mut GuiRenderPostEvent<'_>, s: &str, cx: f32, cy: f32, scale: f32, fade: f32) {
    let start_x = (cx - mini_text_width_scaled(s, scale) / 2.0).floor();
    let mut pen_x = start_x;
    let step = 4.0 * scale;
    for ch in s.chars() {
        if let Some(rows) = mini_glyph(ch) {
            for (ry, row) in rows.iter().enumerate() {
                for (rx, b) in row.bytes().enumerate() {
                    if b == b'1' {
                        let px = pen_x + rx as f32 * scale;
                        let py = cy + ry as f32 * scale;
                        let w = scale;
                        let h = scale;
                        event.batch.fill([px + 1.0, py + 1.0, w, h], scale_alpha(0xCC09_0B0E, fade));
                        event.batch.fill([px, py, w, h], scale_alpha(0xFFFF_FFFF, fade));
                    }
                }
            }
        }
        pen_x += step;
    }
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        r.register_key_mapping(KeyRegistration::new("HUD", "key.keyboard.backslash"));
    }

    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        let menu_open = host.current_screen().is_some() || host.observed_screen_id().is_some();
        if event.gui_hidden || menu_open {
            WAS_DOWN.store(false, Ordering::Relaxed);
            *WANTED.lock().unwrap() = None;
            return;
        }

        let down = host
            .mod_key("hp_bar", "HUD")
            .map(|(key, _)| !key.is_empty() && key != "key.keyboard.unknown" && host.is_key_down(&key))
            .unwrap_or(false);

        if down && !WAS_DOWN.swap(true, Ordering::Relaxed) {
            ENABLED.fetch_xor(true, Ordering::Relaxed);
        } else if !down {
            WAS_DOWN.store(false, Ordering::Relaxed);
        }
        if !ENABLED.load(Ordering::Relaxed) {
            *WANTED.lock().unwrap() = None;
            return;
        }

        let hovered = match host.crosshair_target() {
            Some(CrosshairTarget::Entity { entity, .. }) => Some(entity.id()),
            _ => None,
        };
        *WANTED.lock().unwrap() = hovered;

        let info_opt = INFO.lock().unwrap().clone();
        let Some(i) = info_opt.filter(|item| {
            hovered == Some(item.id) || (hovered.is_none() && item.linger > 0)
        }) else { return };
        if i.max <= 0.0 { return; }

        let fade = if hovered.is_none() && i.linger < 6 {
            (i.linger as f32 / 6.0).clamp(0.0, 1.0)
        } else {
            1.0
        };

        let [sw, _] = event.batch.size();
        let frac = (i.hp / i.max).clamp(0.0, 1.0);
        let trail_frac = (i.trail / i.max).clamp(frac, 1.0);

        let (segs, seg_w, seg_gap, bar_h) = (24usize, 3.0, 1.0, 8.0);
        let bar_w = (segs as f32) * seg_w + ((segs - 1) as f32) * seg_gap;
        let (icon_w, div_w, inner_h) = (11.0, 2.0, 10.0);
        let (total_w, total_h) = (1.0 + icon_w + div_w + bar_w + 1.0, inner_h + 2.0);
        let (x, y) = (((sw - total_w) / 2.0).floor(), 29.0);

        draw_mini_text_scaled(event, &i.name, sw / 2.0, y - 15.0, 1.896, fade);

        event.batch.fill([x, y, total_w, total_h], scale_alpha(0xFF0E_1013, fade));
        event.batch.fill([x + 1.0, y, total_w - 2.0, 1.0], scale_alpha(0xFF66_6D78, fade));
        event.batch.fill([x + 1.0, y + total_h - 1.0, total_w - 2.0, 1.0], scale_alpha(0xFF3E_4249, fade));

        let (ix, iy) = (x + 1.0, y + 1.0);
        event.batch.fill([ix, iy, icon_w, inner_h], scale_alpha(0xFF20_2328, fade));
        draw_skull_heart(event, ix + 1.0, iy + 2.0, i.blink > 0, fade);

        let (top_col, bot_col, hi_col, empty_top, empty_bot) = bar_palette(frac);
        let bx = ix + icon_w + div_w;
        event.batch.fill([bx - 1.0, iy, bar_w + 2.0, inner_h], scale_alpha(0xFF0E_1C0E, fade));
        let filled_exact = frac * (segs as f32);
        let trail_exact = trail_frac * (segs as f32);

        for s in 0..segs {
            let (sx, sy) = (bx + (s as f32) * (seg_w + seg_gap), iy + 1.0);
            event.batch.fill_gradient(
                [sx, sy, seg_w, bar_h],
                scale_alpha(empty_top, fade),
                scale_alpha(empty_bot, fade),
            );

            let trail_fill = (trail_exact - (s as f32)).clamp(0.0, 1.0);
            if trail_fill > 0.0 {
                let tw = (seg_w * trail_fill).ceil().min(seg_w);
                event.batch.fill([sx, sy, tw, bar_h], scale_alpha(0xFF_FF_B8_4D, fade));
            }

            let cell_fill = (filled_exact - (s as f32)).clamp(0.0, 1.0);
            if cell_fill > 0.0 {
                let fw = (seg_w * cell_fill).ceil().min(seg_w);
                event.batch.fill_gradient(
                    [sx, sy, fw, bar_h],
                    scale_alpha(top_col, fade),
                    scale_alpha(bot_col, fade),
                );
                event.batch.fill([sx, sy, fw, 1.0], scale_alpha(hi_col, fade));
            }
        }

        let hp_text = format!("{:.0}/{:.0}", i.hp, i.max);
        draw_mini_text_scaled(event, &hp_text, bx + bar_w / 2.0, iy + 2.0, 1.0, fade);

        draw_bracket(event, x - 1.0, y - 1.0, 4.0, 4.0, fade);
        draw_bracket(event, x - 1.0, y + total_h - 3.0, 4.0, 4.0, fade);
        draw_bracket(event, ix + icon_w - 1.0, y - 1.0, 4.0, 4.0, fade);
        draw_bracket(event, ix + icon_w - 1.0, y + total_h - 3.0, 4.0, 4.0, fade);
        draw_bracket(event, x + total_w - 3.0, y - 1.0, 4.0, 4.0, fade);
        draw_bracket(event, x + total_w - 3.0, y + total_h - 3.0, 4.0, 4.0, fade);
        event.batch.fill([ix + icon_w, y + 2.0, div_w, inner_h - 2.0], scale_alpha(0xFF55_5B64, fade));
    }

    fn level_tick_post(&self, side: HostSide<'_>, _event: &mut LevelTickPostEvent) {
        let HostSide::Server(host) = side else { return };
        let wanted = *WANTED.lock().unwrap();
        let mut guard = INFO.lock().unwrap();

        let Some(id) = wanted else {
            if let Some(prev) = guard.as_mut() {
                prev.blink = 0;
                if prev.linger > 0 {
                    prev.linger -= 1;
                    prev.trail = (prev.trail - prev.max * 0.04).max(prev.hp);
                    return;
                }
            }
            *guard = None;
            return;
        };

        let prev = guard.clone().filter(|p| p.id == id);
        *guard = (|| {
            let entity = host.entity(id)?;
            let living = host.living(entity)?;
            let hp = living.health(&*host)?;
            let max = living.max_health(&*host)?;
            let name = entity.kind(&*host).map(|k| format_name(&k.id(&*host))).unwrap_or_else(|| "Entity".into());

            let mut blink = 0u8;
            let mut trail = hp.max(prev.as_ref().map(|p| p.trail).unwrap_or(hp));
            if let Some(p) = &prev {
                if hp + 0.01 < p.hp {
                    blink = 1;
                    trail = p.hp.max(p.trail);
                } else {
                    trail = (trail - max * 0.04).max(hp);
                }
            }
            Some(Info { id, hp, max, trail, name, blink, linger: 12 })
        })();
    }
}
