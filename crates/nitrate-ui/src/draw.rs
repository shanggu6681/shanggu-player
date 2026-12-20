//! Drawing the Quark-style layers with tiny-skia. Coordinates are physical
//! pixels; everything is premultiplied RGBA.

use crate::text::Weight;
use crate::{
    AMBER, CRIMSON, Fonts, Kind, Layer, Layout, Menu, ORANGE, Playlist, ROWS, Rect, RowStatus, SortKey, Tab, Target,
    Thumb, View, ViewFavRow, ViewMode, ViewRow, row_index,
};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Point, Shader, SpreadMode, Stroke, Transform,
};

const WHITE: [u8; 3] = [0xEE, 0xEE, 0xF4];
const ACCENT: (u8, u8, u8) = (0x3A, 0x82, 0xF7);
const PANEL_BG: (u8, u8, u8) = (0x26, 0x26, 0x2E);

fn rgba(c: [u8; 3], a: f32) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn accent(a: f32) -> Color {
    Color::from_rgba8(ACCENT.0, ACCENT.1, ACCENT.2, (a * 255.0).round() as u8)
}

fn solid(c: Color) -> Paint<'static> {
    Paint { shader: Shader::SolidColor(c), anti_alias: true, ..Paint::default() }
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<Path> {
    rrect(cx - r, cy - r, r * 2.0, r * 2.0, r)
}

fn fill(p: &mut Pixmap, path: Option<Path>, paint: &Paint) {
    if let Some(path) = path {
        p.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn stroke(p: &mut Pixmap, path: Option<Path>, paint: &Paint, width: f32) {
    if let Some(path) = path {
        let s = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        p.stroke_path(&path, paint, &s, Transform::identity(), None);
    }
}

fn new_pixmap(w: f32, h: f32) -> Option<Pixmap> {
    Pixmap::new(w.round().max(1.0) as u32, h.round().max(1.0) as u32)
}

fn layer(p: Pixmap, x: f32, y: f32) -> Layer {
    let (width, height) = (p.width(), p.height());
    Layer { x: x.round() as i32, y: y.round() as i32, width, height, rgba: p.take() }
}

fn vgrad(p: &mut Pixmap, stops: Vec<(f32, Color)>) {
    let h = p.height() as f32;
    let stops: Vec<GradientStop> = stops.into_iter().map(|(o, c)| GradientStop::new(o, c)).collect();
    let Some(shader) =
        LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h), stops, SpreadMode::Pad, Transform::identity())
    else {
        return;
    };
    let paint = Paint { shader, ..Paint::default() };
    let full = PathBuilder::from_rect(
        tiny_skia::Rect::from_xywh(0.0, 0.0, p.width() as f32, h)
            .unwrap_or(tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0).expect("1x1 is valid")),
    );
    p.fill_path(&full, &paint, FillRule::Winding, Transform::identity(), None);
}

fn ellipsize(fonts: &Fonts, text: &str, px: f32, weight: Weight, max: f32) -> String {
    if fonts.measure(text, px, weight) <= max {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>() + "…";
        if fonts.measure(&candidate, px, weight) <= max {
            return candidate;
        }
    }
    String::new()
}

/// Splits `text` into at most two lines that fit `max`.
fn wrap_two(fonts: &Fonts, text: &str, px: f32, weight: Weight, max: f32) -> (String, String) {
    if fonts.measure(text, px, weight) <= max {
        return (text.to_owned(), String::new());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut cut = chars.len();
    for i in 1..chars.len() {
        let head: String = chars[..i].iter().collect();
        if fonts.measure(&head, px, weight) > max {
            cut = i.saturating_sub(1).max(1);
            break;
        }
    }
    let head: String = chars[..cut].iter().collect();
    let tail: String = chars[cut..].iter().collect();
    (
        ellipsize(fonts, head.trim_end(), px, weight, max),
        ellipsize(fonts, tail.trim_start(), px, weight, max),
    )
}

pub fn paint(view: &View, fonts: &Fonts, thumbs: &std::collections::HashMap<String, Thumb>) -> Vec<Layer> {
    let mut layers = Vec::new();
    if view.controls
        && let Some(l) = bottom_bar(view, fonts)
    {
        layers.push(l);
    }
    if view.controls
        && let Some(l) = top_strip(view, fonts)
    {
        layers.push(l);
    }
    if view.panel
        && let Some(l) = playlist(view, fonts, thumbs)
    {
        layers.push(l);
    }
    if let Some(l) = ai_panel(view, fonts) {
        layers.push(l);
    }
    if let Some(l) = centre(view, fonts) {
        layers.push(l);
    }
    if let Some(l) = volume_slider(view, fonts) {
        layers.push(l);
    }
    if let Some(l) = popup(view, fonts) {
        layers.push(l);
    }
    if let Some(l) = settings_dialog(view, fonts) {
        layers.push(l);
    }
    if let Some(l) = toast(view, fonts) {
        layers.push(l);
    }
    layers
}

/* ------------------------------------------------------------------ 顶部 */

fn top_strip(v: &View, fonts: &Fonts) -> Option<Layer> {
    let l = &v.layout;
    let s = l.scale;
    let mut p = new_pixmap(l.stage.w, l.top.h)?;
    let ox = l.stage.x;
    let local = |r: Rect| Rect { x: r.x - ox, ..r };
    // No gradient wash here: the picture must stay untouched, so the buttons
    // and the title carry their own shadow instead.

    if v.has_file && !v.title.is_empty() {
        let px = 13.0 * s;
        let max = (l.shot.x - ox - 26.0 * s).max(40.0);
        let text = ellipsize(fonts, &v.title, px, Weight::Regular, max);
        let width = p.width();
        // The window buttons stay in the top right wherever the list is, so the
        // title always hugs the left end of the picture.
        let x = 22.0 * s;
        let y = 28.0 * s;
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            fonts.draw(p.data_mut(), width, &text, x + dx * s, y + dy * s, px, Weight::Regular, [0, 0, 0], 0.55);
        }
        fonts.draw(p.data_mut(), width, &text, x, y, px, Weight::Regular, WHITE, 0.92);
    }

    let buttons: [(Rect, Target, u8); 5] = [
        (local(l.shot), Target::Shot, 0),
        (local(l.win_pin), Target::WinPin, 1),
        (local(l.win_min), Target::WinMin, 2),
        (local(l.win_max), Target::WinMax, 3),
        (local(l.win_close), Target::WinClose, 4),
    ];
    for (r, target, kind) in buttons {
        let on = v.hover == Some(target);
        if on {
            let bg = if kind == 4 { Color::from_rgba8(0xE8, 0x11, 0x23, 235) } else { rgba(WHITE, 0.14) };
            fill(&mut p, rrect(r.x, r.y, r.w, r.h, 6.0 * s), &solid(bg));
        }
        let paint = solid(rgba(WHITE, if on { 1.0 } else { 0.82 }));
        let (cx, cy) = (r.center_x(), r.center_y());
        let k = s;
        match kind {
            0 => camera(&mut p, cx, cy, k, &paint),
            1 => {
                pin(&mut p, cx, cy, k, &paint);
                if v.pinned {
                    fill(&mut p, PathBuilder::from_circle(cx + 7.5 * k, cy - 6.5 * k, 2.6 * k), &solid(accent(1.0)));
                }
            }
            2 => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 6.0 * k, cy);
                pb.line_to(cx + 6.0 * k, cy);
                stroke(&mut p, pb.finish(), &paint, 1.4 * k);
            }
            3 => {
                if v.fullscreen {
                    let mut pb = PathBuilder::new();
                    pb.move_to(cx + 5.0 * k, cy - 5.0 * k);
                    pb.line_to(cx - 5.0 * k, cy - 5.0 * k);
                    pb.line_to(cx - 5.0 * k, cy + 5.0 * k);
                    pb.line_to(cx + 5.0 * k, cy + 5.0 * k);
                    pb.close();
                    stroke(&mut p, pb.finish(), &paint, 1.4 * k);
                } else {
                    stroke(&mut p, rrect(cx - 5.0 * k, cy - 5.0 * k, 10.0 * k, 10.0 * k, 1.2 * k), &paint, 1.4 * k);
                }
            }
            _ => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 5.0 * k, cy - 5.0 * k);
                pb.line_to(cx + 5.0 * k, cy + 5.0 * k);
                pb.move_to(cx + 5.0 * k, cy - 5.0 * k);
                pb.line_to(cx - 5.0 * k, cy + 5.0 * k);
                stroke(&mut p, pb.finish(), &paint, 1.5 * k);
            }
        }
    }
    Some(layer(p, l.stage.x, 0.0))
}

/* ------------------------------------------------------------- 底部控制条 */

fn bottom_bar(v: &View, fonts: &Fonts) -> Option<Layer> {
    let l = &v.layout;
    let s = l.scale;
    let extra = 34.0 * s;
    let top = (l.bar.y - extra).max(0.0);
    let mut p = new_pixmap(l.bar.w, l.height as f32 - top)?;
    let oy = top;
    let ox = l.bar.x;
    let local = |r: Rect| Rect { x: r.x - ox, y: r.y - oy, ..r };

    // One look everywhere: the picture fades into the bar. A solid slab for
    // remote sessions used to make the same build look like two programs —
    // black bar over RDP, translucent glass on the desktop.
    vgrad(&mut p, vec![(0.0, Color::from_rgba8(0, 0, 0, 0)), (1.0, Color::from_rgba8(0, 0, 0, 200))]);

    let tl = local(l.timeline);
    let hover_tl = matches!(v.hover, Some(Target::Timeline(_)));
    let thick = if hover_tl { 5.0 * s } else { 3.0 * s };
    let cy = tl.center_y();
    fill(&mut p, rrect(tl.x, cy - thick / 2.0, tl.w, thick, thick / 2.0), &solid(rgba(WHITE, 0.26)));
    let px = v.progress_px as f32;
    if px > 0.0 {
        fill(&mut p, rrect(tl.x, cy - thick / 2.0, px, thick, thick / 2.0), &accent_gradient(tl.x, tl.x + tl.w));
    }
    if hover_tl || v.preview.is_some() {
        fill(&mut p, PathBuilder::from_circle(tl.x + px, cy, 5.5 * s), &solid(rgba(WHITE, 1.0)));
    }
    if let Some((x, label)) = &v.preview {
        let x = *x as f32 - ox;
        let w = fonts.measure(label, 12.0 * s, Weight::Semibold) + 16.0 * s;
        let h = 22.0 * s;
        let bx = (x - w / 2.0).clamp(0.0, (l.bar.w - w).max(0.0));
        let by = cy - 12.0 * s - h;
        fill(&mut p, rrect(bx, by, w, h, 5.0 * s), &solid(Color::from_rgba8(22, 22, 27, 240)));
        fill(&mut p, rrect(x - 1.0 * s, cy - thick, 2.0 * s, thick * 2.0, 1.0 * s), &solid(rgba(WHITE, 0.9)));
        let width = p.width();
        fonts.draw(p.data_mut(), width, label, bx + 8.0 * s, by + 15.5 * s, 12.0 * s, Weight::Semibold, WHITE, 1.0);
    }

    let width = p.width();
    let tcur = local(l.tcur);
    let tdur = local(l.tdur);
    fonts.draw(p.data_mut(), width, &v.cur_text, tcur.x, tcur.center_y() + 4.0 * s, 12.0 * s, Weight::Regular, WHITE, 0.9);
    let dw = fonts.measure(&v.dur_text, 12.0 * s, Weight::Regular);
    fonts.draw(
        p.data_mut(),
        width,
        &v.dur_text,
        tdur.x + tdur.w - dw,
        tdur.center_y() + 4.0 * s,
        12.0 * s,
        Weight::Regular,
        WHITE,
        0.75,
    );

    // Play / prev / next.
    let play = local(l.play);
    let icon = solid(rgba(WHITE, 1.0));
    let (cx, cy2) = (play.center_x(), play.center_y());
    if v.hover == Some(Target::PlayPause) {
        fill(&mut p, PathBuilder::from_circle(cx, cy2, 17.0 * s), &solid(rgba(WHITE, 0.13)));
    }
    if v.paused || !v.has_file {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 4.0 * s, cy2 - 7.5 * s);
        pb.line_to(cx + 8.5 * s, cy2);
        pb.line_to(cx - 4.0 * s, cy2 + 7.5 * s);
        pb.close();
        fill(&mut p, pb.finish(), &icon);
    } else {
        fill(&mut p, rrect(cx - 6.2 * s, cy2 - 7.5 * s, 4.4 * s, 15.0 * s, 1.4 * s), &icon);
        fill(&mut p, rrect(cx + 1.8 * s, cy2 - 7.5 * s, 4.4 * s, 15.0 * s, 1.4 * s), &icon);
    }
    for (r, prev) in [(local(l.prev), true), (local(l.next), false)] {
        if r.w <= 0.0 {
            continue;
        }
        if v.hover == Some(if prev { Target::Prev } else { Target::Next }) {
            fill(&mut p, PathBuilder::from_circle(r.center_x(), r.center_y(), 17.0 * s), &solid(rgba(WHITE, 0.13)));
        }
        skip_icon(&mut p, r.center_x(), r.center_y(), s, prev);
    }

    // Text buttons.
    for (r, label, target) in [
        (local(l.subtitle), "字幕".to_owned(), Target::Subtitle),
        (local(l.speed), v.speed_label.clone(), Target::Speed),
    ] {
        if r.w <= 0.0 {
            continue;
        }
        let alpha = if v.hover == Some(target) { 1.0 } else { 0.9 };
        let px = 12.0 * s;
        let tw = fonts.measure(&label, px, Weight::Regular);
        fonts.draw(
            p.data_mut(),
            width,
            &label,
            r.center_x() - tw / 2.0,
            r.center_y() + 4.5 * s,
            px,
            Weight::Regular,
            WHITE,
            alpha,
        );
    }

    // AI 按钮：紧挨着「字幕」左边。
    let ai_btn = local(l.ai_btn);
    if ai_btn.w > 0.0 {
        if v.hover == Some(Target::Ai) || v.ai_open {
            let a = if v.hover == Some(Target::Ai) { 0.14 } else { 0.08 };
            fill(
                &mut p,
                PathBuilder::from_circle(ai_btn.center_x(), ai_btn.center_y(), 17.0 * s),
                &solid(rgba(WHITE, a)),
            );
        }
        ai_icon(&mut p, ai_btn.center_x(), ai_btn.center_y(), s, fonts, v.ai_open);
    }

    // Quality / sound capsule.
    let pill = local(l.pill);
    if pill.w > 0.0 {
        fill(&mut p, rrect(pill.x, pill.y, pill.w, pill.h, 7.0 * s), &solid(rgba(WHITE, 0.10)));
    }
    let q = local(l.quality);
    let snd = local(l.sound);
    if v.enhance {
        fill(&mut p, rrect(q.x + 3.0 * s, q.y + 1.0 * s, q.w - 6.0 * s, q.h, 5.0 * s), &solid(accent(1.0)));
    }
    if v.cinema {
        fill(&mut p, rrect(snd.x + 3.0 * s, snd.y, snd.w - 6.0 * s, snd.h - 1.0 * s, 5.0 * s), &solid(accent(1.0)));
    }
    for (r, label, on) in [
        (q, if v.enhance { "至臻" } else { "原画" }, v.enhance),
        (snd, if v.cinema { "沉浸音效" } else { "标准音效" }, v.cinema),
    ] {
        if pill.w <= 0.0 {
            continue;
        }
        let px = 9.5 * s;
        let tw = fonts.measure(label, px, Weight::Regular);
        let color = if on { [0xFF, 0xFF, 0xFF] } else { [0xD2, 0xD2, 0xDC] };
        fonts.draw(
            p.data_mut(),
            width,
            label,
            r.center_x() - tw / 2.0,
            r.center_y() + 3.2 * s,
            px,
            Weight::Regular,
            color,
            1.0,
        );
    }

    // Volume.
    let mute = local(l.mute);
    if mute.w > 0.0 {
        speaker(&mut p, mute.center_x(), mute.center_y(), s, v.muted, v.volume_px as f32 / l.vol_pop.h.max(1.0));
    }

    // Gear, loop, list, fullscreen.
    let gear = local(l.settings);
    if gear.w > 0.0 {
        gear_icon(&mut p, gear.center_x(), gear.center_y(), s, v.hover == Some(Target::Settings));
    }
    let lp = local(l.loop_btn);
    if lp.w > 0.0 {
        let active = matches!(v.loop_mode, crate::LoopMode::One | crate::LoopMode::All);
        loop_icon(&mut p, lp.center_x(), lp.center_y(), s, active, v.loop_mode == crate::LoopMode::One);
    }
    let li = local(l.list_btn);
    if li.w > 0.0 {
        list_icon(&mut p, li.center_x(), li.center_y(), s, v.panel);
    }
    let fs = local(l.fullscreen);
    if fs.w > 0.0 {
        corners(&mut p, fs.center_x(), fs.center_y(), s, v.fullscreen);
    }

    for (r, target) in [
        (local(l.mute), Target::Mute),
        (local(l.loop_btn), Target::Loop),
        (local(l.list_btn), Target::List),
        (local(l.fullscreen), Target::Fullscreen),
    ] {
        if r.w <= 0.0 {
            continue;
        }
        if v.hover == Some(target) {
            fill(&mut p, PathBuilder::from_circle(r.center_x(), r.center_y(), 17.0 * s), &solid(rgba(WHITE, 0.12)));
        }
    }

    Some(layer(p, l.bar.x, top))
}

