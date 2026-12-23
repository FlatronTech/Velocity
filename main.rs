#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod css;
mod dom;
mod engine;
mod js;
mod layout;
mod media;
mod net;
mod paint;
mod storage;

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{FontSystem, SwashCache};
use eframe::egui::{
    self, Color32, ColorImage, CursorIcon, Frame, Margin, RichText, Rounding, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};

use crate::css::CursorType;
use crate::dom::{NodeData, NodeId};
use crate::engine::BrowserTab;
use crate::js::ConsoleLevel;
use crate::net::{normalize_input_url, NetClient};
use crate::storage::{SearchEngine, Storage, ThemeMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DevToolsTab {
    Elements,
    Console,
    Network,
    Performance,
}

struct CeglaApp {
    storage: Storage,
    net: NetClient,
    font_system: FontSystem,
    swash_cache: SwashCache,

    tabs: Vec<BrowserTab>,
    active_tab: usize,
    next_tab_id: usize,
    url_input: String,

    viewport_tex: Option<TextureHandle>,
    tab_favicons: HashMap<usize, TextureHandle>,
    show_devtools: bool,
    devtools_tab: DevToolsTab,
    console_input: String,
    selected_dom_node: Option<NodeId>,
    theme_applied: Option<ThemeMode>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
}

impl CeglaApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let storage = Storage::load();
        let mut net = NetClient::new(storage.data.settings.adblock_enabled);
        let mut font_system = FontSystem::new();
        let egui_ctx = cc.egui_ctx.clone();
        let repaint_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            egui_ctx.request_repaint();
        });

        let mut first_tab = BrowserTab::new(1, storage.data.settings.default_zoom);
        let home = storage.data.settings.homepage.clone();
        first_tab.navigate(&home, true, &mut net, &storage.data, &mut font_system);
        let url_input = first_tab.url.clone();

        Self {
            storage,
            net,
            font_system,
            swash_cache: SwashCache::new(),
            tabs: vec![first_tab],
            active_tab: 0,
            next_tab_id: 2,
            url_input,
            viewport_tex: None,
            tab_favicons: HashMap::new(),
            show_devtools: false,
            devtools_tab: DevToolsTab::Elements,
            console_input: String::new(),
            selected_dom_node: None,
            theme_applied: None,
            repaint_cb,
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let mode = self.storage.data.settings.theme;
        if self.theme_applied == Some(mode) {
            return;
        }
        self.theme_applied = Some(mode);

        let mut visuals = match mode {
            ThemeMode::Light => egui::Visuals::light(),
            ThemeMode::Dark | ThemeMode::Midnight => egui::Visuals::dark(),
        };

        let (bg_panel, bg_widget, bg_hover, fg_text, border) = match mode {
            ThemeMode::Dark => (
                Color32::from_rgb(15, 23, 42),
                Color32::from_rgb(30, 41, 59),
                Color32::from_rgb(51, 65, 85),
                Color32::from_rgb(241, 245, 249),
                Color32::from_rgb(51, 65, 85),
            ),
            ThemeMode::Midnight => (
                Color32::from_rgb(9, 11, 18),
                Color32::from_rgb(18, 22, 34),
                Color32::from_rgb(34, 41, 61),
                Color32::from_rgb(226, 232, 240),
                Color32::from_rgb(35, 42, 60),
            ),
            ThemeMode::Light => (
                Color32::from_rgb(241, 245, 249),
                Color32::from_rgb(255, 255, 255),
                Color32::from_rgb(226, 232, 240),
                Color32::from_rgb(15, 23, 42),
                Color32::from_rgb(203, 213, 225),
            ),
        };

        visuals.panel_fill = bg_panel;
        visuals.window_fill = bg_panel;
        visuals.extreme_bg_color = bg_widget;
        visuals.widgets.noninteractive.bg_fill = bg_widget;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, fg_text);
        visuals.widgets.inactive.bg_fill = bg_widget;
        visuals.widgets.inactive.weak_bg_fill = bg_widget;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, fg_text);
        visuals.widgets.hovered.bg_fill = bg_hover;
        visuals.widgets.hovered.weak_bg_fill = bg_hover;
        visuals.widgets.active.bg_fill = Color32::from_rgb(249, 115, 22);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border);
        visuals.selection.bg_fill = Color32::from_rgb(249, 115, 22);
        visuals.window_rounding = Rounding::same(10.0);

        ctx.set_visuals(visuals);
    }

    fn new_tab(&mut self, url: &str) {
        let mut tab = BrowserTab::new(self.next_tab_id, self.storage.data.settings.default_zoom);
        self.next_tab_id += 1;
        tab.start_navigate(
            url,
            true,
            &mut self.net,
            &self.storage.data,
            &mut self.font_system,
            Some(Arc::clone(&self.repaint_cb)),
        );
        self.url_input = tab.url.clone();
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.viewport_tex = None;
    }

    fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 {
            let home = self.storage.data.settings.homepage.clone();
            self.navigate_active(&home);
            return;
        }
        self.tabs.remove(idx);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.url_input = self.tabs[self.active_tab].url.clone();
    }

    fn navigate_active(&mut self, raw_input: &str) {
        let url = normalize_input_url(raw_input, self.storage.data.settings.search_engine);
        let tab = &mut self.tabs[self.active_tab];
        tab.start_navigate(
            &url,
            true,
            &mut self.net,
            &self.storage.data,
            &mut self.font_system,
            Some(Arc::clone(&self.repaint_cb)),
        );
        self.url_input = tab.url.clone();
        if !tab.is_loading {
            self.storage.add_history(&tab.title, &tab.url);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (ctrl_t, ctrl_w, ctrl_r, f5, f12, ctrl_plus, ctrl_minus, ctrl_zero) =
            ctx.input(|i| {
                (
                    i.modifiers.ctrl && i.key_pressed(egui::Key::T),
                    i.modifiers.ctrl && i.key_pressed(egui::Key::W),
                    i.modifiers.ctrl && i.key_pressed(egui::Key::R),
                    i.key_pressed(egui::Key::F5),
                    i.key_pressed(egui::Key::F12),
                    i.modifiers.ctrl && i.key_pressed(egui::Key::Equals),
                    i.modifiers.ctrl && i.key_pressed(egui::Key::Minus),
                    i.modifiers.ctrl && i.key_pressed(egui::Key::Num0),
                )
            });

        if ctrl_t {
            let home = self.storage.data.settings.homepage.clone();
            self.new_tab(&home);
        }
        if ctrl_w {
            self.close_tab(self.active_tab);
        }
        if ctrl_r || f5 {
            let url = self.tabs[self.active_tab].url.clone();
            self.tabs[self.active_tab].start_navigate(
                &url,
                false,
                &mut self.net,
                &self.storage.data,
                &mut self.font_system,
                Some(Arc::clone(&self.repaint_cb)),
            );
        }
        if f12 {
            self.show_devtools = !self.show_devtools;
        }
        if ctrl_plus {
            let tab = &mut self.tabs[self.active_tab];
            tab.zoom = (tab.zoom + 0.1).min(2.5);
            tab.dirty_layout = true;
            tab.dirty_paint = true;
        }
        if ctrl_minus {
            let tab = &mut self.tabs[self.active_tab];
            tab.zoom = (tab.zoom - 0.1).max(0.5);
            tab.dirty_layout = true;
            tab.dirty_paint = true;
        }
        if ctrl_zero {
            let tab = &mut self.tabs[self.active_tab];
            tab.zoom = 1.0;
            tab.dirty_layout = true;
            tab.dirty_paint = true;
        }
    }
}

