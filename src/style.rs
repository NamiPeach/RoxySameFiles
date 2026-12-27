//! Вигляд як у звичайних програм Windows 11: світлий або темний, колір із параметрів системи.
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Theme};
use std::sync::Arc;

pub const STRONG: &str = "strong";

pub struct Look {
    pub weak: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub line: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
}

pub fn accent() -> Color32 {
    let [r, g, b] = same::sys::accent().unwrap_or([0, 95, 184]);
    Color32::from_rgb(r, g, b)
}

pub fn look(ui: &egui::Ui) -> Look {
    let a = accent();
    let bright = a.r() as u32 * 3 + a.g() as u32 * 6 + a.b() as u32 > 1500;
    let on_accent = if bright { Color32::BLACK } else { Color32::WHITE };
    if ui.visuals().dark_mode {
        Look { weak: Color32::from_gray(165), panel: Color32::from_gray(32), card: Color32::from_gray(45), line: Color32::from_gray(62), hover: Color32::from_gray(52), accent: a, on_accent }
    } else {
        Look { weak: Color32::from_gray(96), panel: Color32::from_gray(243), card: Color32::WHITE, line: Color32::from_gray(222), hover: Color32::from_gray(238), accent: a, on_accent }
    }
}

pub fn setup(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts"));
    let mut add = |name: &str, file: &str| -> bool {
        let Some(data) = dir.as_ref().and_then(|d| std::fs::read(d.join(file)).ok()) else { return false };
        f.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        true
    };
    let (main, strong) = (add("segoe", "segoeui.ttf"), add("segoe-strong", "seguisb.ttf"));
    let more: Vec<&str> = [("cjk", "msyh.ttc"), ("jp", "YuGothM.ttc"), ("kr", "malgun.ttf"), ("sym", "seguisym.ttf")].into_iter().filter(|(n, p)| add(n, p)).map(|x| x.0).collect();
    let prop = f.families.entry(FontFamily::Proportional).or_default();
    if main {
        prop.insert(0, "segoe".into());
    }
    prop.extend(more.iter().map(|n| n.to_string()));
    let mut bold = prop.clone();
    if strong {
        bold.insert(0, "segoe-strong".into());
    }
    f.families.insert(FontFamily::Name(STRONG.into()), bold);
    ctx.set_fonts(f);

    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, |s| {
            let dark = theme == Theme::Dark;
            let g = Color32::from_gray;
            s.text_styles = [(TextStyle::Heading, 20.0), (TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Small, 12.0), (TextStyle::Monospace, 13.0)]
                .into_iter()
                .map(|(t, size)| (t.clone(), if t == TextStyle::Monospace { FontId::monospace(size) } else { FontId::proportional(size) }))
                .collect();
            s.spacing.button_padding = egui::vec2(11.0, 6.0);
            s.spacing.interact_size.y = 32.0;
            s.spacing.icon_width = 18.0;
            s.spacing.item_spacing = egui::vec2(8.0, 8.0);
            s.interaction.selectable_labels = false;
            let v = &mut s.visuals;
            v.panel_fill = if dark { g(39) } else { g(251) };
            v.window_fill = if dark { g(44) } else { g(252) };
            v.extreme_bg_color = if dark { g(30) } else { Color32::WHITE };
            v.selection.bg_fill = accent().gamma_multiply(if dark { 0.7 } else { 0.45 });
            v.selection.stroke = Stroke::new(1.0, if dark { Color32::WHITE } else { g(20) });
            let (fill, line, over, text) = if dark { (g(55), g(72), g(64), g(240)) } else { (Color32::WHITE, g(218), g(246), g(26)) };
            for (w, bg) in [(&mut v.widgets.inactive, fill), (&mut v.widgets.hovered, over), (&mut v.widgets.active, over), (&mut v.widgets.open, over)] {
                w.bg_fill = bg;
                w.weak_bg_fill = bg;
                w.bg_stroke = Stroke::new(1.0, line);
                w.fg_stroke = Stroke::new(1.2, text);
                w.corner_radius = CornerRadius::same(4);
                w.expansion = 0.0;
            }
            v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, text);
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line);
        });
    }
}