/// The vertical volume slider, above the bar in its own layer so it may be
/// taller than the bar itself.
fn volume_slider(v: &View, fonts: &Fonts) -> Option<Layer> {
    if !v.vol_open || !v.controls {
        return None;
    }
    let l = &v.layout;
    let s = l.scale;
    let r = l.vol_pop;
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let mut p = new_pixmap(r.w, r.h)?;
    let width = p.width();
    fill(&mut p, rrect(0.0, 0.0, r.w, r.h, 9.0 * s), &solid(Color::from_rgba8(24, 24, 30, 246)));
    stroke(&mut p, rrect(0.5, 0.5, r.w - 1.0, r.h - 1.0, 9.0 * s), &solid(rgba(WHITE, 0.09)), 1.0);

    let frac = (v.volume_px as f32 / r.h).clamp(0.0, 1.0);
    let label = format!("{}%", (frac * 100.0).round() as i32);
    let tw = fonts.measure(&label, 10.5 * s, Weight::Semibold);
    fonts.draw(p.data_mut(), width, &label, (r.w - tw) / 2.0, 15.0 * s, 10.5 * s, Weight::Semibold, WHITE, 0.9);

    let rail_x = r.w / 2.0;
    let top = 24.0 * s;
    let bottom = r.h - 24.0 * s;
    let usable = (bottom - top).max(1.0);
    let t = 3.0 * s;
    fill(&mut p, rrect(rail_x - t / 2.0, top, t, usable, t / 2.0), &solid(rgba(WHITE, 0.22)));
    let filled = frac * usable;
    let y0 = bottom - filled;
    if filled > 1.0 {
        fill(&mut p, rrect(rail_x - t / 2.0, y0, t, filled, t / 2.0), &solid(rgba(WHITE, 0.95)));
    }
    fill(&mut p, PathBuilder::from_circle(rail_x, y0, 5.5 * s), &solid(rgba(WHITE, 1.0)));
    speaker(&mut p, rail_x, r.h - 12.0 * s, 0.6 * s, v.muted, frac);
    Some(layer(p, r.x, r.y))
}

fn accent_gradient(x0: f32, x1: f32) -> Paint<'static> {
    let stops = vec![
        GradientStop::new(0.0, Color::from_rgba8(0x5A, 0xB0, 0xFF, 255)),
        GradientStop::new(1.0, Color::from_rgba8(0x3A, 0x82, 0xF7, 255)),
    ];
    let shader =
        LinearGradient::new(Point::from_xy(x0, 0.0), Point::from_xy(x1, 0.0), stops, SpreadMode::Pad, Transform::identity())
            .unwrap_or(Shader::SolidColor(accent(1.0)));
    Paint { shader, anti_alias: true, ..Paint::default() }
}

/* -------------------------------------------------------- 弹层与设置 */

fn check_icon(p: &mut Pixmap, x: f32, y: f32, s: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.move_to(x, y);
    pb.line_to(x + 4.2 * s, y + 4.6 * s);
    pb.line_to(x + 11.5 * s, y - 5.2 * s);
    stroke(p, pb.finish(), paint, 1.9 * s);
}

fn radio_dot(p: &mut Pixmap, cx: f32, cy: f32, s: f32, on: bool, hover: bool) {
    if on {
        fill(p, circle(cx, cy, 5.4 * s), &solid(accent(1.0)));
        fill(p, circle(cx, cy, 2.2 * s), &solid(rgba(WHITE, 1.0)));
    } else {
        stroke(p, circle(cx, cy, 5.0 * s), &solid(rgba(WHITE, if hover { 0.7 } else { 0.4 })), 1.3 * s);
    }
}

fn switch_pill(p: &mut Pixmap, r: Rect, s: f32, on: bool) {
    fill(p, rrect(r.x, r.y, r.w, r.h, r.h / 2.0), &solid(if on { accent(1.0) } else { rgba(WHITE, 0.22) }));
    let kr = r.h / 2.0 - 2.6 * s;
    let kx = if on { r.x + r.w - kr - 2.6 * s } else { r.x + kr + 2.6 * s };
    fill(p, circle(kx, r.center_y(), kr), &solid(rgba(WHITE, 1.0)));
}

fn chevron_right(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 2.0 * s, cy - 4.5 * s);
    pb.line_to(cx + 2.6 * s, cy);
    pb.line_to(cx - 2.0 * s, cy + 4.5 * s);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

fn cross_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    let k = 5.0 * s;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - k, cy - k);
    pb.line_to(cx + k, cy + k);
    pb.move_to(cx + k, cy - k);
    pb.line_to(cx - k, cy + k);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

/// One line of a popup list.
struct MenuItem {
    label: String,
    right: String,
    on: bool,
    /// 0 plain, 1 chevron, 2 switch, 3 badge, 4 plain right text.
    decor: u8,
}

fn popup(v: &View, fonts: &Fonts) -> Option<Layer> {
    let l = &v.layout;
    let s = l.scale;
    if v.menu == Menu::None || v.menu == Menu::Settings {
        return None;
    }
    let (ra, rows) = l.popup(v.menu, v.sound_tab)?;
    let mut p = new_pixmap(l.stage.w, l.height as f32)?;
    fill(&mut p, rrect(ra.x, ra.y, ra.w, ra.h, 10.0 * s), &solid(Color::from_rgba8(26, 26, 32, 248)));
    stroke(&mut p, rrect(ra.x + 0.5, ra.y + 0.5, ra.w - 1.0, ra.h - 1.0, 10.0 * s), &solid(rgba(WHITE, 0.09)), 1.0);

    let mut items: Vec<MenuItem> = Vec::new();
    if v.menu == Menu::Quality {
        let tabs = l.popup_tabs(ra);
        for (i, t) in tabs.iter().enumerate() {
            let on = (i == 1) == v.sound_tab;
            if on {
                fill(&mut p, rrect(t.x, t.y, t.w, t.h, 6.0 * s), &solid(rgba(WHITE, 0.13)));
            }
            let label = if i == 0 { "画质" } else { "音效" };
            let tw = fonts.measure(label, 12.0 * s, Weight::Semibold);
            let width = p.width();
            fonts.draw(
                p.data_mut(),
                width,
                label,
                t.center_x() - tw / 2.0,
                t.center_y() + 4.2 * s,
                12.0 * s,
                Weight::Semibold,
                WHITE,
                if on { 1.0 } else { 0.62 },
            );
        }
        let sel = |key: &str| row_index(key).map(|i| v.opts.get(i).copied().unwrap_or(0)).unwrap_or(0);
        let _ = &sel;
        if v.sound_tab {
            let cur = v.sound as usize;
            for (i, name) in ["清晰人声", "立体环绕", "轻柔护耳", "沉浸现场", "超重低音", "标准音效"].iter().enumerate() {
                let free = i != 5;
                items.push(MenuItem {
                    label: (*name).to_owned(),
                    right: if free { "限免".to_owned() } else { String::new() },
                    on: i == cur,
                    decor: if free { 3 } else { 0 },
                });
            }
        } else {
            let cur = v.quality as usize;
            items.push(MenuItem {
                label: "至臻影音 · 超高清 60 帧".to_owned(),
                right: String::new(),
                on: cur == 0,
                decor: 0,
            });
            items.push(MenuItem { label: "原画质".to_owned(), right: String::new(), on: cur == 1, decor: 0 });
        }
    } else {
        match v.menu {
            Menu::Speed => {
                let list = ["5.0x", "3.0x", "2.0x", "1.5x", "1.2x", "1.0x", "0.8x"];
                let cur = if v.speed_custom {
                    7
                } else {
                    match (v.speed * 100.0).round() as i32 {
                        500 => 0,
                        300 => 1,
                        200 => 2,
                        150 => 3,
                        120 => 4,
                        100 => 5,
                        80 => 6,
                        _ => 7,
                    }
                };
                for (i, t) in list.iter().enumerate() {
                    items.push(MenuItem { label: (*t).to_owned(), right: String::new(), on: i == cur, decor: 0 });
                }
                items.push(MenuItem {
                    label: if v.speed_custom { format!("自定义  {:.1}x", v.speed) } else { "自定义".to_owned() },
                    right: String::new(),
                    on: cur == 7,
                    decor: 0,
                });
            }
            Menu::Loop => {
                let cur = match v.loop_mode {
                    crate::LoopMode::Auto => 0,
                    crate::LoopMode::One => 1,
                    crate::LoopMode::All => 2,
                    crate::LoopMode::Off => 3,
                };
                for (i, t) in ["自动连播", "单集循环", "播放列表循环", "播完停止"].iter().enumerate() {
                    items.push(MenuItem { label: (*t).to_owned(), right: String::new(), on: i == cur, decor: 0 });
                }
                items.push(MenuItem {
                    label: "自动定位上次观看位置".to_owned(),
                    right: String::new(),
                    on: v.resume_last,
                    decor: 2,
                });
                items.push(MenuItem { label: "请作者喝咖啡".to_owned(), right: String::new(), on: false, decor: 1 });
                items.push(MenuItem { label: "意见反馈".to_owned(), right: String::new(), on: false, decor: 1 });
            }
            Menu::Subs => {
                items.push(MenuItem { label: "内嵌字幕".to_owned(), right: "无".to_owned(), on: false, decor: 4 });
                items.push(MenuItem { label: "外挂字幕".to_owned(), right: String::new(), on: false, decor: 1 });
                items.push(MenuItem { label: "实时字幕".to_owned(), right: "NEW".to_owned(), on: false, decor: 3 });
                items.push(MenuItem { label: "字幕设置".to_owned(), right: String::new(), on: false, decor: 1 });
                items.push(MenuItem { label: "显示字幕".to_owned(), right: String::new(), on: v.sub_visible, decor: 2 });
            }
            Menu::SubsStyle => {
                let size = v.sub_size as usize;
                for (i, t) in ["字号 · 小", "字号 · 中", "字号 · 大"].iter().enumerate() {
                    items.push(MenuItem { label: (*t).to_owned(), right: String::new(), on: i == size, decor: 5 });
                }
                items.push(MenuItem {
                    label: "字幕描边".to_owned(),
                    right: String::new(),
                    on: v.sub_border,
                    decor: 2,
                });
            }
            _ => {}
        }
    }

    let width = p.width();
    for (i, item) in items.iter().enumerate() {
        let Some(r) = rows.get(i) else { break };
        let hovered = v.hover == Some(Target::MenuRow(i));
        if hovered || item.on {
            fill(
                &mut p,
                rrect(r.x, r.y, r.w, r.h, 7.0 * s),
                &solid(if hovered { rgba(WHITE, 0.12) } else { rgba(WHITE, 0.06) }),
            );
        }
        let tx = r.x + 12.0 * s;
        fonts.draw(
            p.data_mut(),
            width,
            &item.label,
            tx,
            r.center_y() + 4.4 * s,
            12.5 * s,
            Weight::Regular,
            WHITE,
            if item.on || hovered { 1.0 } else { 0.86 },
        );
        match item.decor {
            1 => chevron_right(&mut p, r.x + r.w - 13.0 * s, r.center_y(), s, &solid(rgba(WHITE, 0.55))),
            2 => {
                let sw = Rect { x: r.x + r.w - 44.0 * s, y: r.center_y() - 10.0 * s, w: 36.0 * s, h: 20.0 * s };
                switch_pill(&mut p, sw, s, item.on);
            }
            3 => {
                let label = item.right.as_str();
                if !label.is_empty() {
                    let tw = fonts.measure(label, 9.5 * s, Weight::Semibold) + 8.0 * s;
                    let bx = r.x + r.w - tw - 10.0 * s;
                    let tint = if label == "NEW" {
                        Color::from_rgba8(0x8B, 0x5C, 0xF6, 235)
                    } else {
                        Color::from_rgba8(0x6B, 0x4B, 0xD6, 215)
                    };
                    fill(&mut p, rrect(bx, r.center_y() - 8.0 * s, tw, 16.0 * s, 4.0 * s), &solid(tint));
                    fonts.draw(
                        p.data_mut(),
                        width,
                        label,
                        bx + 4.0 * s,
                        r.center_y() + 3.4 * s,
                        9.5 * s,
                        Weight::Semibold,
                        WHITE,
                        1.0,
                    );
                }
            }
            4 => {
                let tw = fonts.measure(&item.right, 11.5 * s, Weight::Regular);
                fonts.draw(
                    p.data_mut(),
                    width,
                    &item.right,
                    r.x + r.w - tw - 12.0 * s,
                    r.center_y() + 4.0 * s,
                    11.5 * s,
                    Weight::Regular,
                    WHITE,
                    0.55,
                );
            }
            _ => {
                if item.on && v.menu != Menu::Speed {
                    check_icon(&mut p, r.x + r.w - 20.0 * s, r.center_y(), s, &solid(accent(1.0)));
                }
            }
        }
    }

    Some(layer(p, 0.0, 0.0))
}

