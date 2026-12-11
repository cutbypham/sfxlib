use eframe::egui;
use egui::{Color32, Stroke};

/// Semantic color palette for Dark and Light themes.
#[derive(Clone, Copy)]
pub struct ThemePalette {
    // Top bar & status
    pub top_btn_text: Color32,
    pub muted_text: Color32,
    pub status_text: Color32,
    pub status_error: Color32,
    pub status_vocal: Color32,
    pub update_btn_fill: Color32,
    pub update_btn_text: Color32,
    pub update_downloading_text: Color32,

    // Waveform canvas
    pub wave_bg: Color32,
    pub wave_border: Color32,
    pub wave_zero_line: Color32,
    pub wave_divider: Color32,
    pub wave_fill: Color32,
    pub wave_played_fill: Color32,
    pub wave_outline: Color32,
    pub wave_err_text: Color32,
    pub wave_info_text: Color32,
    pub wave_playhead_shadow: Color32,
    pub wave_playhead: Color32,
    pub wave_hover_line: Color32,
    pub wave_hover_pill_bg: Color32,
    pub wave_hover_pill_text: Color32,

    // Sidebar (Libraries & Folders)
    pub lib_selected_text: Color32,
    pub lib_selected_count: Color32,
    pub lib_count: Color32,
    pub lib_missing_text: Color32,
    pub remove_icon_base: u8,
    pub folder_selected_bg: Color32,
    pub folder_hovered_bg: Color32,
    pub folder_selected_text: Color32,
    pub folder_text: Color32,
    pub folder_selected_count: Color32,
    pub folder_count: Color32,
    pub drop_fill: Color32,
    pub drop_stroke: Color32,

    // Filter summary bar
    pub filter_bar_bg: Color32,
    pub filter_bar_text: Color32,
    pub filter_bar_subtext: Color32,

    // Table headers & cells
    pub header_bg: Color32,
    pub header_hover_bg: Color32,
    pub header_active_text: Color32,
    pub header_text: Color32,
    pub star_active: Color32,
    pub star_hover: Color32,
    pub star_idle: Color32,
    pub path_text: Color32,
    pub path_match_text: Color32,
    pub path_match_bg: Color32,

    // Mini waveform
    pub mini_wave_base: Color32,
    pub mini_wave_hover: Color32,
    pub mini_wave_played: Color32,
    pub mini_wave_playhead: Color32,
    pub mini_wave_hover_line: Color32,

    // Vocal / Inst badge
    pub badge_vocal_bg: Color32,
    pub badge_vocal_fg: Color32,
    pub badge_inst_bg: Color32,
    pub badge_inst_fg: Color32,

    // DAW fader
    pub fader_track_bg: Color32,
    pub fader_track_stroke: Color32,
    pub fader_tick: Color32,
    pub fader_cap_bg: Color32,
    pub fader_cap_stroke: Color32,
    pub fader_cap_line: Color32,

    // Floating banners / toasts / modals
    pub move_banner_bg: Color32,
    pub move_banner_stroke: Color32,
    pub move_banner_text: Color32,
    pub toast_bg: Color32,
    pub toast_stroke: Color32,
    pub toast_text: Color32,
    pub drag_ghost_bg: Color32,
    pub drag_ghost_stroke: Color32,
    pub drag_ghost_text: Color32,
    pub shortcut_key_text: Color32,
}

impl ThemePalette {
    pub fn for_theme(light: bool) -> Self {
        if light {
            Self::light()
        } else {
            Self::dark()
        }
    }