impl eframe::App for CeglaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        self.handle_shortcuts(ctx);

        let mut any_loading = false;
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if let Some((title, url)) = tab.poll_loading(
                &mut self.net,
                &self.storage.data,
                &mut self.font_system,
                Some(Arc::clone(&self.repaint_cb)),
            ) {
                self.tab_favicons.remove(&tab.id);
                self.storage.add_history(&title, &url);
                if idx == self.active_tab {
                    self.url_input = url;
                    self.viewport_tex = None;
                    ctx.request_repaint();
                }
            }
            if tab.is_loading {
                any_loading = true;
            }
        }
        if any_loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else if self.tabs[self.active_tab].js.is_some() {
            let tab_id = self.tabs[self.active_tab].id;
            self.tabs[self.active_tab].tick(&mut self.net, &self.storage.data);
            if self.tabs[self.active_tab].favicon_dirty {
                self.tab_favicons.remove(&tab_id);
                self.tabs[self.active_tab].favicon_dirty = false;
            }
            let has_canvas = self.tabs[self.active_tab]
                .canvases
                .lock()
                .map(|c| !c.is_empty())
                .unwrap_or(false);
            let interval_ms = if has_canvas { 16 } else { 50 };
            ctx.request_repaint_after(std::time::Duration::from_millis(interval_ms));
        }

        let accent = Color32::from_rgb(249, 115, 22);

        // Top Chrome: Tab Bar + Nav Bar + Bookmarks Bar
        egui::TopBottomPanel::top("cegla_chrome")
            .frame(
                Frame::none()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                // 1. Tab Strip
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("")
                            .strong()
                            .size(13.0)
                            .color(accent),
                    );
                    ui.add_space(6.0);

                    let mut switch_to = None;
                    let mut close_idx = None;
                    for (idx, tab) in self.tabs.iter().enumerate() {
                        let is_active = idx == self.active_tab;
                        let title_short: String = if tab.title.chars().count() > 22 {
                            format!("{}…", tab.title.chars().take(21).collect::<String>())
                        } else {
                            tab.title.clone()
                        };

                        let fill = if is_active {
                            ctx.style().visuals.extreme_bg_color
                        } else {
                            Color32::TRANSPARENT
                        };
                        let stroke = if is_active {
                            Stroke::new(1.0_f32, accent)
                        } else {
                            Stroke::new(1.0_f32, Color32::from_gray(70))
                        };

                        Frame::none()
                            .fill(fill)
                            .stroke(stroke)
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 4.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    // Chrome-style loading spinner OR Favicon before title
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(14.0, 14.0),
                                        Sense::hover(),
                                    );
                                    if tab.is_loading {
                                        let time = ctx.input(|i| i.time) as f32;
                                        let center = icon_rect.center();
                                        let radius = 5.5_f32;
                                        let start_angle = time * 5.2;
                                        let sweep = std::f32::consts::PI * 1.45;
                                        let steps = 18;
                                        let mut pts = Vec::with_capacity(steps + 1);
                                        for s in 0..=steps {
                                            let a = start_angle + (s as f32 / steps as f32) * sweep;
                                            pts.push(egui::pos2(
                                                center.x + a.cos() * radius,
                                                center.y + a.sin() * radius,
                                            ));
                                        }
                                        ui.painter().add(egui::Shape::line(
                                            pts,
                                            Stroke::new(2.0_f32, Color32::from_rgb(59, 130, 246)),
                                        ));
                                    } else if let Some(fav_pix) = &tab.favicon {
                                        let tex = self.tab_favicons.entry(tab.id).or_insert_with(|| {
                                            let img = ColorImage::from_rgba_premultiplied(
                                                [fav_pix.width() as usize, fav_pix.height() as usize],
                                                fav_pix.data(),
                                            );
                                            ctx.load_texture(
                                                format!("fav_{}", tab.id),
                                                img,
                                                TextureOptions::LINEAR,
                                            )
                                        });
                                        ui.painter().image(
                                            tex.id(),
                                            icon_rect,
                                            egui::Rect::from_min_max(
                                                egui::pos2(0.0, 0.0),
                                                egui::pos2(1.0, 1.0),
                                            ),
                                            Color32::WHITE,
                                        );
                                    } else {
                                        ui.painter().circle_stroke(
                                            icon_rect.center(),
                                            5.0_f32,
                                            Stroke::new(1.3_f32, Color32::from_gray(140)),
                                        );
                                    }

                                    if tab.media.any_playing() {
                                        ui.label(RichText::new("🔊").size(12.0).color(accent));
                                    }
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(&title_short)
                                                    .size(12.5)
                                                    .strong(),
                                            )
                                            .sense(Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        switch_to = Some(idx);
                                    }
                                    if ui
                                        .small_button(RichText::new("×").size(13.0))
                                        .clicked()
                                    {
                                        close_idx = Some(idx);
                                    }
                                });
                            });
                    }

                    if let Some(idx) = switch_to {
                        self.active_tab = idx;
                        self.url_input = self.tabs[idx].url.clone();
                        self.viewport_tex = None;
                    }
                    if let Some(idx) = close_idx {
                        self.close_tab(idx);
                        self.viewport_tex = None;
                    }

                    if ui
                        .add(
                            egui::Button::new(RichText::new("+").size(15.0).strong())
                                .rounding(Rounding::same(8.0)),
                        )
                        .on_hover_text("New Tab")
                        .clicked()
                    {
                        let home = self.storage.data.settings.homepage.clone();
                        self.new_tab(&home);
                    }
                });

                ui.add_space(5.0);

                // 2. Navigation Bar & Omnibox
                ui.horizontal(|ui| {
                    let can_back = self.tabs[self.active_tab].can_go_back();
                    let can_fwd = self.tabs[self.active_tab].can_go_forward();

                    if ui
                        .add_enabled(can_back, egui::Button::new("◀").rounding(Rounding::same(7.0)))
                        .on_hover_text("Back")
                        .clicked()
                    {
                        let tab = &mut self.tabs[self.active_tab];
                        tab.history_idx -= 1;
                        let target = tab.history[tab.history_idx].clone();
                        tab.start_navigate(
                            &target,
                            false,
                            &mut self.net,
                            &self.storage.data,
                            &mut self.font_system,
                            Some(Arc::clone(&self.repaint_cb)),
                        );
                        self.url_input = tab.url.clone();
                    }

                    if ui
                        .add_enabled(can_fwd, egui::Button::new("▶").rounding(Rounding::same(7.0)))
                        .on_hover_text("Dalej")
                        .clicked()
                    {
                        let tab = &mut self.tabs[self.active_tab];
                        tab.history_idx += 1;
                        let target = tab.history[tab.history_idx].clone();
                        tab.start_navigate(
                            &target,
                            false,
                            &mut self.net,
                            &self.storage.data,
                            &mut self.font_system,
                            Some(Arc::clone(&self.repaint_cb)),
                        );
                        self.url_input = tab.url.clone();
                    }

                    let reload_icon = if self.tabs[self.active_tab].is_loading {
                        "⏳"
                    } else {
                        "↻"
                    };
                    if ui
                        .add(egui::Button::new(reload_icon).rounding(Rounding::same(7.0)))
                        .on_hover_text("Refresh")
                        .clicked()
                    {
                        let target = self.tabs[self.active_tab].url.clone();
                        self.tabs[self.active_tab].start_navigate(
                            &target,
                            false,
                            &mut self.net,
                            &self.storage.data,
                            &mut self.font_system,
                            Some(Arc::clone(&self.repaint_cb)),
                        );
                    }

                    if ui
                        .add(egui::Button::new("⌂").rounding(Rounding::same(7.0)))
                        .on_hover_text("Homescreen")
                        .clicked()
                    {
                        let home = self.storage.data.settings.homepage.clone();
                        self.navigate_active(&home);
                    }

                    // Security badge
                    let current_url = self.tabs[self.active_tab].url.clone();
                    let (sec_label, sec_color) = if current_url.starts_with("https://") {
                        ("🔒︎", Color32::from_rgb(34, 197, 94))
                    } else if current_url.starts_with("velocity://") {
                        ("", accent)
                    } else {
                        ("🔓︎", Color32::from_rgb(234, 179, 8))
                    };
                    ui.label(RichText::new(sec_label).size(11.0).strong().color(sec_color));

                    // Omnibox
                    let omnibox_w = (ui.available_width() - 340.0).max(160.0);
                    let resp = ui.add_sized(
                        [omnibox_w, 28.0],
                        egui::TextEdit::singleline(&mut self.url_input)
                            .hint_text("Type an URL...")
                            .margin(Vec2::new(10.0, 5.0)),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let input = self.url_input.clone();
                        self.navigate_active(&input);
                    }

                    // Bookmark toggle
                    let is_bm = self.storage.is_bookmarked(&current_url);
                    let star = if is_bm { "★" } else { "☆" };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(star).color(if is_bm {
                                accent
                            } else {
                                Color32::GRAY
                            }))
                            .rounding(Rounding::same(7.0)),
                        )
                        .on_hover_text("Add/Delete a bookmark")
                        .clicked()
                    {
                        let title = self.tabs[self.active_tab].title.clone();
                        self.storage.toggle_bookmark(&title, &current_url);
                    }

                    // AdBlocker badge
                    let shield_text = if self.net.adblock_enabled {
                        format!("🛡 {}", self.net.blocked_count)
                    } else {
                        "🛡 OFF".to_string()
                    };
                    if ui
                        .add(egui::Button::new(shield_text).rounding(Rounding::same(7.0)))
                        .on_hover_text("VelocityShield AdBlocker")
                        .clicked()
                    {
                        self.net.adblock_enabled = !self.net.adblock_enabled;
                        self.storage.data.settings.adblock_enabled = self.net.adblock_enabled;
                        self.storage.save();
                    }

                    // Zoom indicator
                    let zoom_pct = (self.tabs[self.active_tab].zoom * 100.0).round() as i32;
                    if ui
                        .add(egui::Button::new(format!("{}%", zoom_pct)).rounding(Rounding::same(7.0)))
                        .on_hover_text("Kliknij, aby zresetować powiększenie (Ctrl+0)")
                        .clicked()
                    {
                        let tab = &mut self.tabs[self.active_tab];
                        tab.zoom = 1.0;
                        tab.dirty_layout = true;
                        tab.dirty_paint = true;
                    }

                    // DevTools toggle
                    if ui
                        .selectable_label(self.show_devtools, "DevTools")
                        .on_hover_text("Developer Tools (F12)")
                        .clicked()
                    {
                        self.show_devtools = !self.show_devtools;
                    }

                    // Menu
                    ui.menu_button("☰", |ui| {
                        ui.label(RichText::new("Navigation").strong());
                        if ui.button("New Tab").clicked() {
                            self.new_tab("velocity://newtab");
                            ui.close_menu();
                        }
                        if ui.button("Engine Showcase").clicked() {
                            self.navigate_active("velocity://showcase");
                            ui.close_menu();
                        }
                        if ui.button("History").clicked() {
                            self.navigate_active("velocity://history");
                            ui.close_menu();
                        }
                        if ui.button("Bookmarks").clicked() {
                            self.navigate_active("velocity://bookmarks");
                            ui.close_menu();
                        }
                        if ui.button("Settings").clicked() {
                            self.navigate_active("velocity://settings");
                            ui.close_menu();
                        }

                        ui.separator();
                        ui.label(RichText::new("Interface theme").strong());
                        for (m, label) in [
                            (ThemeMode::Dark, "Dark"),
                            (ThemeMode::Midnight, "Midnight"),
                            (ThemeMode::Light, "Light"),
                        ] {
                            if ui
                                .selectable_label(self.storage.data.settings.theme == m, label)
                                .clicked()
                            {
                                self.storage.data.settings.theme = m;
                                self.storage.save();
                                self.theme_applied = None;
                            }
                        }

                        ui.separator();
                        ui.label(RichText::new("Search Engine").strong());
                        for se in [
                            SearchEngine::DuckDuckGo,
                            SearchEngine::Google,
                            SearchEngine::Bing,
                            SearchEngine::Brave,
                        ] {
                            if ui
                                .selectable_label(
                                    self.storage.data.settings.search_engine == se,
                                    se.name(),
                                )
                                .clicked()
                            {
                                self.storage.data.settings.search_engine = se;
                                self.storage.save();
                            }
                        }

                        ui.separator();
                        let mut js_on = self.storage.data.settings.js_enabled;
                        if ui.checkbox(&mut js_on, "Javascript").changed() {
                            self.storage.data.settings.js_enabled = js_on;
                            self.storage.save();
                        }
                        let mut bm_bar = self.storage.data.settings.show_bookmarks_bar;
                        if ui.checkbox(&mut bm_bar, "Bookmarks bar").changed() {
                            self.storage.data.settings.show_bookmarks_bar = bm_bar;
                            self.storage.save();
                        }
                        if ui.button("Clear history").clicked() {
                            self.storage.clear_history();
                            ui.close_menu();
                        }
                    });
                });

                // 3. Bookmarks Bar
                if self.storage.data.settings.show_bookmarks_bar && !self.storage.data.bookmarks.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let bms = self.storage.data.bookmarks.clone();
                        for bm in bms.iter().take(12) {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(&bm.title).size(11.5))
                                        .frame(false),
                                )
                                .on_hover_text(&bm.url)
                                .clicked()
                            {
                                self.navigate_active(&bm.url);
                            }
                        }
                    });
                }
            });

        // DevTools Side Panel
        if self.show_devtools {
            egui::SidePanel::right("cegla_devtools")
                .default_width(370.0)
                .min_width(280.0)
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.devtools_tab, DevToolsTab::Elements, "Elements");
                        ui.selectable_value(&mut self.devtools_tab, DevToolsTab::Console, "Console");
                        ui.selectable_value(&mut self.devtools_tab, DevToolsTab::Network, "Network");
                        ui.selectable_value(&mut self.devtools_tab, DevToolsTab::Performance, "Perf");
                    });
                    ui.separator();

                    let tab = &mut self.tabs[self.active_tab];
                    match self.devtools_tab {
                        DevToolsTab::Elements => {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                if let Ok(dom) = tab.dom.lock() {
                                    for node in &dom.nodes {
                                        if let NodeData::Element(el) = &node.data {
                                            let id_str = el
                                                .id
                                                .as_ref()
                                                .map(|s| format!("#{}", s))
                                                .unwrap_or_default();
                                            let cls_str = if el.classes.is_empty() {
                                                String::new()
                                            } else {
                                                format!(".{}", el.classes.join("."))
                                            };
                                            let label = format!("<{}{}{}>", el.tag, id_str, cls_str);
                                            if ui
                                                .selectable_label(
                                                    self.selected_dom_node == Some(node.id),
                                                    RichText::new(label).monospace().size(12.0),
                                                )
                                                .clicked()
                                            {
                                                self.selected_dom_node = Some(node.id);
                                            }
                                        }
                                    }
                                }
                                if let Some(nid) = self.selected_dom_node {
                                    if let Some(st) = tab.styles.get(nid) {
                                        ui.separator();
                                        ui.label(RichText::new("Computed Style").strong());
                                        ui.label(format!("display: {:?}", st.display));
                                        ui.label(format!("font-size: {:.1}px", st.font_size));
                                        ui.label(format!(
                                            "color: rgba({},{},{},{})",
                                            st.color.r, st.color.g, st.color.b, st.color.a
                                        ));
                                        ui.label(format!(
                                            "bg: rgba({},{},{},{})",
                                            st.background_color.r,
                                            st.background_color.g,
                                            st.background_color.b,
                                            st.background_color.a
                                        ));
                                        ui.label(format!(
                                            "padding: {:.0} {:.0} {:.0} {:.0}",
                                            st.padding.top, st.padding.right, st.padding.bottom, st.padding.left
                                        ));
                                    }
                                }
                            });
                        }
                        DevToolsTab::Console => {
                            egui::ScrollArea::vertical()
                                .max_height(ui.available_height() - 48.0)
                                .show(ui, |ui| {
                                    for entry in &tab.console_logs {
                                        let color = match entry.level {
                                            ConsoleLevel::Error => Color32::from_rgb(248, 113, 113),
                                            ConsoleLevel::Warn => Color32::from_rgb(250, 204, 21),
                                            ConsoleLevel::Info => Color32::from_rgb(56, 189, 248),
                                            ConsoleLevel::Log => Color32::from_rgb(226, 232, 240),
                                        };
                                        ui.label(
                                            RichText::new(&entry.message)
                                                .monospace()
                                                .size(12.0)
                                                .color(color),
                                        );
                                    }
                                });
                            ui.separator();
                            ui.horizontal(|ui| {
                                let resp = ui.add_sized(
                                    [ui.available_width() - 60.0, 26.0],
                                    egui::TextEdit::singleline(&mut self.console_input)
                                        .hint_text("Uruchom kod JS..."),
                                );
                                let run = ui.button("Run").clicked()
                                    || (resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                                if run && !self.console_input.trim().is_empty() {
                                    let code = self.console_input.clone();
                                    self.console_input.clear();
                                    if let Ok(res) = tab.eval_console(&code) {
                                        tab.console_logs.push(crate::js::ConsoleEntry {
                                            level: ConsoleLevel::Info,
                                            message: format!("← {}", res),
                                        });
                                    }
                                }
                            });
                        }
                        DevToolsTab::Network => {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                for n in &tab.network_logs {
                                    let status_color = if n.blocked {
                                        Color32::from_rgb(249, 115, 22)
                                    } else if n.status >= 200 && n.status < 300 {
                                        Color32::from_rgb(34, 197, 94)
                                    } else {
                                        Color32::from_rgb(248, 113, 113)
                                    };
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(if n.blocked {
                                                "BLK".to_string()
                                            } else {
                                                n.status.to_string()
                                            })
                                            .strong()
                                            .color(status_color),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "{} {} ({} B, {} ms)",
                                                n.method, n.content_type, n.size_bytes, n.duration_ms
                                            ))
                                            .size(11.5),
                                        );
                                    });
                                    ui.label(RichText::new(&n.url).size(11.0).color(Color32::GRAY));
                                    ui.separator();
                                }
                            });
                        }
                        DevToolsTab::Performance => {
                            ui.label(RichText::new("Engine Performance").strong().size(15.0));
                            ui.add_space(8.0);
                            ui.label(format!("HTML5 Parse: {:.2} ms", tab.metrics.parse_ms));
                            ui.label(format!("CSS3 Cascade: {:.2} ms", tab.metrics.style_ms));
                            ui.label(format!("Taffy Layout: {:.2} ms", tab.metrics.layout_ms));
                            ui.label(format!("Tiny-Skia Paint: {:.2} ms", tab.metrics.paint_ms));
                            ui.separator();
                            ui.label(format!("DOM nodes: {}", tab.metrics.dom_nodes));
                            ui.label(format!("Layout Boxes: {}", tab.metrics.layout_boxes));
                            ui.label(format!("Document size: {:.0} px", tab.layout.total_height));
                        }
                    }
                });
        }

        // Main Browser Viewport
        egui::CentralPanel::default()
            .frame(Frame::none())
            .show(ctx, |ui| {
                let avail = ui.available_size();
                let vp_w = (avail.x.max(100.0)) as u32;
                let vp_h = (avail.y.max(100.0)) as u32;

                // Handle keyboard input for focused HTML <input>/<textarea> and JS key events
                if !ctx.wants_keyboard_input() {
                    let tab = &mut self.tabs[self.active_tab];
                    let events = ctx.input(|i| i.events.clone());
                    let mut submit_enter = false;
                    if let Some(focus_id) = tab.focus_node {
                        let init_val = tab.dom.lock().ok().and_then(|d| {
                            d.element(focus_id).and_then(|e| {
                                let is_txt = e.tag == "textarea"
                                    || (e.tag == "input"
                                        && !matches!(
                                            e.attrs.get("type").map(|s| s.to_lowercase()).as_deref(),
                                            Some("checkbox") | Some("radio") | Some("submit")
                                        ));
                                if is_txt {
                                    Some(e.attrs.get("value").cloned().unwrap_or_default())
                                } else {
                                    None
                                }
                            })
                        });

                        if let Some(default_val) = init_val {
                            let mut changed = false;
                            for ev in &events {
                                match ev {
                                    egui::Event::Text(txt) => {
                                        if let Ok(mut fv) = tab.form_values.lock() {
                                            fv.entry(focus_id).or_insert_with(|| default_val.clone()).push_str(txt);
                                        }
                                        changed = true;
                                    }
                                    egui::Event::Paste(txt) => {
                                        if let Ok(mut fv) = tab.form_values.lock() {
                                            fv.entry(focus_id).or_insert_with(|| default_val.clone()).push_str(txt);
                                        }
                                        changed = true;
                                    }
                                    egui::Event::Key {
                                        key: egui::Key::Backspace,
                                        pressed: true,
                                        ..
                                    } => {
                                        if let Ok(mut fv) = tab.form_values.lock() {
                                            let val = fv.entry(focus_id).or_insert_with(|| default_val.clone());
                                            if !val.is_empty() {
                                                val.pop();
                                                changed = true;
                                            }
                                        }
                                    }
                                    egui::Event::Key {
                                        key: egui::Key::Enter,
                                        pressed: true,
                                        ..
                                    } => {
                                        submit_enter = true;
                                    }
                                    _ => {}
                                }
                            }
                            if changed {
                                if let Some(js) = &mut tab.js {
                                    let _ = js.eval(&format!("__ceglaDispatchEvent({}, 'input')", focus_id));
                                }
                                tab.dirty_layout = true;
                                tab.dirty_paint = true;
                            }
                        }
                    }
                    if submit_enter {
                        if let Some(nav_url) = tab.submit_focused_form(
                            &mut self.net,
                            &self.storage.data,
                            &mut self.font_system,
                            Some(Arc::clone(&self.repaint_cb)),
                        ) {
                            self.url_input = nav_url.clone();
                            let t = tab.title.clone();
                            self.storage.add_history(&t, &nav_url);
                        }
                    } else if let Some(js) = &mut tab.js {
                        for ev in &events {
                            if let egui::Event::Key { key, pressed, .. } = ev {
                                let key_name = match key {
                                    egui::Key::Space => Some((" ", 32)),
                                    egui::Key::ArrowUp => Some(("ArrowUp", 38)),
                                    egui::Key::ArrowDown => Some(("ArrowDown", 40)),
                                    egui::Key::ArrowLeft => Some(("ArrowLeft", 37)),
                                    egui::Key::ArrowRight => Some(("ArrowRight", 39)),
                                    egui::Key::Enter => Some(("Enter", 13)),
                                    _ => None,
                                };
                                if let Some((kstr, code)) = key_name {
                                    let ev_type = if *pressed { "keydown" } else { "keyup" };
                                    let kjson = serde_json::to_string(kstr).unwrap_or_else(|_| "\"\"".to_string());
                                    let (_, m) = js.eval(&format!(
                                        "{{ const e = new Event('{}', {{bubbles:true}}); e.key = {}; e.code = {}; e.keyCode = {}; e.which = {}; document.dispatchEvent && document.dispatchEvent(e); window.dispatchEvent && window.dispatchEvent(e); }}",
                                        ev_type, kjson, kjson, code, code
                                    ));
                                    if m {
                                        tab.dirty_paint = true;
                                    }
                                }
                            }
                        }
                    }
                }

                // Recompute style/layout/paint if needed
                let tab = &mut self.tabs[self.active_tab];
                let did_repaint = tab.recompute_if_needed(&mut self.font_system, &mut self.swash_cache, vp_w, vp_h);

                if let Some(pix) = &tab.cached_pixmap {
                    if did_repaint || self.viewport_tex.is_none() {
                        let img = ColorImage::from_rgba_premultiplied(
                            [pix.width() as usize, pix.height() as usize],
                            pix.data(),
                        );
                        match &mut self.viewport_tex {
                            Some(tex) => tex.set(img, TextureOptions::LINEAR),
                            None => {
                                self.viewport_tex = Some(ctx.load_texture(
                                    "cegla_viewport",
                                    img,
                                    TextureOptions::LINEAR,
                                ));
                            }
                        }
                    }

                    let tex = self.viewport_tex.as_ref().unwrap();
                    let rect = ui.available_rect_before_wrap();
                    let response = ui.allocate_rect(rect, Sense::click_and_drag());
                    ui.painter().image(
                        tex.id(),
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );

                    // Mouse wheel scroll
                    if response.hovered() {
                        let scroll_delta = ctx.input(|i| i.smooth_scroll_delta.y);
                        if scroll_delta.abs() > 0.1 {
                            let max_scroll = (tab.layout.total_height - vp_h as f32 / tab.zoom).max(0.0);
                            tab.scroll_y = (tab.scroll_y - scroll_delta).clamp(0.0, max_scroll);
                            tab.dirty_scroll = true;
                        }
                        if let Some(pos) = response.hover_pos() {
                            let lx = pos.x - rect.left();
                            let ly = pos.y - rect.top();
                            tab.handle_hover(lx, ly);
                            if ctx.input(|i| i.pointer.primary_pressed()) {
                                ctx.memory_mut(|m| m.surrender_focus(egui::Id::NULL));
                                tab.handle_mouse_event("mousedown", lx, ly);
                            }
                            if response.dragged() || ctx.input(|i| i.pointer.primary_down() && i.pointer.delta().length_sq() > 0.1) {
                                tab.handle_mouse_event("mousemove", lx, ly);
                            }
                            if ctx.input(|i| i.pointer.primary_released()) {
                                tab.handle_mouse_event("mouseup", lx, ly);
                            }
                        }
                    } else if response.dragged() {
                        if let Some(pos) = response.interact_pointer_pos() {
                            let lx = pos.x - rect.left();
                            let ly = pos.y - rect.top();
                            tab.handle_mouse_event("mousemove", lx, ly);
                        }
                    }
                    if ctx.input(|i| i.pointer.primary_released()) && !response.hovered() {
                        if let Some(pos) = response.interact_pointer_pos() {
                            let lx = pos.x - rect.left();
                            let ly = pos.y - rect.top();
                            tab.handle_mouse_event("mouseup", lx, ly);
                        }
                    }

                    // Cursor icon
                    match tab.hover_cursor {
                        CursorType::Pointer => ctx.set_cursor_icon(CursorIcon::PointingHand),
                        CursorType::Text => ctx.set_cursor_icon(CursorIcon::Text),
                        CursorType::Default => {}
                    }

                    // Click handling
                    if response.clicked() {
                        ctx.memory_mut(|m| m.surrender_focus(egui::Id::NULL));
                        if let Some(pos) = response.interact_pointer_pos() {
                            let lx = pos.x - rect.left();
                            let ly = pos.y - rect.top();
                            if let Some(nav_url) = tab.handle_click(
                                lx,
                                ly,
                                &mut self.net,
                                &self.storage.data,
                                &mut self.font_system,
                                Some(Arc::clone(&self.repaint_cb)),
                            ) {
                                self.url_input = nav_url.clone();
                                let t = tab.title.clone();
                                self.storage.add_history(&t, &nav_url);
                            }
                        }
                    }

                    // Interactive <select> dropdown popup
                    if let Some((sel_id, opts)) = tab.active_select.clone() {
                        let mut picked: Option<String> = None;
                        let mut close_popup = false;
                        egui::Window::new("select_dropdown")
                            .title_bar(false)
                            .resizable(false)
                            .collapsible(false)
                            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                            .show(ctx, |ui| {
                                ui.set_min_width(240.0);
                                ui.label(RichText::new("Wybierz opcję").strong().size(13.0));
                                ui.separator();
                                for (val, lbl) in &opts {
                                    if ui.selectable_label(false, lbl).clicked() {
                                        picked = Some(val.clone());
                                    }
                                }
                                ui.separator();
                                if ui.button("Zamknij").clicked() {
                                    close_popup = true;
                                }
                            });
                        if let Some(v) = picked {
                            tab.select_option(sel_id, &v, &mut self.net, &self.storage.data);
                        } else if close_popup {
                            tab.active_select = None;
                        }
                    }

                    // Bottom-left link hover status pill
                    if let Some(link) = &tab.hover_link {
                        let pill_pos = egui::pos2(rect.left() + 8.0, rect.bottom() - 26.0);
                        let text: String = if link.chars().count() > 75 {
                            format!("{}…", link.chars().take(74).collect::<String>())
                        } else {
                            link.clone()
                        };
                        let galley = ui.painter().layout_no_wrap(
                            text,
                            egui::FontId::proportional(11.5),
                            Color32::from_rgb(241, 245, 249),
                        );
                        let bg_rect = egui::Rect::from_min_size(
                            pill_pos,
                            galley.size() + Vec2::new(14.0, 6.0),
                        );
                        ui.painter().rect_filled(
                            bg_rect,
                            Rounding::same(6.0),
                            Color32::from_rgba_premultiplied(15, 23, 42, 230),
                        );
                        ui.painter().galley(
                            pill_pos + Vec2::new(7.0, 3.0),
                            galley,
                            Color32::WHITE,
                        );
                    }
                }
            });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Velocity")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([800.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Velocity",
        options,
        Box::new(|cc| Ok(Box::new(CeglaApp::new(cc)))),
    )
}