fn settings_dialog(v: &View, fonts: &Fonts) -> Option<Layer> {
    if v.menu != Menu::Settings {
        return None;
    }
    let l = &v.layout;
    let s = l.scale;
    let d = l.dialog();
    let mut p = new_pixmap(d.w, d.h)?;
    let local = |r: Rect| Rect { x: r.x - d.x, y: r.y - d.y, ..r };
    let width = p.width();

    fill(&mut p, rrect(0.0, 0.0, d.w, d.h, 12.0 * s), &solid(Color::from_rgba8(30, 30, 36, 253)));
    fill(&mut p, rrect(0.0, 0.0, d.w, 46.0 * s, 12.0 * s), &solid(Color::from_rgba8(37, 37, 45, 255)));
    fill(&mut p, rrect(0.0, 24.0 * s, d.w, 22.0 * s, 0.0), &solid(Color::from_rgba8(37, 37, 45, 255)));
    fonts.draw(p.data_mut(), width, "设置", 18.0 * s, 29.0 * s, 14.0 * s, Weight::Semibold, WHITE, 0.96);

    let c = local(l.dialog_close());
    if v.hover == Some(Target::SettingsClose) {
        fill(&mut p, circle(c.center_x(), c.center_y(), 13.0 * s), &solid(rgba(WHITE, 0.14)));
    }
    cross_icon(&mut p, c.center_x(), c.center_y(), s, &solid(rgba(WHITE, 0.75)));

    // Left tab column.
    fill(&mut p, rrect(0.0, 46.0 * s, 138.0 * s, d.h - 46.0 * s, 0.0), &solid(Color::from_rgba8(34, 34, 41, 255)));
    for i in 0..crate::SettingsTab::ALL.len() {
        let r = local(l.dialog_tab(i));
        let on = v.settings_tab.index() == i;
        let hovered = v.hover == Some(Target::SettingsTabSel(i));
        if on || hovered {
            fill(
                &mut p,
                rrect(r.x - 4.0 * s, r.y, r.w + 8.0 * s, r.h, 7.0 * s),
                &solid(if on { rgba(WHITE, 0.11) } else { rgba(WHITE, 0.05) }),
            );
        }
        if on {
            fill(&mut p, rrect(r.x - 4.0 * s, r.y + 7.0 * s, 2.6 * s, r.h - 14.0 * s, 1.3 * s), &solid(accent(1.0)));
        }
        fonts.draw(
            p.data_mut(),
            width,
            crate::SettingsTab::ALL[i].title(),
            r.x + 12.0 * s,
            r.center_y() + 4.5 * s,
            12.5 * s,
            if on { Weight::Semibold } else { Weight::Regular },
            WHITE,
            if on { 1.0 } else { 0.72 },
        );
    }
    let rr = local(l.dialog_reset());
    let hovered = v.hover == Some(Target::SettingsReset);
    fill(
        &mut p,
        rrect(rr.x - 4.0 * s, rr.y, rr.w + 8.0 * s, rr.h, 7.0 * s),
        &solid(if hovered { rgba(WHITE, 0.13) } else { rgba(WHITE, 0.07) }),
    );
    let label = "恢复初始设置";
    let tw = fonts.measure(label, 11.5 * s, Weight::Regular);
    fonts.draw(
        p.data_mut(),
        width,
        label,
        rr.x + (rr.w - tw) / 2.0,
        rr.center_y() + 4.0 * s,
        11.5 * s,
        Weight::Regular,
        WHITE,
        0.72,
    );

    // Rows.
    let mut prev_group = "";
    for (idx, rect, opts) in l.dialog_rows(v.settings_tab) {
        let r = local(rect);
        let row = &ROWS[idx];
        // Rows whose group title repeats the label show the title once, in the
        // label's slot.
        let dup = !row.group.is_empty() && row.group == row.label;
        if !row.group.is_empty() && row.group != prev_group && !dup {
            fonts.draw(
                p.data_mut(),
                width,
                row.group,
                r.x,
                r.y - 8.0 * s,
                11.0 * s,
                Weight::Semibold,
                WHITE,
                0.40,
            );
        }
        prev_group = row.group;

        let hover_index = match v.hover {
            Some(Target::OptSwitch(i)) | Some(Target::OptAction(i)) => Some(i),
            _ => None,
        };
        if hover_index == Some(idx) {
            fill(&mut p, rrect(r.x - 6.0 * s, r.y, r.w + 12.0 * s, r.h, 6.0 * s), &solid(rgba(WHITE, 0.045)));
        }

        let on = v.opts.get(idx).copied().unwrap_or(0);
        match &row.kind {
            Kind::Choice(names) => {
                if dup {
                    fonts.draw(p.data_mut(), width, row.label, r.x, r.y + 15.0 * s, 13.0 * s, Weight::Semibold, WHITE, 0.94);
                } else {
                    fonts.draw(p.data_mut(), width, row.label, r.x, r.y + 15.0 * s, 12.5 * s, Weight::Regular, WHITE, 0.94);
                }
                for (k, o) in opts.iter().enumerate() {
                    let o = local(*o);
                    if k >= names.len() {
                        break;
                    }
                    let hovered = v.hover == Some(Target::Opt(idx, k));
                    radio_dot(&mut p, o.x + 7.0 * s, o.center_y(), s, on as usize == k, hovered);
                    fonts.draw(
                        p.data_mut(),
                        width,
                        names[k],
                        o.x + 18.0 * s,
                        o.center_y() + 4.2 * s,
                        11.5 * s,
                        Weight::Regular,
                        WHITE,
                        if on as usize == k { 1.0 } else if hovered { 0.9 } else { 0.66 },
                    );
                }
                if !row.desc.is_empty() {
                    let per = if names.len() <= 4 { 4 } else { 3 };
                    let lines = names.len().div_ceil(per);
                    let dy = r.y + 21.0 * s + lines as f32 * 25.0 * s + 11.0 * s;
                    let text = ellipsize(fonts, row.desc, 10.5 * s, Weight::Regular, r.w);
                    fonts.draw(p.data_mut(), width, &text, r.x, dy, 10.5 * s, Weight::Regular, WHITE, 0.42);
                }
            }
            Kind::Toggle => {
                if !dup {
                    fonts.draw(p.data_mut(), width, row.label, r.x, r.y + 18.0 * s, 12.5 * s, Weight::Regular, WHITE, 0.94);
                }
                if !row.desc.is_empty() {
                    let text = ellipsize(fonts, row.desc, 10.5 * s, Weight::Regular, r.w - 60.0 * s);
                    fonts.draw(p.data_mut(), width, &text, r.x, r.y + 34.0 * s, 10.5 * s, Weight::Regular, WHITE, 0.42);
                }
                let sw = Rect { x: r.x + r.w - 40.0 * s, y: r.y + 9.0 * s, w: 38.0 * s, h: 21.0 * s };
                switch_pill(&mut p, sw, s, on > 0);
            }
            Kind::Folder => {
                if !dup {
                    fonts.draw(p.data_mut(), width, row.label, r.x, r.y + 18.0 * s, 12.5 * s, Weight::Regular, WHITE, 0.94);
                }
                // Under the label: the folder in use right now.
                let value = if v.shot_dir.is_empty() {
                    "默认：图片文件夹".to_owned()
                } else {
                    v.shot_dir.clone()
                };
                let text = ellipsize(fonts, &value, 10.5 * s, Weight::Regular, r.w - 130.0 * s);
                fonts.draw(p.data_mut(), width, &text, r.x, r.y + 34.0 * s, 10.5 * s, Weight::Regular, WHITE, 0.42);
                let caption = "选择文件夹";
                let bw = fonts.measure(caption, 11.5 * s, Weight::Regular) + 26.0 * s;
                let b = Rect { x: r.x + r.w - bw, y: r.center_y() - 13.0 * s, w: bw, h: 26.0 * s };
                let hovered = v.hover == Some(Target::OptAction(idx));
                fill(
                    &mut p,
                    rrect(b.x, b.y, b.w, b.h, 6.0 * s),
                    &solid(if hovered { rgba(WHITE, 0.20) } else { rgba(WHITE, 0.11) }),
                );
                let tw = fonts.measure(caption, 11.5 * s, Weight::Regular);
                fonts.draw(
                    p.data_mut(),
                    width,
                    caption,
                    b.center_x() - tw / 2.0,
                    b.center_y() + 4.0 * s,
                    11.5 * s,
                    Weight::Regular,
                    WHITE,
                    0.95,
                );
            }
            Kind::Action(caption) => {
                if !dup {
                    fonts.draw(p.data_mut(), width, row.label, r.x, r.y + 18.0 * s, 12.5 * s, Weight::Regular, WHITE, 0.94);
                }
                if !row.desc.is_empty() {
                    let text = ellipsize(fonts, row.desc, 10.5 * s, Weight::Regular, r.w - 130.0 * s);
                    fonts.draw(p.data_mut(), width, &text, r.x, r.y + 34.0 * s, 10.5 * s, Weight::Regular, WHITE, 0.42);
                }
                let bw = fonts.measure(caption, 11.5 * s, Weight::Regular) + 26.0 * s;
                let b = Rect { x: r.x + r.w - bw, y: r.center_y() - 13.0 * s, w: bw, h: 26.0 * s };
                let hovered = v.hover == Some(Target::OptAction(idx));
                fill(
                    &mut p,
                    rrect(b.x, b.y, b.w, b.h, 6.0 * s),
                    &solid(if hovered { rgba(WHITE, 0.20) } else { rgba(WHITE, 0.11) }),
                );
                let tw = fonts.measure(caption, 11.5 * s, Weight::Regular);
                fonts.draw(
                    p.data_mut(),
                    width,
                    caption,
                    b.center_x() - tw / 2.0,
                    b.center_y() + 4.0 * s,
                    11.5 * s,
                    Weight::Regular,
                    WHITE,
                    0.9,
                );
            }
            Kind::Info(value) => {
                fonts.draw(p.data_mut(), width, row.label, r.x, r.y + 19.0 * s, 12.5 * s, Weight::Regular, WHITE, 0.86);
                if !value.is_empty() {
                    let tw = fonts.measure(value, 11.5 * s, Weight::Regular);
                    fonts.draw(
                        p.data_mut(),
                        width,
                        value,
                        r.x + r.w - tw,
                        r.y + 19.0 * s,
                        11.5 * s,
                        Weight::Regular,
                        WHITE,
                        0.55,
                    );
                }
            }
        }
    }

    Some(layer(p, d.x, d.y))
}

/* ------------------------------------------------------------------ 面板 */