    pub fn dark() -> Self {
        Self {
            top_btn_text: Color32::from_gray(175),
            muted_text: Color32::from_gray(145),
            status_text: Color32::from_gray(170),
            status_error: Color32::from_rgb(240, 100, 100),
            status_vocal: Color32::from_rgb(185, 165, 235),
            update_btn_fill: Color32::from_rgb(46, 138, 86),
            update_btn_text: Color32::WHITE,
            update_downloading_text: Color32::from_rgb(150, 230, 175),

            wave_bg: Color32::from_rgb(64, 126, 86),
            wave_border: Color32::from_rgb(38, 68, 48),
            wave_zero_line: Color32::from_rgba_unmultiplied(25, 55, 36, 130),
            wave_divider: Color32::from_rgb(36, 56, 42),
            wave_fill: Color32::from_rgb(218, 240, 224),
            wave_played_fill: Color32::from_rgb(238, 250, 240),
            wave_outline: Color32::from_rgb(42, 78, 56),
            wave_err_text: Color32::from_rgb(245, 190, 190),
            wave_info_text: Color32::from_rgb(220, 240, 226),
            wave_playhead_shadow: Color32::from_rgb(35, 35, 35),
            wave_playhead: Color32::from_rgb(220, 52, 48),
            wave_hover_line: Color32::from_rgba_unmultiplied(255, 255, 255, 175),
            wave_hover_pill_bg: Color32::from_rgba_unmultiplied(16, 24, 18, 210),
            wave_hover_pill_text: Color32::WHITE,

            lib_selected_text: Color32::WHITE,
            lib_selected_count: Color32::from_gray(225),
            lib_count: Color32::from_gray(150),
            lib_missing_text: Color32::from_gray(130),
            remove_icon_base: 165,
            folder_selected_bg: Color32::from_rgb(31, 90, 143),
            folder_hovered_bg: Color32::from_rgb(48, 48, 54),
            folder_selected_text: Color32::WHITE,
            folder_text: Color32::from_gray(210),
            folder_selected_count: Color32::from_rgb(220, 235, 250),
            folder_count: Color32::from_gray(140),
            drop_fill: Color32::from_rgba_unmultiplied(80, 200, 120, 45),
            drop_stroke: Color32::from_rgb(100, 225, 135),

            filter_bar_bg: Color32::from_rgb(56, 98, 56),
            filter_bar_text: Color32::WHITE,
            filter_bar_subtext: Color32::from_rgb(220, 245, 220),

            header_bg: Color32::from_rgb(44, 44, 48),
            header_hover_bg: Color32::from_rgb(56, 56, 62),
            header_active_text: Color32::WHITE,
            header_text: Color32::from_gray(205),
            star_active: Color32::from_rgb(255, 200, 60),
            star_hover: Color32::from_gray(200),
            star_idle: Color32::from_gray(110),
            path_text: Color32::from_gray(215),
            path_match_text: Color32::from_rgb(255, 200, 60),
            path_match_bg: Color32::from_rgba_unmultiplied(255, 200, 60, 35),

            mini_wave_base: Color32::from_rgb(118, 134, 124),
            mini_wave_hover: Color32::from_rgb(162, 184, 170),
            mini_wave_played: Color32::from_rgb(90, 212, 136),
            mini_wave_playhead: Color32::from_rgb(235, 70, 62),
            mini_wave_hover_line: Color32::from_rgba_unmultiplied(255, 255, 255, 160),

            badge_vocal_bg: Color32::from_rgb(108, 64, 180),
            badge_vocal_fg: Color32::from_rgb(240, 232, 255),
            badge_inst_bg: Color32::from_rgb(52, 60, 68),
            badge_inst_fg: Color32::from_rgb(165, 180, 195),

            fader_track_bg: Color32::from_rgb(16, 16, 18),
            fader_track_stroke: Color32::from_rgb(55, 55, 62),
            fader_tick: Color32::from_gray(95),
            fader_cap_bg: Color32::from_gray(195),
            fader_cap_stroke: Color32::from_gray(45),
            fader_cap_line: Color32::from_gray(40),

            move_banner_bg: Color32::from_rgb(38, 78, 52),
            move_banner_stroke: Color32::from_rgb(100, 225, 135),
            move_banner_text: Color32::from_rgb(230, 250, 235),
            toast_bg: Color32::from_rgb(37, 37, 41),
            toast_stroke: Color32::from_rgb(220, 82, 68),
            toast_text: Color32::WHITE,
            drag_ghost_bg: Color32::from_rgb(56, 78, 102),
            drag_ghost_stroke: Color32::from_rgb(220, 82, 68),
            drag_ghost_text: Color32::WHITE,
            shortcut_key_text: Color32::from_rgb(130, 225, 165),
        }
    }