/// One video row of the 此电脑 list: real thumbnail, two-line name, status
/// line. 我的播单 draws its entries with exactly this function, so both pages
/// look the same and the rows line up with the panel's left edge.
#[allow(clippy::too_many_arguments)]
fn video_row(
    list: &mut Pixmap,
    l: &Layout,
    r: Rect,
    row: &ViewRow,
    hovered: bool,
    star_hint: bool,
    thumbs: &std::collections::HashMap<String, Thumb>,
    fonts: &Fonts,
    s: f32,
) {
    if row.active {
        fill(list, rrect(r.x, r.y + 2.0 * s, r.w, r.h - 4.0 * s, 8.0 * s), &solid(rgba(WHITE, 0.10)));
    } else if hovered {
        fill(list, rrect(r.x, r.y + 2.0 * s, r.w, r.h - 4.0 * s, 8.0 * s), &solid(rgba(WHITE, 0.055)));
    }

    let tw = l.thumb_w;
    let th = l.thumb_h;
    let tx = r.x + 7.0 * s;
    let ty = r.y + (r.h - th) / 2.0;
    fill(list, rrect(tx, ty, tw, th, 6.0 * s), &solid(Color::from_rgba8(0x1B, 0x1B, 0x21, 255)));
    let mut drew = false;
    if let Some(t) = thumbs.get(&row.path)
        && let Some(tp) = rounded_thumb(t, 6.0 * s)
    {
        let (dw, dh) = (tp.width() as f32, tp.height() as f32);
        list.draw_pixmap(
            (tx + (tw - dw) / 2.0).round() as i32,
            (ty + (th - dh) / 2.0).round() as i32,
            tp.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        drew = true;
    }
    if !drew {
        play_glyph(list, tx + tw / 2.0, ty + th / 2.0, s);
    }
    if !row.badge.is_empty() {
        let px = 9.0 * s;
        let bw = fonts.measure(&row.badge, px, Weight::Regular) + 8.0 * s;
        let bh = 13.0 * s;
        let bx = tx + tw - bw - 4.0 * s;
        let by = ty + th - bh - 4.0 * s;
        fill(list, rrect(bx, by, bw, bh, 3.0 * s), &solid(Color::from_rgba8(0, 0, 0, 190)));
        let lw = list.width();
        fonts.draw(list.data_mut(), lw, &row.badge, bx + 4.0 * s, by + bh - 3.6 * s, px, Weight::Regular, [0xF0, 0xF0, 0xF4], 1.0);
    }

    let text_x = tx + tw + 10.0 * s;
    let text_w = (r.x + r.w - 8.0 * s - text_x).max(20.0);
    let px = 12.5 * s;
    let (line1, line2) = wrap_two(fonts, &row.name, px, Weight::Regular, text_w);
    let lw = list.width();
    let y1 = if line2.is_empty() { r.y + 28.0 * s } else { r.y + 21.0 * s };
    fonts.draw(list.data_mut(), lw, &line1, text_x, y1, px, Weight::Regular, WHITE, 0.94);
    if !line2.is_empty() {
        fonts.draw(list.data_mut(), lw, &line2, text_x, y1 + 14.5 * s, px, Weight::Regular, WHITE, 0.94);
    }

    let status_y = r.y + r.h - 13.0 * s;
    if star_hint {
        let sx = r.x + r.w - 17.0 * s;
        let sy = r.center_y();
        if row.fav {
            star(list, sx, sy, s, accent(1.0));
        } else if hovered {
            star(list, sx, sy, s, rgba(WHITE, 0.32));
        }
    }
    match row.status {
        RowStatus::Playing => {
            for (k, hgt) in [(0.0f32, 4.0f32), (3.2, 8.0), (6.4, 5.5), (9.6, 3.0)] {
                fill(
                    list,
                    rrect(text_x + k * s, status_y - hgt * s, 1.7 * s, hgt * s, 0.85 * s),
                    &solid(accent(1.0)),
                );
            }
            fonts.draw(
                list.data_mut(),
                lw,
                "正在播放",
                text_x + 14.0 * s,
                status_y,
                11.0 * s,
                Weight::Regular,
                [0x9A, 0x9A, 0xA6],
                1.0,
            );
        }
        RowStatus::Unplayed => {
            fonts.draw(
                list.data_mut(),
                lw,
                "未播放",
                text_x,
                status_y,
                11.0 * s,
                Weight::Regular,
                [0x85, 0x85, 0x8F],
                1.0,
            );
        }
    }
}

/// The AI strip: a header with the ↻ that re-reads the module list, one card
/// per module, and the path of the list at the foot.
fn ai_panel(v: &View, fonts: &Fonts) -> Option<Layer> {
    let l = &v.layout;
    if l.ai.w <= 0.0 {
        return None;
    }
    let s = l.scale;
    let mut p = new_pixmap(l.ai.w, l.ai.h)?;
    let ox = l.ai.x;
    let local = |r: Rect| Rect { x: r.x - ox, ..r };
    let width = p.width();

    fill(
        &mut p,
        rrect(0.0, 0.0, l.ai.w, l.ai.h, 0.0),
        &solid(Color::from_rgba8(PANEL_BG.0, PANEL_BG.1, PANEL_BG.2, 255)),
    );
    // The hairline is on the inside edge: with the list open on the left the
    // strip is at the far right, alone or beside the list.
    fill(&mut p, rrect(0.0, 0.0, 1.0, l.ai.h, 0.0), &solid(rgba(WHITE, 0.07)));

    // Header.
    fonts.draw(p.data_mut(), width, "AI", 16.0 * s, 28.0 * s, 14.0 * s, Weight::Semibold, WHITE, 0.96);
    let hot = matches!(v.hover, Some(Target::AiReload));
    let r = local(l.ai_reload);
    if hot {
        fill(&mut p, rrect(r.x, r.y, r.w, r.h, 6.0 * s), &solid(rgba(WHITE, 0.10)));
    }
    let (cx, cy) = (r.center_x(), r.center_y());
    let rr = 6.5 * s;
    let mut pb = PathBuilder::new();
    for i in 0..=24 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::TAU * 0.82) / 24.0;
        let (x, y) = (cx + rr * a.cos(), cy + rr * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    stroke(&mut p, pb.finish(), &solid(rgba(WHITE, 0.8)), 1.5 * s);
    // Arrow head at the open end of the ring.
    let tip = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * 0.82;
    let (tx, ty) = (cx + rr * tip.cos(), cy + rr * tip.sin());
    let mut hd = PathBuilder::new();
    hd.move_to(tx - 3.2 * s, ty - 1.0 * s);
    hd.line_to(tx + 0.6 * s, ty + 0.4 * s);
    hd.line_to(tx - 0.8 * s, ty + 3.6 * s);
    stroke(&mut p, hd.finish(), &solid(rgba(WHITE, 0.8)), 1.5 * s);

    // The + left of the ↻ imports an outside module file.
    let hot_add = matches!(v.hover, Some(Target::AiAdd));
    let a = local(l.ai_add);
    if hot_add {
        fill(&mut p, rrect(a.x, a.y, a.w, a.h, 6.0 * s), &solid(rgba(WHITE, 0.10)));
    }
    let (ax, ay) = (a.center_x(), a.center_y());
    let arm = 6.0 * s;
    let plus = if hot_add { rgba(WHITE, 1.0) } else { rgba(WHITE, 0.8) };
    let mut hb = PathBuilder::new();
    hb.move_to(ax - arm, ay);
    hb.line_to(ax + arm, ay);
    stroke(&mut p, hb.finish(), &solid(plus), 1.6 * s);
    let mut vb = PathBuilder::new();
    vb.move_to(ax, ay - arm);
    vb.line_to(ax, ay + arm);
    stroke(&mut p, vb.finish(), &solid(plus), 1.6 * s);

    fill(&mut p, rrect(6.0 * s, 44.0 * s, (l.ai.w - 12.0 * s).max(0.0), 1.0, 0.5), &solid(rgba(WHITE, 0.06)));

    // Modules.
    let area = local(l.ai_list);
    if v.ai_rows.is_empty() {
        let text = "还没有模块";
        let px = 12.0 * s;
        let tw = fonts.measure(text, px, Weight::Regular);
        fonts.draw(
            p.data_mut(),
            width,
            text,
            (l.ai.w - tw) / 2.0,
            area.y + 48.0 * s,
            px,
            Weight::Regular,
            [0x7E, 0x7E, 0x8A],
            1.0,
        );
        let hint = "在外部清单里加一条即可";
        let hw = fonts.measure(hint, 11.0 * s, Weight::Regular);
        fonts.draw(
            p.data_mut(),
            width,
            hint,
            (l.ai.w - hw) / 2.0,
            area.y + 70.0 * s,
            11.0 * s,
            Weight::Regular,
            [0x70, 0x70, 0x7C],
            1.0,
        );
    }
    let card_w = (l.ai.w - 16.0 * s).max(0.0);
    for (i, row) in v.ai_rows.iter().enumerate() {
        let y = area.y + i as f32 * l.ai_row_h;
        if y >= area.y + area.h {
            break;
        }
        let card = Rect { x: 8.0 * s, y: y + 3.0 * s, w: card_w, h: l.ai_row_h - 8.0 * s };
        let hot = matches!(v.hover, Some(Target::AiTool(j)) if j == i);
        fill(
            &mut p,
            rrect(card.x, card.y, card.w, card.h, 8.0 * s),
            &solid(rgba(WHITE, if hot { 0.11 } else { 0.055 })),
        );
        if hot {
            stroke(&mut p, rrect(card.x, card.y, card.w, card.h, 8.0 * s), &solid(accent(0.55)), 1.0 * s);
        }
        // A little spark marks every module; the one just run turns blue.
        let ran = v.ai_last.as_deref() == Some(row.name.as_str());
        let ink = if ran { [0x8C, 0xC0, 0xFF] } else { [0xA8, 0xA8, 0xB6] };
        spark(&mut p, card.x + 14.0 * s, card.y + 17.0 * s, 5.0 * s, rgba(ink, 1.0));
        let name = ellipsize(fonts, &row.name, 12.5 * s, Weight::Semibold, card.w - 34.0 * s);
        fonts.draw(p.data_mut(), width, &name, card.x + 26.0 * s, card.y + 21.0 * s, 12.5 * s, Weight::Semibold, WHITE, 0.96);
        let desc = if row.desc.is_empty() { row.name.clone() } else { row.desc.clone() };
        let (l1, l2) = wrap_two(fonts, &desc, 11.0 * s, Weight::Regular, card.w - 26.0 * s);
        for (k, line) in [l1, l2].iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            fonts.draw(
                p.data_mut(),
                width,
                line,
                card.x + 26.0 * s,
                card.y + 40.0 * s + k as f32 * 14.0 * s,
                11.0 * s,
                Weight::Regular,
                [0x8E, 0x8E, 0x9C],
                1.0,
            );
        }
    }

    // Foot: where the list lives. Clicking it opens that file.
    if !v.ai_path.is_empty() {
        let px = 10.0 * s;
        let hot = matches!(v.hover, Some(Target::AiEdit));
        let text = ellipsize(fonts, &v.ai_path, px, Weight::Regular, l.ai.w - 20.0 * s);
        fonts.draw(
            p.data_mut(),
            width,
            &text,
            10.0 * s,
            l.ai.h - 12.0 * s,
            px,
            Weight::Regular,
            if hot { [0xB0, 0xB0, 0xC0] } else { [0x66, 0x66, 0x74] },
            1.0,
        );
    }
    ai_menu_overlay(&mut p, v, fonts, l.ai.x);
    Some(layer(p, l.ai.x, 0.0))
}

/// Draws the module context menu on top of the AI strip's pixmap.
fn ai_menu_overlay(p: &mut Pixmap, v: &View, fonts: &Fonts, ox: f32) {
    let Some((m, rows)) = &v.ai_ctx_menu else { return };
    let s = v.layout.scale;
    let r = Rect { x: m.x - ox, ..*m };
    fill(p, rrect(r.x, r.y, r.w, r.h, 9.0 * s), &solid(Color::from_rgba8(0x1C, 0x1C, 0x22, 252)));
    stroke(p, rrect(r.x, r.y, r.w, r.h, 9.0 * s), &solid(rgba(WHITE, 0.12)), 1.0 * s);
    let width = p.width();
    let px = 12.5 * s;
    const LABELS: [&str; 2] = ["在清单里编辑", "删除这个模块"];
    for (i, row) in rows.iter().enumerate() {
        let lr = Rect { x: row.x - ox, y: row.y, ..*row };
        let hovered = matches!(v.hover, Some(Target::AiMenuRow(k)) if k == i);
        if hovered {
            fill(p, rrect(lr.x, lr.y, lr.w, lr.h, 6.0 * s), &solid(rgba(WHITE, 0.09)));
        }
        if i == 1 {
            fill(p, rrect(lr.x + 3.0 * s, lr.y - 2.0 * s, lr.w - 6.0 * s, 1.0, 0.5), &solid(rgba(WHITE, 0.09)));
        }
        let color = if i == 1 { [0xE8, 0x6A, 0x6A] } else { [0xE4, 0xE4, 0xEC] };
        fonts.draw(p.data_mut(), width, LABELS[i], lr.x + 9.0 * s, lr.center_y() + 4.4 * s, px, Weight::Regular, color, 1.0);
    }
}

fn playlist(v: &View, fonts: &Fonts, thumbs: &std::collections::HashMap<String, Thumb>) -> Option<Layer> {
    let l = &v.layout;
    if l.panel.w <= 0.0 {
        return None;
    }
    let s = l.scale;
    let mut p = new_pixmap(l.panel.w, l.panel.h)?;
    let ox = l.panel.x;
    let local = |r: Rect| Rect { x: r.x - ox, ..r };

    fill(
        &mut p,
        rrect(0.0, 0.0, l.panel.w, l.panel.h, 0.0),
        &solid(Color::from_rgba8(PANEL_BG.0, PANEL_BG.1, PANEL_BG.2, 255)),
    );
    fill(&mut p, rrect(0.0, 0.0, 1.0, l.panel.h, 0.0), &solid(rgba(WHITE, 0.07)));

    let width = p.width();
    // With the list on the left the header buttons sit at the left edge, so the
    // title takes the right end: the strip mirrors as a whole.
    let title = "播放列表";
    let tpx = 14.0 * s;
    let tw = fonts.measure(title, tpx, Weight::Semibold);
    let tx = if l.panel.x <= 0.5 { l.panel.w - 16.0 * s - tw } else { 16.0 * s };
    fonts.draw(p.data_mut(), width, title, tx, 28.0 * s, tpx, Weight::Semibold, WHITE, 0.96);
    // Four header buttons, right to left: view, sort, history, incognito.
    for (r, kind) in [
        (local(l.panel_view), 0u8),
        (local(l.panel_sort), 1),
        (local(l.panel_history), 2),
        (local(l.panel_incognito), 3),
    ] {
        let (target, on) = match kind {
            0 => (Target::PanelView, false),
            1 => (Target::PanelSort, v.sort_open),
            2 => (Target::PanelHistory, v.tab == Tab::History),
            _ => (Target::PanelIncognito, v.incognito),
        };
        if on || matches!(v.hover, Some(t) if t == target) {
            fill(&mut p, rrect(r.x, r.y, r.w, r.h, 6.0 * s), &solid(rgba(WHITE, if on { 0.16 } else { 0.10 })));
        }
        let (cx, cy) = (r.center_x(), r.center_y());
        let paint = if on { solid(accent(1.0)) } else { solid(rgba(WHITE, 0.82)) };
        match kind {
            0 => view_icon(&mut p, cx, cy, s, &paint, v.view),
            1 => sort_icon(&mut p, cx, cy, s, &paint),
            2 => clock(&mut p, cx, cy, s, &paint),
            _ => mask_icon(&mut p, cx, cy, s, &paint),
        }
    }

    if v.tab != Tab::History {
        for (r, label, active) in [
            (local(l.tab_local), "此电脑", v.tab == Tab::Local),
            (local(l.tab_fav), "我的播单", v.tab == Tab::Fav),
        ] {
            let px = 13.0 * s;
            let tw = fonts.measure(label, px, Weight::Regular);
            let color = if active { WHITE } else { [0x8A, 0x8A, 0x96] };
            fonts.draw(p.data_mut(), width, label, r.x, r.center_y() + 4.5 * s, px, Weight::Regular, color, 1.0);
            if active {
                fill(&mut p, rrect(r.x - 2.0 * s, r.y + r.h - 2.0 * s, tw + 4.0 * s, 2.0 * s, 1.0 * s), &solid(accent(1.0)));
            }
        }
    }

    if v.tab == Tab::Fav {
        let area = local(l.list_area);
        let panel_w = p.width() as f32;
        if v.fav.is_empty() {
            let icon = local(l.empty_icon);
            folder_plus(&mut p, icon, s, &solid(rgba(WHITE, 0.62)));
            let px = 11.5 * s;
            let text = "点击下方按钮创建播单";
            let tw = fonts.measure(text, px, Weight::Regular);
            let y = local(l.empty_video).center_y() + 4.0 * s;
            let lw = p.width();
            fonts.draw(p.data_mut(), lw, text, (panel_w - tw) / 2.0, y, px, Weight::Regular, [0x7E, 0x7E, 0x8A], 1.0);
        }
        let mut list = new_pixmap(area.w, area.h)?;
        let lw = list.width();
        for (row, r) in v.fav.iter().zip(v.fav_rects.iter()) {
            let rr = Rect { x: r.x - ox, y: r.y - area.y, ..*r };
            match row {
                ViewFavRow::List { index, name, count, open, editing } => {
                    let hot = matches!(v.hover, Some(Target::FavList(x) | Target::ListMore(x, _)) if x == *index);
                    if hot || *open {
                        fill(&mut list, rrect(rr.x, rr.y + 3.0 * s, rr.w, rr.h - 6.0 * s, 7.0 * s), &solid(rgba(WHITE, if *open { 0.09 } else { 0.06 })));
                    }
                    // Chevron: right when collapsed, down when open.
                    let cx = rr.x + 12.0 * s;
                    let cy = rr.center_y();
                    let mut pb = PathBuilder::new();
                    if *open {
                        pb.move_to(cx - 3.0 * s, cy - 1.5 * s);
                        pb.line_to(cx, cy + 1.5 * s);
                        pb.line_to(cx + 3.0 * s, cy - 1.5 * s);
                    } else {
                        pb.move_to(cx - 1.5 * s, cy - 3.0 * s);
                        pb.line_to(cx + 1.5 * s, cy);
                        pb.line_to(cx - 1.5 * s, cy + 3.0 * s);
                    }
                    stroke(&mut list, pb.finish(), &solid(rgba(WHITE, 0.75)), 1.4 * s);
                    if *editing {
                        // The name in place, as a text field with a caret.
                        let px = 12.5 * s;
                        let shown = if !v.pl_edit_text.is_empty() {
                            v.pl_edit_text.clone()
                        } else if name.is_empty() {
                            "命名播单".to_owned()
                        } else {
                            // Renaming: the old name shows greyed as a hint.
                            name.clone()
                        };
                        let color = if v.pl_edit_text.is_empty() { [0x70, 0x70, 0x7C] } else { WHITE };
                        let max = (rr.w - 60.0 * s).max(30.0);
                        let text = ellipsize(fonts, &shown, px, Weight::Regular, max);
                        let tx = rr.x + 22.0 * s;
                        let tw = fonts.measure(&text, px, Weight::Regular);
                        fonts.draw(list.data_mut(), lw, &text, tx, cy + 4.4 * s, px, Weight::Regular, color, 1.0);
                        fill(
                            &mut list,
                            rrect(tx + tw + 1.5 * s, cy - 7.0 * s, 1.5 * s, 14.0 * s, 0.75),
                            &solid(accent(1.0)),
                        );
                    } else {
                        let px = 12.5 * s;
                        let max = (rr.w - 90.0 * s).max(30.0);
                        let text = ellipsize(fonts, name, px, Weight::Regular, max);
                        fonts.draw(list.data_mut(), lw, &text, rr.x + 22.0 * s, cy + 4.4 * s, px, Weight::Regular, WHITE, 0.94);
                    }
                    if hot && !*editing {
                        for (k, b) in l.list_row_buttons(*r).iter().enumerate() {
                            let b = Rect { x: b.x - ox, y: b.y - area.y, ..*b };
                            let lit = matches!(v.hover, Some(Target::ListMore(x, j)) if x == *index && j == k);
                            if lit {
                                fill(&mut list, rrect(b.x, b.y, b.w, b.h, 5.0 * s), &solid(rgba(WHITE, 0.12)));
                            }
                            let paint = solid(if lit { accent(1.0) } else { rgba(WHITE, 0.78) });
                            let (bx, by) = (b.center_x(), b.center_y());
                            match k {
                                0 => sort_icon(&mut list, bx, by, s, &paint),
                                1 => pencil_icon(&mut list, bx, by, s, &paint),
                                2 => trash_icon(&mut list, bx, by, s, &paint),
                                _ => plus_icon(&mut list, bx, by, s, &paint),
                            }
                        }
                    } else if !*editing {
                        let px = 11.0 * s;
                        let text = format!("共{count}个");
                        let tw = fonts.measure(&text, px, Weight::Regular);
                        fonts.draw(
                            list.data_mut(),
                            lw,
                            &text,
                            rr.x + rr.w - 12.0 * s - tw,
                            cy + 4.0 * s,
                            px,
                            Weight::Regular,
                            [0x85, 0x85, 0x8F],
                            1.0,
                        );
                    }
                }
                ViewFavRow::Entry { list: li, item: j, row: entry } => {
                    let hov = matches!(v.hover, Some(Target::FavEntry(x, y)) if x == *li && y == *j);
                    let dragging = v.pl_drag == Some((*li, *j));
                    // Drawn on the entry's own canvas and pasted back: when the
                    // row is half scrolled out, the clip falls on the picture
                    // and the name with it, instead of leaving a name floating
                    // over the row above.
                    let at = rr;
                    let Some(mut rowp) = new_pixmap(at.w, at.h) else { continue };
                    let rr = Rect { x: 0.0, y: 0.0, w: at.w, h: at.h };
                    match v.view {
                        ViewMode::Text => {
                            // One plain line, no thumbnail, flush with the edge.
                            if entry.active {
                                fill(&mut rowp, rrect(rr.x, rr.y + 1.0 * s, rr.w, rr.h - 2.0 * s, 6.0 * s), &solid(rgba(WHITE, 0.08)));
                                fill(&mut rowp, rrect(rr.x + 2.0 * s, rr.center_y() - 6.0 * s, 2.5 * s, 12.0 * s, 1.2), &solid(accent(1.0)));
                            } else if hov || dragging {
                                fill(&mut rowp, rrect(rr.x, rr.y + 1.0 * s, rr.w, rr.h - 2.0 * s, 6.0 * s), &solid(rgba(WHITE, 0.05)));
                            }
                            let px = 12.0 * s;
                            let lw2 = rowp.width();
                            let mut text_w = rr.w - 26.0 * s;
                            if !entry.badge.is_empty() {
                                let bw = fonts.measure(&entry.badge, 10.5 * s, Weight::Regular);
                                fonts.draw(
                                    rowp.data_mut(),
                                    lw2,
                                    &entry.badge,
                                    rr.x + rr.w - 10.0 * s - bw,
                                    rr.center_y() + 3.8 * s,
                                    10.5 * s,
                                    Weight::Regular,
                                    [0x7E, 0x7E, 0x8A],
                                    1.0,
                                );
                                text_w -= bw + 8.0 * s;
                            }
                            let text = ellipsize(fonts, &entry.name, px, Weight::Regular, text_w.max(20.0));
                            fonts.draw(
                                rowp.data_mut(),
                                lw2,
                                &text,
                                rr.x + 12.0 * s,
                                rr.center_y() + 4.2 * s,
                                px,
                                Weight::Regular,
                                if entry.active { [0x5C, 0x9C, 0xFF] } else { [0xD6, 0xD6, 0xDE] },
                                1.0,
                            );
                        }
                        ViewMode::Preview => {
                            // Exactly the 此电脑 row: big thumbnail, two-line name, status.
                            video_row(&mut rowp, l, rr, entry, hov || dragging, false, thumbs, fonts, s);
                        }
                        ViewMode::Grid => {
                            // A two-column card: picture on top, one-line name.
                            let hot = hov || dragging;
                            if hot || entry.active {
                                fill(&mut rowp, rrect(rr.x + 1.0 * s, rr.y + 1.0 * s, rr.w - 2.0 * s, rr.h - 2.0 * s, 7.0 * s), &solid(rgba(WHITE, 0.07)));
                            }
                            let th = rr.w * 9.0 / 16.0;
                            fill(&mut rowp, rrect(rr.x + 2.0 * s, rr.y + 2.0 * s, rr.w - 4.0 * s, th, 6.0 * s), &solid(Color::from_rgba8(0x1B, 0x1B, 0x21, 255)));
                            let mut drew = false;
                            if let Some(t) = thumbs.get(&entry.path)
                                && let Some(tp) = fit_thumb(t, rr.w - 4.0 * s, th, 6.0 * s)
                            {
                                let (dw, dh) = (tp.width() as f32, tp.height() as f32);
                                rowp.draw_pixmap(
                                    (rr.x + 2.0 * s + (rr.w - 4.0 * s - dw) / 2.0).round() as i32,
                                    (rr.y + 2.0 * s + (th - dh) / 2.0).round() as i32,
                                    tp.as_ref(),
                                    &PixmapPaint::default(),
                                    Transform::identity(),
                                    None,
                                );
                                drew = true;
                            }
                            if !drew {
                                play_glyph(&mut rowp, rr.center_x(), rr.y + 2.0 * s + th / 2.0, s);
                            }
                            if entry.active {
                                stroke(&mut rowp, rrect(rr.x + 2.0 * s, rr.y + 2.0 * s, rr.w - 4.0 * s, th, 6.0 * s), &solid(accent(0.85)), 1.5 * s);
                            }
                            let px = 11.0 * s;
                            let lw2 = rowp.width();
                            let text = ellipsize(fonts, &entry.name, px, Weight::Regular, (rr.w - 8.0 * s).max(20.0));
                            fonts.draw(
                                rowp.data_mut(),
                                lw2,
                                &text,
                                rr.x + 4.0 * s,
                                rr.y + th + 17.0 * s,
                                px,
                                Weight::Regular,
                                if entry.active { [0x5C, 0x9C, 0xFF] } else { [0xD6, 0xD6, 0xDE] },
                                1.0,
                            );
                        }
                    }
                    list.draw_pixmap(
                        at.x.round() as i32,
                        at.y.round() as i32,
                        rowp.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
        // Where a dragged entry would land: a blue line between rows.
        if let Some((li, k)) = v.pl_drop {
            let at = v
                .fav
                .iter()
                .zip(v.fav_rects.iter())
                .find_map(|(row, r)| match row {
                    ViewFavRow::Entry { list, item, .. } if *list == li && *item == k => Some(r.y),
                    _ => None,
                })
                .or_else(|| {
                    // Past the last entry: under it.
                    v.fav
                        .iter()
                        .zip(v.fav_rects.iter())
                        .filter_map(|(row, r)| match row {
                            ViewFavRow::Entry { list, .. } if *list == li => Some(r.y + r.h),
                            _ => None,
                        })
                        .next_back()
                });
            if let Some(y) = at {
                let lx = l.list_area.x - ox + 10.0 * s;
                let lwid = (l.list_area.w - 20.0 * s).max(40.0);
                fill(&mut list, rrect(lx, y - area.y - 1.0 * s, lwid, 2.0 * s, 1.0 * s), &solid(accent(1.0)));
            }
        }
        p.draw_pixmap(
            area.x.round() as i32,
            area.y.round() as i32,
            list.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        // The round "+" that makes a new list.
        let nb = local(l.new_list);
        let on = matches!(v.hover, Some(Target::NewList));
        fill(&mut p, rrect(nb.x, nb.y, nb.w, nb.h, 9.0 * s), &solid(rgba(WHITE, if on { 0.16 } else { 0.09 })));
        make_list_icon(&mut p, nb.center_x(), nb.center_y(), s, &solid(rgba(WHITE, if on { 1.0 } else { 0.8 })));
        list_menu_overlay(&mut p, v, fonts, ox);
        sort_menu_overlay(&mut p, v, fonts, ox);
        ctx_menu_overlay(&mut p, v, fonts, ox);
        tooltip_overlay(&mut p, v, fonts, ox);
        return Some(layer(p, ox, 0.0));
    }
    if v.tab == Tab::History {
        // One page: 本地记录, the X that leaves it, group headings and rows.
        let title = local(l.hist_title);
        let px = 13.0 * s;
        let tw = fonts.measure("本地记录", px, Weight::Regular);
        fonts.draw(p.data_mut(), width, "本地记录", title.x, title.center_y() + 4.5 * s, px, Weight::Regular, WHITE, 0.96);
        fill(&mut p, rrect(title.x - 2.0 * s, title.y + title.h - 2.0 * s, tw + 4.0 * s, 2.0 * s, 1.0 * s), &solid(accent(1.0)));
        let xr = local(l.hist_close);
        if matches!(v.hover, Some(Target::HistoryClose)) {
            fill(&mut p, rrect(xr.x, xr.y, xr.w, xr.h, 6.0 * s), &solid(rgba(WHITE, 0.10)));
        }
        let (cx, cy) = (xr.center_x(), xr.center_y());
        let r = 5.0 * s;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - r, cy - r);
        pb.line_to(cx + r, cy + r);
        pb.move_to(cx + r, cy - r);
        pb.line_to(cx - r, cy + r);
        stroke(&mut p, pb.finish(), &solid(rgba(WHITE, 0.75)), 1.4 * s);

        let area = local(l.list_area);
        if v.hist.iter().all(|r| r.index.is_none()) {
            let px = 11.5 * s;
            let text = "还没有播放记录";
            let tw = fonts.measure(text, px, Weight::Regular);
            let y = local(l.empty_video).center_y() + 4.0 * s;
            fonts.draw(p.data_mut(), width, text, (area.w - tw) / 2.0, y, px, Weight::Regular, [0x7E, 0x7E, 0x8A], 1.0);
        }
        let mut list = new_pixmap(area.w, area.h)?;
        let lw = list.width();
        for row in &v.hist {
            let rect = Rect { x: row.rect.x - ox, y: row.rect.y - area.y, ..row.rect };
            if let Some(group) = row.group {
                fonts.draw(
                    list.data_mut(),
                    lw,
                    group,
                    rect.x + 12.0 * s,
                    rect.y + rect.h - 8.0 * s,
                    11.5 * s,
                    Weight::Regular,
                    [0x8E, 0x8E, 0x9A],
                    1.0,
                );
                continue;
            }
            let Some(index) = row.index else { continue };
            let hovered = matches!(v.hover, Some(Target::Item(i)) if i == index);
            let rr = Rect { x: rect.x + 4.0 * s, w: rect.w - 8.0 * s, ..rect };
            if row.active {
                fill(&mut list, rrect(rr.x, rr.y + 2.0 * s, rr.w, rr.h - 4.0 * s, 8.0 * s), &solid(rgba(WHITE, 0.09)));
                fill(&mut list, rrect(rr.x + 2.0 * s, rr.center_y() - 15.0 * s, 2.5 * s, 30.0 * s, 1.2), &solid(accent(1.0)));
            } else if hovered {
                fill(&mut list, rrect(rr.x, rr.y + 2.0 * s, rr.w, rr.h - 4.0 * s, 8.0 * s), &solid(rgba(WHITE, 0.05)));
            }
            let tw = l.thumb_w * 0.78;
            let th = l.thumb_h * 0.78;
            let tx = rr.x + 10.0 * s;
            let ty = rr.y + (rr.h - th) / 2.0;
            fill(&mut list, rrect(tx, ty, tw, th, 5.0 * s), &solid(Color::from_rgba8(0x1B, 0x1B, 0x21, 255)));
            let mut drew = false;
            if let Some(t) = thumbs.get(&row.path)
                && let Some(tp) = fit_thumb(t, tw, th, 5.0 * s)
            {
                let (dw, dh) = (tp.width() as f32, tp.height() as f32);
                list.draw_pixmap(
                    (tx + (tw - dw) / 2.0).round() as i32,
                    (ty + (th - dh) / 2.0).round() as i32,
                    tp.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
                drew = true;
            }
            if !drew {
                play_glyph(&mut list, tx + tw / 2.0, ty + th / 2.0, s);
            }
            // Status on the right: 已播完 / 已播放 N%.
            let px = 10.5 * s;
            let sw = fonts.measure(&row.status, px, Weight::Regular);
            fonts.draw(
                list.data_mut(),
                lw,
                &row.status,
                rr.x + rr.w - 12.0 * s - sw,
                rr.center_y() + 3.8 * s,
                px,
                Weight::Regular,
                [0x8A, 0x8A, 0x96],
                1.0,
            );
            let text_x = tx + tw + 10.0 * s;
            let text_w = (rr.x + rr.w - 24.0 * s - sw - text_x).max(20.0);
            let px = 12.0 * s;
            let (line1, line2) = wrap_two(fonts, &row.name, px, Weight::Regular, text_w);
            let color = if row.active { [0x5C, 0x9C, 0xFF] } else { WHITE };
            let y1 = if line2.is_empty() { rr.center_y() + 4.4 * s } else { rr.center_y() - 3.0 * s };
            fonts.draw(list.data_mut(), lw, &line1, text_x, y1, px, Weight::Regular, color, 0.94);
            if !line2.is_empty() {
                fonts.draw(list.data_mut(), lw, &line2, text_x, y1 + 14.5 * s, px, Weight::Regular, color, 0.94);
            }
        }
        p.draw_pixmap(
            area.x.round() as i32,
            area.y.round() as i32,
            list.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        // 清空历史: only offered when there is something to clear.
        if v.hist.iter().any(|r| r.index.is_some()) {
            let b = local(l.hist_clear);
            let on = matches!(v.hover, Some(Target::HistoryClear));
            fill(&mut p, rrect(b.x, b.y, b.w, b.h, 8.0 * s), &solid(rgba(WHITE, if on { 0.16 } else { 0.08 })));
            let text = "清空历史";
            let px = 11.5 * s;
            let tw = fonts.measure(text, px, Weight::Regular);
            fonts.draw(
                p.data_mut(),
                width,
                text,
                b.center_x() - tw / 2.0,
                b.center_y() + 4.0 * s,
                px,
                Weight::Regular,
                WHITE,
                0.92,
            );
        }
        ctx_menu_overlay(&mut p, v, fonts, ox);
        tooltip_overlay(&mut p, v, fonts, ox);
        return Some(layer(p, ox, 0.0));
    }
    let area = local(l.list_area);
    let rows = match v.view {
        ViewMode::Grid => Vec::new(),
        ViewMode::Preview => l.rows(v.rows.len(), v.scroll_offset, l.row_h),
        ViewMode::Text => l.rows(v.rows.len(), v.scroll_offset, l.text_row_h),
    };
    let cards = if v.view == ViewMode::Grid { l.cards(v.rows.len(), v.scroll_offset) } else { Vec::new() };
    if v.rows.is_empty() {
        // One big folder-plus and the two ways in, as the reference does.
        let icon = local(l.empty_icon);
        folder_plus(&mut p, icon, s, &solid(rgba(WHITE, 0.62)));
        let lead = if v.tab == Tab::History { "还没有播放记录" } else { "添加视频、" };
        let px = 11.5 * s;
        let lw = p.width();
        let mid = width as f32 / 2.0;
        let y = local(l.empty_video).center_y() + 4.0 * s;
        if v.tab == Tab::History {
            let tw = fonts.measure(lead, px, Weight::Regular);
            fonts.draw(p.data_mut(), lw, lead, mid - tw / 2.0, y, px, Weight::Regular, [0x7E, 0x7E, 0x8A], 1.0);
        } else {
            let vx = local(l.empty_video);
            let fx = local(l.empty_folder);
            let hover_v = matches!(v.hover, Some(Target::EmptyVideo));
            let hover_f = matches!(v.hover, Some(Target::EmptyFolder));
            let col = |on: bool| if on { [0x5C, 0x9C, 0xFF] } else { WHITE };
            // "添加视频、添加文件夹，或拖拽视频文件至窗口"
            let a = "添加视频";
            let b = "、";
            let c = "添加文件夹";
            let d = "，或";
            let e = "拖拽";
            let f = "视频文件至窗口";
            let (wa, wb, wc, wd, we, wf) = (
                fonts.measure(a, px, Weight::Regular),
                fonts.measure(b, px, Weight::Regular),
                fonts.measure(c, px, Weight::Regular),
                fonts.measure(d, px, Weight::Regular),
                fonts.measure(e, px, Weight::Regular),
                fonts.measure(f, px, Weight::Regular),
            );
            let total = wa + wb + wc + wd + we + wf;
            let mut x = (width as f32 - total) / 2.0;
            fonts.draw(p.data_mut(), lw, a, x, y, px, Weight::Regular, col(hover_v), 1.0);
            x += wa;
            fonts.draw(p.data_mut(), lw, b, x, y, px, Weight::Regular, [0x7E, 0x7E, 0x8A], 1.0);
            x += wb;
            fonts.draw(p.data_mut(), lw, c, x, y, px, Weight::Regular, col(hover_f), 1.0);
            x += wc;
            fonts.draw(p.data_mut(), lw, d, x, y, px, Weight::Regular, [0x7E, 0x7E, 0x8A], 1.0);
            x += wd;
            fonts.draw(p.data_mut(), lw, e, x, y, px, Weight::Regular, [0x9E, 0x9E, 0xAA], 1.0);
            x += we;
            fonts.draw(p.data_mut(), lw, f, x, y, px, Weight::Regular, [0x9E, 0x9E, 0xAA], 1.0);
            let _ = (vx, fx);
        }
        sort_menu_overlay(&mut p, v, fonts, ox);
        ctx_menu_overlay(&mut p, v, fonts, ox);
        tooltip_overlay(&mut p, v, fonts, ox);
        return Some(layer(p, ox, 0.0));
    }
    if v.view == ViewMode::Grid {
        let mut list = new_pixmap(area.w, area.h)?;
        for (i, r) in &cards {
            let Some(row) = v.rows.get(*i) else { continue };
            let r = Rect { x: r.x - ox, y: r.y - area.y, ..*r };
            let hovered = matches!(v.hover, Some(Target::Item(x)) if x == *i);
            if hovered {
                fill(&mut list, rrect(r.x, r.y, r.w, r.h, 8.0 * s), &solid(rgba(WHITE, 0.07)));
            }
            let th = r.w * 9.0 / 16.0;
            fill(&mut list, rrect(r.x, r.y, r.w, th, 7.0 * s), &solid(Color::from_rgba8(0x1B, 0x1B, 0x21, 255)));
            if let Some(t) = thumbs.get(&row.path)
                && let Some(tp) = fit_thumb(t, r.w, th, 7.0 * s)
            {
                let (dw, dh) = (tp.width() as f32, tp.height() as f32);
                list.draw_pixmap(
                    (r.x + (r.w - dw) / 2.0).round() as i32,
                    (r.y + (th - dh) / 2.0).round() as i32,
                    tp.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            } else {
                play_glyph(&mut list, r.x + r.w / 2.0, r.y + th / 2.0, s);
            }
            if row.active {
                stroke(&mut list, rrect(r.x, r.y, r.w, th, 7.0 * s), &solid(accent(0.85)), 1.6 * s);
            }
            if !row.badge.is_empty() {
                let px = 9.0 * s;
                let bw = fonts.measure(&row.badge, px, Weight::Regular) + 8.0 * s;
                let bh = 13.0 * s;
                let bx = r.x + r.w - bw - 4.0 * s;
                let by = r.y + th - bh - 4.0 * s;
                fill(&mut list, rrect(bx, by, bw, bh, 3.0 * s), &solid(Color::from_rgba8(0, 0, 0, 190)));
                let lw = list.width();
                fonts.draw(list.data_mut(), lw, &row.badge, bx + 4.0 * s, by + bh - 3.6 * s, px, Weight::Regular, [0xF0, 0xF0, 0xF4], 1.0);
            }
            let px = 11.5 * s;
            let lw = list.width();
            let (line1, line2) = wrap_two(fonts, &row.name, px, Weight::Regular, r.w - 4.0 * s);
            let color = if row.active { [0x5C, 0x9C, 0xFF] } else { WHITE };
            fonts.draw(list.data_mut(), lw, &line1, r.x + 2.0 * s, r.y + th + 15.0 * s, px, Weight::Regular, color, 0.92);
            if !line2.is_empty() {
                fonts.draw(list.data_mut(), lw, &line2, r.x + 2.0 * s, r.y + th + 29.0 * s, px, Weight::Regular, color, 0.92);
            }
        }
        p.draw_pixmap(
            area.x.round() as i32,
            area.y.round() as i32,
            list.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        sort_menu_overlay(&mut p, v, fonts, ox);
        ctx_menu_overlay(&mut p, v, fonts, ox);
        tooltip_overlay(&mut p, v, fonts, ox);
        return Some(layer(p, ox, 0.0));
    }
    if rows.is_empty() {
        sort_menu_overlay(&mut p, v, fonts, ox);
        ctx_menu_overlay(&mut p, v, fonts, ox);
        tooltip_overlay(&mut p, v, fonts, ox);
        return Some(layer(p, ox, 0.0));
    }

    if v.view == ViewMode::Text {
        // Plain one-line list: no thumbnails, just the name and the length.
        let mut list = new_pixmap(area.w, area.h)?;
        let lw = list.width();
        let px = 12.5 * s;
        for (i, r) in &rows {
            let Some(row) = v.rows.get(*i) else { continue };
            let r = Rect { x: r.x - ox, y: r.y - area.y, ..*r };
            let hovered = matches!(v.hover, Some(Target::Item(x)) if x == *i);
            if row.active {
                fill(&mut list, rrect(r.x, r.y + 1.0 * s, r.w, r.h - 2.0 * s, 6.0 * s), &solid(rgba(WHITE, 0.10)));
                fill(&mut list, rrect(r.x + 2.0 * s, r.center_y() - 7.0 * s, 2.5 * s, 14.0 * s, 1.2 * s), &solid(accent(1.0)));
            } else if hovered {
                fill(&mut list, rrect(r.x, r.y + 1.0 * s, r.w, r.h - 2.0 * s, 6.0 * s), &solid(rgba(WHITE, 0.055)));
            }
            let mut text_w = r.w - 26.0 * s;
            if !row.badge.is_empty() {
                let bw = fonts.measure(&row.badge, 10.5 * s, Weight::Regular);
                let bx = r.x + r.w - 12.0 * s - bw;
                fonts.draw(
                    list.data_mut(),
                    lw,
                    &row.badge,
                    bx,
                    r.center_y() + 4.0 * s,
                    10.5 * s,
                    Weight::Regular,
                    [0x85, 0x85, 0x8F],
                    1.0,
                );
                text_w -= bw + 10.0 * s;
            }
            let name = ellipsize(fonts, &row.name, px, Weight::Regular, text_w.max(20.0));
            fonts.draw(
                list.data_mut(),
                lw,
                &name,
                r.x + 12.0 * s,
                r.center_y() + 4.4 * s,
                px,
                Weight::Regular,
                if row.active { [0x5C, 0x9C, 0xFF] } else { WHITE },
                if row.active { 1.0 } else { 0.9 },
            );
        }
        p.draw_pixmap(
            area.x.round() as i32,
            area.y.round() as i32,
            list.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        sort_menu_overlay(&mut p, v, fonts, ox);
        ctx_menu_overlay(&mut p, v, fonts, ox);
        tooltip_overlay(&mut p, v, fonts, ox);
        return Some(layer(p, ox, 0.0));
    }

    let mut list = new_pixmap(area.w, area.h)?;
    let row_local = |r: Rect| Rect { x: r.x - ox, y: r.y - area.y, ..r };
    for (i, r) in &rows {
        let Some(row) = v.rows.get(*i) else { continue };
        let r = row_local(*r);
        let hovered = matches!(v.hover, Some(Target::Item(x)) if x == *i);
        video_row(&mut list, l, r, row, hovered, true, thumbs, fonts, s);
    }
    p.draw_pixmap(
        area.x.round() as i32,
        area.y.round() as i32,
        list.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    sort_menu_overlay(&mut p, v, fonts, ox);
    ctx_menu_overlay(&mut p, v, fonts, ox);
    tooltip_overlay(&mut p, v, fonts, ox);
    Some(layer(p, ox, 0.0))
}

/// Draws the open entry context menu on top of the panel pixmap.
fn ctx_menu_overlay(p: &mut Pixmap, v: &View, fonts: &Fonts, ox: f32) {
    let Some((m, rows)) = &v.ctx_menu else { return };
    let s = v.layout.scale;
    let r = Rect { x: m.x - ox, ..*m };
    fill(p, rrect(r.x, r.y, r.w, r.h, 9.0 * s), &solid(Color::from_rgba8(0x1C, 0x1C, 0x22, 252)));
    stroke(p, rrect(r.x, r.y, r.w, r.h, 9.0 * s), &solid(rgba(WHITE, 0.12)), 1.0 * s);
    let width = p.width();
    let px = 12.5 * s;
    const LABELS: [&str; 4] = ["播放", "打开文件所在位置", "从列表中删除", "删除文件"];
    for (i, row) in rows.iter().enumerate() {
        let lr = Rect { x: row.x - ox, y: row.y, ..*row };
        let hovered = matches!(v.hover, Some(Target::CtxRow(k)) if k == i);
        if hovered {
            fill(p, rrect(lr.x, lr.y, lr.w, lr.h, 6.0 * s), &solid(rgba(WHITE, 0.09)));
        }
        if i == 3 {
            // The destructive one is set apart by a hairline and a red label.
            fill(p, rrect(lr.x + 3.0 * s, lr.y - 2.0 * s, lr.w - 6.0 * s, 1.0, 0.5), &solid(rgba(WHITE, 0.09)));
        }
        let color = if i == 3 { [0xE8, 0x6A, 0x6A] } else { [0xE4, 0xE4, 0xEC] };
        fonts.draw(p.data_mut(), width, LABELS[i], lr.x + 9.0 * s, lr.center_y() + 4.4 * s, px, Weight::Regular, color, 1.0);
    }
}

/// Hover labels for the four playlist header buttons.
fn tooltip_overlay(p: &mut Pixmap, v: &View, fonts: &Fonts, ox: f32) {
    let l = &v.layout;
    let s = l.scale;
    let (btn, label) = match v.hover {
        Some(Target::PanelView) => (l.panel_view, v.view.next_label()),
        Some(Target::PanelSort) => (l.panel_sort, "排序"),
        Some(Target::PanelHistory) => (l.panel_history, "播放历史"),
        Some(Target::PanelIncognito) => {
            (l.panel_incognito, if v.incognito { "关闭无痕浏览" } else { "打开无痕浏览" })
        }
        _ => return,
    };
    if v.sort_open || v.ctx_menu.is_some() || btn.w <= 0.0 {
        return;
    }
    let px = 11.5 * s;
    let tw = fonts.measure(label, px, Weight::Regular);
    let w = tw + 20.0 * s;
    let h = 24.0 * s;
    let right = btn.x + btn.w - ox + 2.0 * s;
    let x = (right - w).clamp(6.0 * s, (l.panel.w - w - 6.0 * s).max(6.0 * s));
    let y = 44.0 * s + 4.0 * s;
    fill(p, rrect(x, y, w, h, 5.0 * s), &solid(Color::from_rgba8(0x4A, 0x4A, 0x54, 255)));
    stroke(p, rrect(x, y, w, h, 5.0 * s), &solid(rgba(WHITE, 0.14)), 1.0 * s);
    let lw = p.width();
    fonts.draw(p.data_mut(), lw, label, x + 10.0 * s, y + h - 7.0 * s, px, Weight::Regular, [0xF2, 0xF2, 0xF6], 1.0);
}

/// Draws a playlist's own sort menu, or its "add" menu.
fn list_menu_overlay(p: &mut Pixmap, v: &View, fonts: &Fonts, ox: f32) {
    let s = v.layout.scale;
    let (menu, rows, labels, check): (Rect, Vec<Rect>, Vec<&str>, bool) =
        if let Some((m, rows)) = &v.pl_sort {
            (*m, rows.clone(), Playlist::SORT.to_vec(), true)
        } else if let Some((m, rows)) = &v.pl_add {
            (*m, rows.clone(), vec!["添加视频", "添加文件夹"], false)
        } else {
            return;
        };
    let r = Rect { x: menu.x - ox, ..menu };
    fill(p, rrect(r.x, r.y, r.w, r.h, 9.0 * s), &solid(Color::from_rgba8(0x1C, 0x1C, 0x22, 252)));
    stroke(p, rrect(r.x, r.y, r.w, r.h, 9.0 * s), &solid(rgba(WHITE, 0.12)), 1.0 * s);
    let width = p.width();
    let px = 12.5 * s;
    for (i, row) in rows.iter().enumerate() {
        let lr = Rect { x: row.x - ox, y: row.y, ..*row };
        let hovered = match v.hover {
            Some(Target::ListSortRow(_, k)) => k == i,
            Some(Target::ListAddVideo(_)) => i == 0,
            Some(Target::ListAddFolder(_)) => i == 1,
            _ => false,
        };
        if hovered {
            fill(p, rrect(lr.x, lr.y, lr.w, lr.h, 6.0 * s), &solid(rgba(WHITE, 0.09)));
        }
        if check && i == 5 {
            fill(p, rrect(lr.x + 3.0 * s, lr.y - 4.0 * s, lr.w - 6.0 * s, 1.0, 0.5), &solid(rgba(WHITE, 0.09)));
        }
        let on = if check {
            if i < 5 { v.pl_sort_row as usize == i } else if i == 5 { v.pl_asc } else { !v.pl_asc }
        } else {
            false
        };
        let label = labels.get(i).copied().unwrap_or("");
        fonts.draw(
            p.data_mut(),
            width,
            label,
            lr.x + 12.0 * s,
            lr.center_y() + 4.4 * s,
            px,
            Weight::Regular,
            if on { WHITE } else { [0xC8, 0xC8, 0xD2] },
            1.0,
        );
        if on {
            check_icon(p, lr.x + lr.w - 16.0 * s, lr.center_y(), s, &solid(rgba(WHITE, 0.95)));
        }
    }
}

/// A pencil: rename.
fn pencil_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.5 * s, cy + 5.5 * s);
    pb.line_to(cx - 1.0 * s, cy + 4.5 * s);
    pb.line_to(cx + 6.0 * s, cy - 2.5 * s);
    pb.line_to(cx + 3.0 * s, cy - 5.5 * s);
    pb.line_to(cx - 4.5 * s, cy + 1.0 * s);
    pb.close();
    stroke(p, pb.finish(), paint, 1.3 * s);
}

/// A bin: delete the list.
fn trash_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    stroke(p, rrect(cx - 4.0 * s, cy - 4.0 * s, 8.0 * s, 10.0 * s, 1.4 * s), paint, 1.3 * s);
    let mut lid = PathBuilder::new();
    lid.move_to(cx - 6.0 * s, cy - 5.5 * s);
    lid.line_to(cx + 6.0 * s, cy - 5.5 * s);
    stroke(p, lid.finish(), paint, 1.3 * s);
    let mut handle = PathBuilder::new();
    handle.move_to(cx - 2.0 * s, cy - 5.5 * s);
    handle.line_to(cx - 2.0 * s, cy - 7.0 * s);
    handle.line_to(cx + 2.0 * s, cy - 7.0 * s);
    handle.line_to(cx + 2.0 * s, cy - 5.5 * s);
    stroke(p, handle.finish(), paint, 1.2 * s);
}

/// A plain plus: add to the list.
fn plus_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.5 * s, cy);
    pb.line_to(cx + 5.5 * s, cy);
    pb.move_to(cx, cy - 5.5 * s);
    pb.line_to(cx, cy + 5.5 * s);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

/// Three lines with a plus: "make a new list".
fn make_list_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    for (i, w) in [11.0f32, 11.0, 7.0].iter().enumerate() {
        let y = cy - 6.0 * s + i as f32 * 5.0 * s;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 7.0 * s, y);
        pb.line_to(cx - 7.0 * s + w * s, y);
        stroke(p, pb.finish(), paint, 1.5 * s);
    }
    let (px, py) = (cx + 4.0 * s, cy + 5.0 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(px - 3.0 * s, py);
    pb.line_to(px + 3.0 * s, py);
    pb.move_to(px, py - 3.0 * s);
    pb.line_to(px, py + 3.0 * s);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

/// Draws the open sort menu on top of the panel pixmap.
fn sort_menu_overlay(p: &mut Pixmap, v: &View, fonts: &Fonts, ox: f32) {
    if !v.sort_open {
        return;
    }
    let Some((m, rows)) = v.layout.sort_menu() else { return };
    let s = v.layout.scale;
    let r = Rect { x: m.x - ox, ..m };
    fill(p, rrect(r.x, r.y, r.w, r.h, 10.0 * s), &solid(Color::from_rgba8(0x1C, 0x1C, 0x22, 250)));
    stroke(p, rrect(r.x, r.y, r.w, r.h, 10.0 * s), &solid(rgba(WHITE, 0.10)), 1.0 * s);
    let width = p.width();
    let px = 12.5 * s;
    let keys = SortKey::ALL;
    for (i, row) in rows.iter().enumerate() {
        let row = Rect { x: row.x - ox, ..*row };
        let y = row.center_y() + 4.4 * s;
        if i < 4 {
            let on = v.sort.index() == i;
            let hovered = matches!(v.hover, Some(Target::SortRow(k)) if k == i);
            if hovered {
                fill(p, rrect(row.x, row.y, row.w, row.h, 6.0 * s), &solid(rgba(WHITE, 0.08)));
            }
            fonts.draw(
                p.data_mut(),
                width,
                keys[i],
                row.x + 12.0 * s,
                y,
                px,
                Weight::Regular,
                if on { WHITE } else { [0xC4, 0xC4, 0xCE] },
                1.0,
            );
            if on {
                check_icon(p, row.x + row.w - 16.0 * s, row.center_y(), s, &solid(rgba(WHITE, 0.95)));
            }
        } else {
            let dir_index = i - 4;
            let on = (dir_index == 0) == v.sort_asc;
            let hovered = matches!(v.hover, Some(Target::SortRow(k)) if k == i);
            if hovered {
                fill(p, rrect(row.x, row.y, row.w, row.h, 6.0 * s), &solid(rgba(WHITE, 0.08)));
            }
            if i == 4 {
                fill(p, rrect(r.x + 8.0 * s, row.y - 5.0 * s, r.w - 16.0 * s, 1.0, 0.5), &solid(rgba(WHITE, 0.09)));
            }
            let label = if dir_index == 0 { "正序" } else { "倒序" };
            fonts.draw(
                p.data_mut(),
                width,
                label,
                row.x + 12.0 * s,
                y,
                px,
                Weight::Regular,
                if on { WHITE } else { [0xC4, 0xC4, 0xCE] },
                1.0,
            );
            if on {
                check_icon(p, row.x + row.w - 16.0 * s, row.center_y(), s, &solid(rgba(WHITE, 0.95)));
            }
        }
    }
}

/// Scales a thumbnail down so it fits a card, then rounds its corners.
fn fit_thumb(t: &Thumb, max_w: f32, max_h: f32, radius: f32) -> Option<Pixmap> {
    if t.width == 0 || t.height == 0 || t.rgba.len() != (t.width * t.height * 4) as usize {
        return None;
    }
    let src = Pixmap::from_vec(t.rgba.clone(), tiny_skia::IntSize::from_wh(t.width, t.height)?)?;
    let (tw, th) = (t.width as f32, t.height as f32);
    let k = (max_w / tw).min(max_h / th).min(1.0);
    let (dw, dh) = (((tw * k).round() as u32).max(1), ((th * k).round() as u32).max(1));
    if (dw, dh) == (t.width, t.height) {
        return rounded_thumb(t, radius);
    }
    let mut out = Pixmap::new(dw, dh)?;
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..PixmapPaint::default() },
        Transform::from_scale(dw as f32 / tw, dh as f32 / th),
        None,
    );
    let small = Thumb { width: dw, height: dh, rgba: out.data().to_vec() };
    rounded_thumb(&small, radius)
}

fn rounded_thumb(t: &Thumb, radius: f32) -> Option<Pixmap> {    if t.rgba.len() != (t.width * t.height * 4) as usize || t.width == 0 || t.height == 0 {
        return None;
    }
    let mut p = Pixmap::from_vec(t.rgba.clone(), tiny_skia::IntSize::from_wh(t.width, t.height)?)?;
    let r = radius.min(t.width as f32 / 2.0).min(t.height as f32 / 2.0).max(0.0);
    if r > 0.5 {
        let (w, h) = (t.width as f32, t.height as f32);
        let data = p.data_mut();
        for y in 0..t.height {
            for x in 0..t.width {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let nx = fx.clamp(r, w - r);
                let ny = fy.clamp(r, h - r);
                let (dx, dy) = (fx - nx, fy - ny);
                if dx * dx + dy * dy > r * r {
                    let i = ((y * t.width + x) * 4) as usize;
                    data[i..i + 4].fill(0);
                }
            }
        }
    }
    Some(p)
}

/* --------------------------------------------------------------- 中央提示 */

fn centre(v: &View, fonts: &Fonts) -> Option<Layer> {
    let l = &v.layout;
    let s = l.scale;
    let (ww, wh) = (l.stage.w, l.height as f32);
    if !v.has_file {
        let w = (420.0 * s).min(ww);
        let h = (250.0 * s).min(wh);
        let mut p = new_pixmap(w, h)?;
        let size = 86.0 * s;
        let (cx, cy) = (w / 2.0, 14.0 * s + size / 2.0);
        fill(&mut p, circle(cx, cy, size / 2.0), &solid(rgba([0x3A, 0x82, 0xF7], 0.14)));
        fill(&mut p, circle(cx, cy, size / 2.0 - 1.0 * s), &solid(Color::from_rgba8(30, 30, 38, 255)));
        {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 10.0 * s, cy - 15.0 * s);
            pb.line_to(cx + 17.0 * s, cy);
            pb.line_to(cx - 10.0 * s, cy + 15.0 * s);
            pb.close();
            fill(&mut p, pb.finish(), &solid(rgba(WHITE, 0.9)));
        }
        let width = p.width();
        let line1 = v.message.as_deref().unwrap_or("把视频拖进来");
        let px1 = 19.0 * s;
        let x1 = (w - fonts.measure(line1, px1, Weight::Semibold)) / 2.0;
        fonts.draw(p.data_mut(), width, line1, x1, 14.0 * s + size + 40.0 * s, px1, Weight::Semibold, WHITE, 0.94);
        let line2 = "或按 Ctrl+O 选择文件";
        let px2 = 12.5 * s;
        let x2 = (w - fonts.measure(line2, px2, Weight::Regular)) / 2.0;
        fonts.draw(p.data_mut(), width, line2, x2, 14.0 * s + size + 66.0 * s, px2, Weight::Regular, WHITE, 0.55);
        return Some(layer(p, (ww - w) / 2.0, (wh - h) / 2.0));
    }
    let message = v.message.as_deref()?;
    let px = 13.5 * s;
    let tw = fonts.measure(message, px, Weight::Regular);
    let w = (tw + 36.0 * s).min(ww);
    let h = (40.0 * s).min(wh);
    let mut p = new_pixmap(w, h)?;
    fill(&mut p, rrect(0.0, 0.0, w, h, 8.0 * s), &solid(Color::from_rgba8(20, 20, 24, 235)));
    let width = p.width();
    fonts.draw(p.data_mut(), width, message, 18.0 * s, 25.0 * s, px, Weight::Regular, WHITE, 0.96);
    Some(layer(p, (ww - w) / 2.0, (wh - h) / 2.0))
}

fn toast(v: &View, fonts: &Fonts) -> Option<Layer> {
    let text = v.toast.as_deref()?;
    let l = &v.layout;
    let s = l.scale;
    let px = 12.5 * s;
    let w = (fonts.measure(text, px, Weight::Regular) + 32.0 * s).min(l.stage.w);
    let h = 34.0 * s;
    let mut p = new_pixmap(w, h)?;
    fill(&mut p, rrect(0.0, 0.0, w, h, 17.0 * s), &solid(Color::from_rgba8(26, 26, 32, 240)));
    let width = p.width();
    let tw = fonts.measure(text, px, Weight::Regular);
    fonts.draw(p.data_mut(), width, text, (w - tw) / 2.0, h / 2.0 + 4.5 * s, px, Weight::Regular, WHITE, 0.95);
    let x = ((l.stage.w - w) / 2.0).max(0.0);
    let y = (l.bar.y - h - 18.0 * s).max(0.0);
    Some(layer(p, x, y))
}

/* ------------------------------------------------------------------ 图标 */

fn play_glyph(p: &mut Pixmap, cx: f32, cy: f32, s: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.0 * s, cy - 7.0 * s);
    pb.line_to(cx + 8.0 * s, cy);
    pb.line_to(cx - 5.0 * s, cy + 7.0 * s);
    pb.close();
    fill(p, pb.finish(), &solid(rgba(WHITE, 0.85)));
}

fn skip_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, prev: bool) {
    let paint = solid(rgba(WHITE, 0.95));
    let d = if prev { -1.0 } else { 1.0 };
    let mut pb = PathBuilder::new();
    pb.move_to(cx + d * 6.0 * s, cy);
    pb.line_to(cx - d * 2.0 * s, cy - 6.5 * s);
    pb.line_to(cx - d * 2.0 * s, cy + 6.5 * s);
    pb.close();
    fill(p, pb.finish(), &paint);
    fill(p, rrect(cx - d * 7.6 * s - 0.9 * s, cy - 6.5 * s, 1.8 * s, 13.0 * s, 0.9 * s), &paint);
}

fn speaker(p: &mut Pixmap, cx: f32, cy: f32, s: f32, muted: bool, level: f32) {
    let paint = solid(rgba(WHITE, 0.92));
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 9.0 * s, cy - 3.5 * s);
    pb.line_to(cx - 4.5 * s, cy - 3.5 * s);
    pb.line_to(cx + 1.0 * s, cy - 8.0 * s);
    pb.line_to(cx + 1.0 * s, cy + 8.0 * s);
    pb.line_to(cx - 4.5 * s, cy + 3.5 * s);
    pb.line_to(cx - 9.0 * s, cy + 3.5 * s);
    pb.close();
    fill(p, pb.finish(), &paint);
    if muted || level <= 0.0 {
        let mut pb = PathBuilder::new();
        pb.move_to(cx + 4.0 * s, cy - 4.0 * s);
        pb.line_to(cx + 11.0 * s, cy + 4.0 * s);
        pb.move_to(cx + 11.0 * s, cy - 4.0 * s);
        pb.line_to(cx + 4.0 * s, cy + 4.0 * s);
        stroke(p, pb.finish(), &paint, 1.6 * s);
        return;
    }
    for (i, r) in [5.5f32, 9.5].iter().enumerate() {
        if i == 1 && level < 0.55 {
            break;
        }
        let r = r * s;
        let mut pb = PathBuilder::new();
        let a = 0.8f32;
        pb.move_to(cx + 2.0 * s + r * a.cos(), cy - r * a.sin());
        pb.quad_to(cx + 2.0 * s + r * 1.3, cy, cx + 2.0 * s + r * a.cos(), cy + r * a.sin());
        stroke(p, pb.finish(), &paint, 1.6 * s);
    }
}