    pub fn light() -> Self {
        Self {
            top_btn_text: Color32::from_gray(65),
            muted_text: Color32::from_gray(105),
            status_text: Color32::from_gray(85),
            status_error: Color32::from_rgb(195, 42, 42),
            status_vocal: Color32::from_rgb(104, 58, 178),
            update_btn_fill: Color32::from_rgb(38, 132, 78),
            update_btn_text: Color32::WHITE,
            update_downloading_text: Color32::from_rgb(26, 118, 62),

            wave_bg: Color32::from_rgb(76, 142, 98),
            wave_border: Color32::from_rgb(52, 102, 68),
            wave_zero_line: Color32::from_rgba_unmultiplied(32, 72, 46, 110),
            wave_divider: Color32::from_rgb(46, 86, 58),
            wave_fill: Color32::from_rgb(226, 246, 232),
            wave_played_fill: Color32::from_rgb(244, 254, 246),
            wave_outline: Color32::from_rgb(42, 84, 56),
            wave_err_text: Color32::from_rgb(255, 224, 224),
            wave_info_text: Color32::from_rgb(236, 250, 240),
            wave_playhead_shadow: Color32::from_rgb(28, 32, 30),
            wave_playhead: Color32::from_rgb(220, 48, 44),
            wave_hover_line: Color32::from_rgba_unmultiplied(255, 255, 255, 195),
            wave_hover_pill_bg: Color32::from_rgba_unmultiplied(20, 30, 24, 215),
            wave_hover_pill_text: Color32::WHITE,

            lib_selected_text: Color32::from_gray(24),
            lib_selected_count: Color32::from_gray(70),
            lib_count: Color32::from_gray(105),
            lib_missing_text: Color32::from_gray(135),
            remove_icon_base: 105,
            folder_selected_bg: Color32::from_rgb(36, 102, 168),
            folder_hovered_bg: Color32::from_rgb(222, 225, 232),
            folder_selected_text: Color32::WHITE,
            folder_text: Color32::from_gray(38),
            folder_selected_count: Color32::from_rgb(222, 236, 252),
            folder_count: Color32::from_gray(110),
            drop_fill: Color32::from_rgba_unmultiplied(46, 158, 86, 42),
            drop_stroke: Color32::from_rgb(34, 138, 72),

            filter_bar_bg: Color32::from_rgb(210, 232, 215),
            filter_bar_text: Color32::from_rgb(24, 62, 34),
            filter_bar_subtext: Color32::from_rgb(42, 92, 54),

            header_bg: Color32::from_rgb(228, 230, 236),
            header_hover_bg: Color32::from_rgb(212, 216, 224),
            header_active_text: Color32::from_gray(20),
            header_text: Color32::from_gray(55),
            star_active: Color32::from_rgb(214, 146, 12),
            star_hover: Color32::from_gray(85),
            star_idle: Color32::from_gray(165),
            path_text: Color32::from_gray(32),
            path_match_text: Color32::from_rgb(155, 88, 0),
            path_match_bg: Color32::from_rgba_unmultiplied(255, 198, 40, 95),

            mini_wave_base: Color32::from_rgb(112, 134, 120),
            mini_wave_hover: Color32::from_rgb(72, 112, 86),
            mini_wave_played: Color32::from_rgb(32, 158, 82),
            mini_wave_playhead: Color32::from_rgb(218, 48, 44),
            mini_wave_hover_line: Color32::from_rgba_unmultiplied(30, 35, 40, 150),

            badge_vocal_bg: Color32::from_rgb(116, 68, 192),
            badge_vocal_fg: Color32::WHITE,
            badge_inst_bg: Color32::from_rgb(214, 220, 228),
            badge_inst_fg: Color32::from_rgb(56, 66, 78),

            fader_track_bg: Color32::from_rgb(198, 202, 210),
            fader_track_stroke: Color32::from_rgb(162, 166, 176),
            fader_tick: Color32::from_gray(130),
            fader_cap_bg: Color32::from_gray(248),
            fader_cap_stroke: Color32::from_gray(115),
            fader_cap_line: Color32::from_gray(95),

            move_banner_bg: Color32::from_rgb(220, 244, 228),
            move_banner_stroke: Color32::from_rgb(46, 156, 86),
            move_banner_text: Color32::from_rgb(22, 76, 40),
            toast_bg: Color32::from_rgb(252, 252, 254),
            toast_stroke: Color32::from_rgb(208, 68, 56),
            toast_text: Color32::from_gray(28),
            drag_ghost_bg: Color32::from_rgb(36, 102, 168),
            drag_ghost_stroke: Color32::from_rgb(208, 68, 56),
            drag_ghost_text: Color32::WHITE,
            shortcut_key_text: Color32::from_rgb(24, 128, 66),
        }
    }
}