fn corners(p: &mut Pixmap, cx: f32, cy: f32, s: f32, inward: bool) {
    let paint = solid(rgba(WHITE, 0.92));
    let (o, k) = (7.0 * s, 4.5 * s);
    let mut pb = PathBuilder::new();
    for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (x, y) = (cx + sx * o, cy + sy * o);
        if inward {
            pb.move_to(x - sx * k, y);
            pb.line_to(x - sx * k, y - sy * k);
            pb.line_to(x, y - sy * k);
        } else {
            pb.move_to(x, y - sy * k);
            pb.line_to(x, y);
            pb.line_to(x - sx * k, y);
        }
    }
    stroke(p, pb.finish(), &paint, 1.7 * s);
}

fn gear_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, on: bool) {
    let paint = solid(rgba(WHITE, 0.92));
    if on {
        fill(p, PathBuilder::from_circle(cx, cy, 17.0 * s), &solid(rgba(WHITE, 0.12)));
    }
    stroke(p, PathBuilder::from_circle(cx, cy, 4.6 * s), &paint, 1.6 * s);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::PI / 4.0;
        let mut pb = PathBuilder::new();
        pb.move_to(cx + 6.2 * s * a.cos(), cy + 6.2 * s * a.sin());
        pb.line_to(cx + 9.0 * s * a.cos(), cy + 9.0 * s * a.sin());
        stroke(p, pb.finish(), &paint, 1.7 * s);
    }
}

fn loop_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, on: bool, one: bool) {
    let color = if on { [0x6A, 0xA9, 0xFF] } else { WHITE };
    let paint = solid(rgba(color, if on { 1.0 } else { 0.9 }));
    let r = 6.5 * s;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - r, cy - 3.0 * s);
    pb.cubic_to(cx - r, cy - 7.0 * s, cx + r, cy - 7.0 * s, cx + r, cy - 3.0 * s);
    pb.line_to(cx + r, cy + 3.0 * s);
    pb.cubic_to(cx + r, cy + 7.0 * s, cx - r, cy + 7.0 * s, cx - r, cy + 3.0 * s);
    stroke(p, pb.finish(), &paint, 1.6 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(cx + r - 2.8 * s, cy - 6.4 * s);
    pb.line_to(cx + r + 1.4 * s, cy - 4.0 * s);
    pb.line_to(cx + r - 2.8 * s, cy - 1.6 * s);
    stroke(p, pb.finish(), &paint, 1.5 * s);
    if one {
        fill(p, rrect(cx - 0.8 * s, cy - 3.2 * s, 1.6 * s, 6.4 * s, 0.8 * s), &solid(rgba([0x6A, 0xA9, 0xFF], 1.0)));
    }
}

/// 四角星光。
fn spark(p: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let k = r * 0.16;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.quad_to(cx + k, cy - k, cx + r, cy);
    pb.quad_to(cx + k, cy + k, cx, cy + r);
    pb.quad_to(cx - k, cy + k, cx - r, cy);
    pb.quad_to(cx - k, cy - k, cx, cy - r);
    pb.close();
    fill(p, pb.finish(), &solid(color));
}