pub fn apply_theme_visuals(ctx: &egui::Context, light: bool) {
    let mut visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    let r3 = egui::Rounding::same(3.0);

    if light {
        // Crisp studio light palette
        visuals.extreme_bg_color = Color32::from_rgb(255, 255, 255);
        visuals.panel_fill = Color32::from_rgb(242, 243, 246);
        visuals.window_fill = Color32::from_rgb(248, 249, 251);
        visuals.faint_bg_color = Color32::from_rgb(234, 236, 241);
        visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(198, 202, 210));
        visuals.window_rounding = egui::Rounding::same(4.0);
        visuals.override_text_color = Some(Color32::from_rgb(32, 34, 40));
        visuals.hyperlink_color = Color32::from_rgb(196, 64, 48);

        visuals.selection.bg_fill = Color32::from_rgb(198, 222, 248);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(32, 34, 40));

        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(234, 236, 241);
        visuals.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(238, 240, 244);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(206, 210, 218));
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(56, 60, 68));
        visuals.widgets.noninteractive.rounding = r3;

        visuals.widgets.inactive.bg_fill = Color32::from_rgb(228, 231, 238);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(234, 237, 242);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(192, 196, 206));
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(32, 34, 40));
        visuals.widgets.inactive.rounding = r3;

        visuals.widgets.hovered.bg_fill = Color32::from_rgb(214, 218, 228);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(220, 224, 234);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(150, 156, 168));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(16, 18, 22));
        visuals.widgets.hovered.rounding = r3;

        visuals.widgets.active.bg_fill = Color32::from_rgb(200, 206, 218);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(206, 212, 224);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(208, 68, 56));
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::BLACK);
        visuals.widgets.active.rounding = r3;

        visuals.widgets.open.bg_fill = Color32::from_rgb(220, 224, 232);
        visuals.widgets.open.weak_bg_fill = Color32::from_rgb(226, 230, 238);
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(160, 166, 178));
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::BLACK);
        visuals.widgets.open.rounding = r3;
    } else {
        // DaVinci Resolve dark matte charcoal-slate palette
        visuals.extreme_bg_color = Color32::from_rgb(24, 24, 27);
        visuals.panel_fill = Color32::from_rgb(33, 33, 37);
        visuals.window_fill = Color32::from_rgb(37, 37, 41);
        visuals.faint_bg_color = Color32::from_rgb(40, 40, 45);
        visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(20, 20, 23));
        visuals.window_rounding = egui::Rounding::same(4.0);
        visuals.override_text_color = Some(Color32::from_rgb(214, 216, 222));
        visuals.hyperlink_color = Color32::from_rgb(230, 104, 88);

        // Selection highlight (keep normal text color on selected rows)
        visuals.selection.bg_fill = Color32::from_rgb(56, 78, 102);
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(214, 216, 222));

        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(40, 40, 45);
        visuals.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(36, 36, 40);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 60));
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(190, 192, 198));
        visuals.widgets.noninteractive.rounding = r3;

        visuals.widgets.inactive.bg_fill = Color32::from_rgb(48, 48, 54);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(44, 44, 50);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(62, 62, 70));
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(214, 216, 222));
        visuals.widgets.inactive.rounding = r3;

        visuals.widgets.hovered.bg_fill = Color32::from_rgb(60, 60, 68);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(56, 56, 64);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(92, 94, 104));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(242, 243, 246));
        visuals.widgets.hovered.rounding = r3;

        visuals.widgets.active.bg_fill = Color32::from_rgb(72, 72, 82);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(68, 68, 78);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(220, 82, 68));
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.active.rounding = r3;

        visuals.widgets.open.bg_fill = Color32::from_rgb(52, 52, 58);
        visuals.widgets.open.weak_bg_fill = Color32::from_rgb(48, 48, 54);
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(80, 82, 92));
        visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.open.rounding = r3;
    }

    ctx.set_visuals(visuals);
}