/// AI 按钮：右上角开口的圆角方框，里头写 AI，缺口外一颗四角星光。
fn ai_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, fonts: &Fonts, on: bool) {
    let blue = if on { [0x7C, 0xB8, 0xFF] } else { [0x9C, 0xBE, 0xE8] };
    let (w, h) = (21.0 * s, 17.5 * s);
    let x0 = cx - w / 2.0;
    let y0 = cy - h / 2.0 + 0.5 * s;
    let r = 4.6 * s;
    let gap = 5.2 * s;
    let mut pb = PathBuilder::new();
    // 上边走到缺口处停住，右边从缺口下方起步：右上角留一个开口。
    pb.move_to(x0 + r, y0);
    pb.line_to(x0 + w - gap, y0);
    pb.move_to(x0 + w, y0 + gap);
    pb.line_to(x0 + w, y0 + h - r);
    pb.quad_to(x0 + w, y0 + h, x0 + w - r, y0 + h);
    pb.line_to(x0 + r, y0 + h);
    pb.quad_to(x0, y0 + h, x0, y0 + h - r);
    pb.line_to(x0, y0 + r);
    pb.quad_to(x0, y0, x0 + r, y0);
    stroke(p, pb.finish(), &solid(rgba(blue, 1.0)), 1.7 * s);

    // 缺口上的星光。
    spark(p, x0 + w - 0.6 * s, y0 + 0.2 * s, 4.2 * s, rgba(blue, 1.0));

    // 框里的 AI。
    let size = 10.0 * s;
    let tw = fonts.measure("AI", size, Weight::Semibold);
    let width = p.width();
    fonts.draw(
        p.data_mut(),
        width,
        "AI",
        cx - tw / 2.0,
        y0 + h / 2.0 + 3.6 * s,
        size,
        Weight::Semibold,
        blue,
        1.0,
    );
}

fn star(p: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let r_out = 7.0 * s;
    let r_in = 2.9 * s;
    let mut pb = PathBuilder::new();
    for i in 0..10 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { r_out } else { r_in };
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    fill(p, pb.finish(), &solid(color));
}

fn list_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, on: bool) {
    let paint = solid(rgba(if on { [0x6A, 0xA9, 0xFF] } else { WHITE }, 0.92));
    for (i, w) in [16.0f32, 16.0, 10.0].iter().enumerate() {
        let y = cy - 5.0 * s + i as f32 * 5.0 * s;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 8.0 * s, y);
        pb.line_to(cx - 8.0 * s + w * s, y);
        stroke(p, pb.finish(), &paint, 1.6 * s);
    }
}

/// Grid-of-four or three stacked lines: what pressing it switches to.
fn view_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint, mode: ViewMode) {
    match mode {
        // Cards now, so the button offers the plain list: three lines.
        ViewMode::Grid => {
            for i in 0..3 {
                let y = cy - 5.0 * s + i as f32 * 5.0 * s;
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 7.0 * s, y);
                pb.line_to(cx + 7.0 * s, y);
                stroke(p, pb.finish(), paint, 1.5 * s);
            }
        }
        // Plain list now, so the button offers previews: a line with a small frame.
        ViewMode::Text => {
            for i in 0..2 {
                let y = cy - 3.5 * s + i as f32 * 7.0 * s;
                stroke(p, rrect(cx - 7.0 * s, y - 2.2 * s, 5.0 * s, 4.4 * s, 1.0 * s), paint, 1.3 * s);
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 0.5 * s, y);
                pb.line_to(cx + 7.0 * s, y);
                stroke(p, pb.finish(), paint, 1.3 * s);
            }
        }
        // One preview column now, so the button offers the grid.
        ViewMode::Preview => {
            for (dx, dy) in [(-4.5f32, -4.5f32), (4.5, -4.5), (-4.5, 4.5), (4.5, 4.5)] {
                stroke(p, rrect(cx + dx * s - 3.0 * s, cy + dy * s - 3.0 * s, 6.0 * s, 6.0 * s, 1.4 * s), paint, 1.4 * s);
            }
        }
    }
}

/// Three lines with a down arrow: the sort menu.
fn sort_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    for (i, w) in [11.0f32, 8.0, 5.0].iter().enumerate() {
        let y = cy - 5.0 * s + i as f32 * 5.0 * s;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 7.0 * s, y);
        pb.line_to(cx - 7.0 * s + w * s, y);
        stroke(p, pb.finish(), paint, 1.5 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx + 4.0 * s, cy - 6.5 * s);
    pb.line_to(cx + 4.0 * s, cy + 6.0 * s);
    pb.move_to(cx + 1.4 * s, cy + 3.2 * s);
    pb.line_to(cx + 4.0 * s, cy + 6.0 * s);
    pb.line_to(cx + 6.6 * s, cy + 3.2 * s);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

/// The little mask of incognito browsing.
fn mask_icon(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 8.0 * s, cy - 4.5 * s);
    pb.quad_to(cx - 8.0 * s, cy + 7.0 * s, cx - 3.2 * s, cy + 7.0 * s);
    pb.quad_to(cx - 0.6 * s, cy + 7.0 * s, cx, cy + 3.4 * s);
    pb.quad_to(cx + 0.6 * s, cy + 7.0 * s, cx + 3.2 * s, cy + 7.0 * s);
    pb.quad_to(cx + 8.0 * s, cy + 7.0 * s, cx + 8.0 * s, cy - 4.5 * s);
    pb.quad_to(cx + 6.0 * s, cy - 7.5 * s, cx + 3.0 * s, cy - 6.0 * s);
    pb.line_to(cx - 3.0 * s, cy - 6.0 * s);
    pb.quad_to(cx - 6.0 * s, cy - 7.5 * s, cx - 8.0 * s, cy - 4.5 * s);
    pb.close();
    stroke(p, pb.finish(), paint, 1.4 * s);
    for dx in [-4.2f32, 4.2] {
        fill(p, PathBuilder::from_circle(cx + dx * s, cy + 1.0 * s, 1.3 * s), paint);
    }
}

/// The big folder-with-plus of the empty playlist.
fn folder_plus(p: &mut Pixmap, r: Rect, s: f32, paint: &Paint) {
    let (x, y, w, h) = (r.x + r.w * 0.18, r.y + r.h * 0.22, r.w * 0.64, r.h * 0.56);
    let mut pb = PathBuilder::new();
    pb.move_to(x, y + 4.0 * s);
    pb.line_to(x + w * 0.38, y + 4.0 * s);
    pb.line_to(x + w * 0.48, y);
    pb.line_to(x + w, y);
    pb.line_to(x + w, y + h);
    pb.line_to(x, y + h);
    pb.close();
    stroke(p, pb.finish(), paint, 1.6 * s);
    let (cx, cy) = (x + w * 0.5, y + h * 0.58);
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.0 * s, cy);
    pb.line_to(cx + 4.0 * s, cy);
    pb.move_to(cx, cy - 4.0 * s);
    pb.line_to(cx, cy + 4.0 * s);
    stroke(p, pb.finish(), paint, 1.6 * s);
}

fn camera(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {    stroke(p, rrect(cx - 8.5 * s, cy - 5.0 * s, 17.0 * s, 12.0 * s, 2.2 * s), paint, 1.5 * s);
    stroke(p, PathBuilder::from_circle(cx, cy + 1.2 * s, 3.2 * s), paint, 1.4 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 3.4 * s, cy - 5.0 * s);
    pb.line_to(cx - 2.3 * s, cy - 7.2 * s);
    pb.line_to(cx + 2.3 * s, cy - 7.2 * s);
    pb.line_to(cx + 3.4 * s, cy - 5.0 * s);
    stroke(p, pb.finish(), paint, 1.4 * s);
}

fn pin(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.0 * s, cy - 7.0 * s);
    pb.line_to(cx + 4.0 * s, cy - 7.0 * s);
    pb.line_to(cx + 2.8 * s, cy - 1.5 * s);
    pb.line_to(cx + 6.0 * s, cy + 1.5 * s);
    pb.line_to(cx - 6.0 * s, cy + 1.5 * s);
    pb.line_to(cx - 2.8 * s, cy - 1.5 * s);
    pb.close();
    stroke(p, pb.finish(), paint, 1.5 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + 1.5 * s);
    pb.line_to(cx, cy + 7.0 * s);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

fn clock(p: &mut Pixmap, cx: f32, cy: f32, s: f32, paint: &Paint) {
    stroke(p, PathBuilder::from_circle(cx, cy, 7.0 * s), paint, 1.5 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - 3.5 * s);
    pb.line_to(cx, cy);
    pb.line_to(cx + 2.6 * s, cy + 1.8 * s);
    stroke(p, pb.finish(), paint, 1.5 * s);
}

/* ------------------------------------------------------------------- 标记 */

fn draw_mark(p: &mut Pixmap, x: f32, y: f32, size: f32, tile: bool) {
    let k = size / 512.0;
    let t = |px: f32, py: f32| (x + px * k, y + py * k);
    if tile {
        let stops = vec![
            GradientStop::new(0.0, Color::from_rgba8(0x2A, 0x16, 0x10, 255)),
            GradientStop::new(1.0, Color::from_rgba8(0x0E, 0x09, 0x08, 255)),
        ];
        let (x0, y0) = t(140.0, 120.0);
        let (x1, y1) = t(512.0, 512.0);
        let shader = LinearGradient::new(
            Point::from_xy(x0, y0),
            Point::from_xy(x1, y1),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap_or(Shader::SolidColor(Color::from_rgba8(0x14, 0x0C, 0x0A, 255)));
        fill(p, rrect(x, y, size, size, 116.0 * k), &Paint { shader, anti_alias: true, ..Paint::default() });
    }
    let Some(mut tri) = Pixmap::new(p.width(), p.height()) else { return };
    let (ax, ay) = t(164.0, 128.0);
    let (bx, by) = t(164.0, 384.0);
    let (cx, cy) = t(406.0, 256.0);
    let mut pb = PathBuilder::new();
    pb.move_to(ax, ay);
    pb.line_to(bx, by);
    pb.line_to(cx, cy);
    pb.close();
    let path = pb.finish();
    let (g0x, g0y) = t(150.0, 100.0);
    let (g1x, g1y) = t(420.0, 410.0);
    let stops = vec![
        GradientStop::new(0.0, rgba(AMBER, 1.0)),
        GradientStop::new(0.45, rgba(ORANGE, 1.0)),
        GradientStop::new(1.0, rgba(CRIMSON, 1.0)),
    ];
    let shader =
        LinearGradient::new(Point::from_xy(g0x, g0y), Point::from_xy(g1x, g1y), stops, SpreadMode::Pad, Transform::identity())
            .unwrap_or(Shader::SolidColor(rgba(ORANGE, 1.0)));
    let paint = Paint { shader, anti_alias: true, ..Paint::default() };
    if let Some(path) = path {
        tri.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        let s = Stroke { width: 44.0 * k, line_join: LineJoin::Round, ..Stroke::default() };
        tri.stroke_path(&path, &paint, &s, Transform::identity(), None);
    }
    let clear = Paint { blend_mode: BlendMode::Clear, anti_alias: true, ..Paint::default() };
    let (sx, sy) = t(204.0, 60.0);
    fill(&mut tri, rrect(sx, sy, 14.0 * k, 392.0 * k, 0.0), &clear);
    for hy in [168.0, 220.0, 272.0, 324.0] {
        let (hx, hy) = t(157.0, hy);
        fill(&mut tri, rrect(hx, hy, 32.0 * k, 24.0 * k, 6.0 * k), &clear);
    }
    p.draw_pixmap(0, 0, tri.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

/// The app icon (mark on its tile) as straight RGBA, `size` x `size`.
pub fn mark_rgba(size: u32) -> Vec<u8> {
    let Some(mut p) = Pixmap::new(size.max(1), size.max(1)) else { return Vec::new() };
    draw_mark(&mut p, 0.0, 0.0, size as f32, true);
    p.pixels()
        .iter()
        .flat_map(|c| {
            let c = c.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}
