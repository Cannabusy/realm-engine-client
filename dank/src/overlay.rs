//! Transparent click-through Rust `egui` overlay anchored to `RotMG Exalt`.
//!
//! Replaces the C++ ImGui overlay:
//! - Tracks the `RotMG Exalt` client area (position + size) while the game runs.
//! - Renders always-on foreground overlays (FPS badge, W2S KillAura reticle,
//!   imminent Threat alert, Dodge path / BagLooter marker) in click-through mode.
//! - Toggles a 6-tab interactive HUD (`World`, `Camera`, `Player`, `Combat`,
//!   `Visuals`, `Test`) on `Insert` (`VK_INSERT`) synced to `AppState` + IPC.

use crate::ipc_bridge::CameraSnapshot;
use crate::AppState;
use eframe::egui;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetLayeredWindowAttributes,
    SetWindowLongPtrW, GWL_EXSTYLE, LWA_COLORKEY, WS_EX_LAYERED, WS_EX_NOACTIVATE,
};

static OVERLAY_SPAWNED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayTab {
    Combat,
    Defense,
    Utility,
    Movement,
    Visual,
    Network,
    Test,
}

pub fn spawn(app: AppHandle) {
    if OVERLAY_SPAWNED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("DankRealm Overlay")
                .with_transparent(true)
                .with_decorations(false)
                .with_always_on_top()
                .with_mouse_passthrough(true)
                .with_taskbar(false)
                .with_inner_size([800.0, 600.0]),
            event_loop_builder: Some(Box::new(|builder| {
                #[cfg(windows)]
                {
                    use winit::platform::windows::EventLoopBuilderExtWindows;
                    builder.with_any_thread(true);
                }
            })),
            ..Default::default()
        };

        if let Err(e) = eframe::run_native(
            "DankRealm Overlay",
            options,
            Box::new(move |cc| {
                apply_dank_theme(&cc.egui_ctx);
                Ok(Box::new(DankOverlayApp::new(app)))
            }),
        ) {
            eprintln!("[overlay] eframe exited with error: {e}");
        }
    });
}

#[derive(Clone)]
struct PendingHudBind {
    key: String,
    label: String,
    is_menu_toggle: bool,
    proposed: (egui::Key, i32, String),
    conflict_label: Option<String>,
}

struct DankOverlayApp {
    app: AppHandle,
    interactive: bool,
    active_tab: OverlayTab,
    last_insert_down: bool,
    last_rect: Option<(f32, f32, f32, f32)>,
    last_rect_check: Instant,
    layered_init: bool,
    overlay_hwnd: isize,
    last_passthrough: bool,
    hud_rect: Option<egui::Rect>,
    offsets_issues_only: bool,
    offsets_filter: String,
    keybinds: HashMap<String, (egui::Key, i32, String)>,
    key_was_down: HashMap<i32, bool>,
    menu_toggle_key: (egui::Key, i32, String),
    pending_bind: Option<PendingHudBind>,
    last_dodge_preset: i64,
}

impl DankOverlayApp {
    fn new(app: AppHandle) -> Self {
        let (keybinds, menu_toggle_key) = load_hud_keybinds();
        Self {
            app,
            interactive: false,
            active_tab: OverlayTab::Combat,
            last_insert_down: false,
            last_rect: None,
            last_rect_check: Instant::now(),
            layered_init: false,
            overlay_hwnd: 0,
            last_passthrough: true,
            hud_rect: None,
            offsets_issues_only: false,
            offsets_filter: String::new(),
            keybinds,
            key_was_down: HashMap::new(),
            menu_toggle_key,
            pending_bind: None,
            last_dodge_preset: 5,
        }
    }

    fn set_feature(&self, key: &str, val: serde_json::Value) {
        {
            let state = self.app.state::<AppState>();
            let mut s = state.inner.lock().unwrap();
            s.last_sent_features.insert(key.to_string(), val.clone());
            if key.starts_with("_ui_") {
                crate::apply_proxy_plugin_kv(&mut s, key, &val);
            } else if s.dll_connected {
                if let Some(bridge) = &s.bridge {
                    let _ = bridge.send_feature_value(key, &val);
                }
            }
        }
        let _ = self.app.emit(
            "overlay-feature-changed",
            serde_json::json!({ "key": key, "value": val }),
        );
    }

    fn get_bool(&self, key: &str) -> bool {
        self.get_bool_default(key, false)
    }

    fn get_bool_default(&self, key: &str, default: bool) -> bool {
        let state = self.app.state::<AppState>();
        let s = state.inner.lock().unwrap();
        s.last_sent_features
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(default)
    }

    fn get_string(&self, key: &str, default: &str) -> String {
        let state = self.app.state::<AppState>();
        let s = state.inner.lock().unwrap();
        match s.last_sent_features.get(key) {
            Some(serde_json::Value::String(st)) => st.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => default.to_string(),
        }
    }

    fn get_i64(&self, key: &str, default: i64) -> i64 {
        let state = self.app.state::<AppState>();
        let s = state.inner.lock().unwrap();
        s.last_sent_features
            .get(key)
            .and_then(|v| v.as_i64())
            .unwrap_or(default)
    }

    fn get_f32(&self, key: &str, default: f32) -> f32 {
        let state = self.app.state::<AppState>();
        let s = state.inner.lock().unwrap();
        s.last_sent_features
            .get(key)
            .and_then(|v| v.as_f64())
            .map(|v| v as f32)
            .unwrap_or(default)
    }

    fn checkbox(&mut self, ui: &mut egui::Ui, label: &str, key: &str) {
        self.checkbox_default(ui, label, key, false);
    }

    fn checkbox_default(&mut self, ui: &mut egui::Ui, label: &str, key: &str, default: bool) {
        let mut on = self.get_bool_default(key, default);
        let resp = ui.horizontal(|ui| {
            let cb = ui.checkbox(&mut on, label);
            if cb.changed() {
                self.set_feature(key, serde_json::json!(on));
            }
            if let Some((_, _, name)) = self.keybinds.get(key) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(95, 212, 255),
                        format!("[{}]", name),
                    );
                });
            } else if cb.hovered() && self.pending_bind.is_none() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(138, 148, 166),
                        "[press key]",
                    );
                });
            }
            cb
        });
        if resp.inner.hovered() && self.pending_bind.is_none() && !ui.ctx().wants_keyboard_input() {
            let clear = ui.input(|i| i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete));
            if clear {
                if self.keybinds.remove(key).is_some() {
                    save_hud_keybinds(&self.keybinds, &self.menu_toggle_key);
                }
            } else if let Some((ek, vk, kname)) = detect_pressed_bind_key(ui.ctx()) {
                let conflict = self
                    .keybinds
                    .iter()
                    .find(|(k, (_, other_vk, _))| *other_vk == vk && k.as_str() != key)
                    .map(|(k, _)| k.clone());
                self.pending_bind = Some(PendingHudBind {
                    key: key.to_string(),
                    label: label.to_string(),
                    is_menu_toggle: false,
                    proposed: (ek, vk, kname),
                    conflict_label: conflict,
                });
            }
        }
    }

    fn slider_f32(
        &self,
        ui: &mut egui::Ui,
        label: &str,
        key: &str,
        range: std::ops::RangeInclusive<f32>,
        default: f32,
    ) {
        let mut val = self.get_f32(key, default);
        if ui.add(egui::Slider::new(&mut val, range).text(label)).changed() {
            self.set_feature(key, serde_json::json!(val));
        }
    }

    fn slider_i64(
        &self,
        ui: &mut egui::Ui,
        label: &str,
        key: &str,
        range: std::ops::RangeInclusive<i64>,
        default: i64,
    ) {
        let mut val = self.get_i64(key, default);
        if ui.add(egui::Slider::new(&mut val, range).text(label)).changed() {
            self.set_feature(key, serde_json::json!(val));
        }
    }

    fn select_i64(&self, ui: &mut egui::Ui, label: &str, key: &str, options: &[&str], default: i64) {
        let cur = {
            let state = self.app.state::<AppState>();
            let s = state.inner.lock().unwrap();
            s.last_sent_features
                .get(key)
                .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|st| st.parse::<i64>().ok())))
                .unwrap_or(default)
        };
        let idx = (cur as usize).min(options.len().saturating_sub(1));
        let mut selected = idx;
        egui::ComboBox::from_label(label)
            .selected_text(options.get(idx).copied().unwrap_or(""))
            .show_ui(ui, |ui| {
                for (i, opt) in options.iter().enumerate() {
                    ui.selectable_value(&mut selected, i, *opt);
                }
            });
        if selected != idx {
            self.set_feature(key, serde_json::json!(selected as i64));
        }
    }

    fn text_edit(&self, ui: &mut egui::Ui, label: &str, key: &str, default: &str) {
        let mut val = self.get_string(key, default);
        ui.horizontal(|ui| {
            ui.label(label);
            if ui.add(egui::TextEdit::singleline(&mut val).desired_width(130.0)).changed() {
                self.set_feature(key, serde_json::json!(val));
            }
        });
    }

    fn button_action(&self, ui: &mut egui::Ui, label: &str, key: &str) {
        if ui.button(label).clicked() {
            self.set_feature(key, serde_json::json!(true));
        }
    }
}

impl eframe::App for DankOverlayApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 0. Ensure Win32 WS_EX_LAYERED + LWA_COLORKEY(0x000000) so WGL/DWM never blacks out fullscreen/borderless games
        #[cfg(windows)]
        if !self.layered_init {
            let title: Vec<u16> = "DankRealm Overlay\0".encode_utf16().collect();
            let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
            if hwnd != 0 {
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(
                        hwnd,
                        GWL_EXSTYLE,
                        ex | (WS_EX_LAYERED as isize) | (WS_EX_NOACTIVATE as isize),
                    );
                    SetLayeredWindowAttributes(hwnd, 0x00000000, 0, LWA_COLORKEY);
                }
                self.overlay_hwnd = hwnd;
                self.layered_init = true;
            }
        }

        // 1. Snapshot state from AppState (DebugSnapshot is Arc-wrapped — zero-alloc clone)
        let (game_pid, dll_connected, cam, aim, threats, proxy_player, unresolved, dbg_snap, reload_kb) = {
            let state = self.app.state::<AppState>();
            let mut s = state.inner.lock().unwrap();
            let rk = s.keybinds_dirty;
            if rk {
                s.keybinds_dirty = false;
            }
            (
                s.game_pid,
                s.dll_connected,
                s.latest_camera.clone(),
                s.latest_aim.clone(),
                s.latest_threats.clone(),
                s.proxy_player.clone(),
                s.unresolved_classes.clone(),
                s.latest_debug.clone(),
                rk,
            )
        };
        if reload_kb {
            let (kb, menu) = load_hud_keybinds();
            self.keybinds = kb;
            self.menu_toggle_key = menu;
        }

        // 2. Foreground check: auto-close HUD on Alt-Tab and hide overlay when game isn't active
        #[cfg(windows)]
        let is_fg = game_pid
            .map(|pid| is_game_or_overlay_foreground(pid, self.overlay_hwnd))
            .unwrap_or(false);
        #[cfg(not(windows))]
        let is_fg = true;

        // 3. Hotkey: menu_toggle_key toggles interactive HUD + poll bound feature hotkeys while game/overlay has focus
        #[cfg(windows)]
        {
            let toggle_vk = self.menu_toggle_key.1;
            let down = unsafe { (GetAsyncKeyState(toggle_vk) as u16 & 0x8000) != 0 };
            if is_fg && down && !self.last_insert_down {
                self.interactive = !self.interactive;
            }
            self.last_insert_down = down;

            if is_fg && !ctx.wants_keyboard_input() && !self.keybinds.is_empty() {
                let mut to_toggle = Vec::new();
                for (feat, (_, vk, _)) in &self.keybinds {
                    let kdown = unsafe { (GetAsyncKeyState(*vk) as u16 & 0x8000) != 0 };
                    let prev = self.key_was_down.get(vk).copied().unwrap_or(false);
                    self.key_was_down.insert(*vk, kdown);
                    if kdown && !prev {
                        to_toggle.push(feat.clone());
                    }
                }
                for feat in to_toggle {
                    let cur = self.get_bool(&feat);
                    self.set_feature(&feat, serde_json::json!(!cur));
                }
            }
        }

        // 4. Smart click-through: even when HUD is open, only capture mouse inside hud_rect
        #[cfg(windows)]
        {
            let mut want_passthrough = !self.interactive;
            if self.interactive && is_fg {
                if let (Some(rect), Some((lx, ly, _, _))) = (self.hud_rect, self.last_rect) {
                    let mut pt = POINT { x: 0, y: 0 };
                    if unsafe { GetCursorPos(&mut pt) } != 0 {
                        let ppp = ctx.pixels_per_point().max(0.5);
                        let cursor = egui::pos2(pt.x as f32 / ppp - lx, pt.y as f32 / ppp - ly);
                        if rect.expand(6.0).contains(cursor) || ctx.dragged_id().is_some() {
                            want_passthrough = false;
                        } else {
                            want_passthrough = true;
                        }
                    }
                } else {
                    want_passthrough = false;
                }
            }
            if want_passthrough != self.last_passthrough {
                self.last_passthrough = want_passthrough;
                ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(want_passthrough));
            }
        }

        // 5. Track RotMG Exalt window client rect (~10 Hz), converted to logical points for DPI
        #[cfg(windows)]
        if self.last_rect_check.elapsed() >= Duration::from_millis(100) {
            self.last_rect_check = Instant::now();
            if let Some(pid) = game_pid {
                if let Some((x, y, w, h)) = find_process_client_rect(pid) {
                    let ppp = ctx.pixels_per_point().max(0.5);
                    let lx = x / ppp;
                    let ly = y / ppp;
                    // Subtract 1pt so DWM never promotes the overlay to an opaque fullscreen swapchain
                    let lw = (w / ppp - 1.0).max(1.0);
                    let lh = (h / ppp - 1.0).max(1.0);
                    if self.last_rect != Some((lx, ly, lw, lh)) {
                        self.last_rect = Some((lx, ly, lw, lh));
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(lx, ly)));
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(lw, lh)));
                    }
                }
            }
        }

        if !is_fg || game_pid.is_none() || !dll_connected {
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }

        let has_w2s = aim.as_ref().is_some_and(|a| a.armed)
            || threats.as_ref().is_some_and(|t| !t.threats.is_empty())
            || cam.as_ref().is_some_and(|c| c.walk_active);
        let repaint_ms = if self.interactive {
            16
        } else if has_w2s {
            33
        } else {
            100
        };
        ctx.request_repaint_after(Duration::from_millis(repaint_ms));

        // 4. Foreground painter: FPS badge + W2S KillAura reticle + Threat alert
        let fg = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("dank_fg_overlay"),
        ));

        let ppp = ctx.pixels_per_point().max(0.5);
        if let Some(ref c) = cam {
            let (center_x, text_y) = if c.pw > 16.0 && c.ph > 16.0 && c.sh > 0.0 {
                (c.px / ppp, ((c.py - c.ph * 0.5).max(0.0)) / ppp + 6.0)
            } else {
                (ctx.screen_rect().width() * 0.5, 6.0)
            };
            let fps_text = format!("{:.0} FPS", c.fps);
            fg.text(
                egui::pos2(center_x + 1.0, text_y + 1.0),
                egui::Align2::CENTER_TOP,
                &fps_text,
                egui::FontId::monospace(13.0),
                egui::Color32::from_rgba_unmultiplied(2, 2, 2, 200),
            );
            fg.text(
                egui::pos2(center_x, text_y),
                egui::Align2::CENTER_TOP,
                &fps_text,
                egui::FontId::monospace(13.0),
                egui::Color32::from_rgb(140, 255, 58),
            );

            if let Some(ref a) = aim {
                if a.armed {
                    if let Some(tpos) = world_to_screen(c, ppp, a.tx, a.ty) {
                        fg.circle_stroke(
                            tpos,
                            10.0,
                            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 80, 80)),
                        );
                    }
                    if a.origin_valid {
                        if let Some(opos) = world_to_screen(c, ppp, a.ox, a.oy) {
                            fg.circle_filled(opos, 4.0, egui::Color32::from_rgb(80, 255, 140));
                        }
                    }
                }
            }

            if c.walk_active || c.bag_active {
                if let Some(wpos) = world_to_screen(c, ppp, c.walk_x, c.walk_y) {
                    let col = if c.bag_active {
                        egui::Color32::from_rgb(255, 210, 80)
                    } else {
                        egui::Color32::from_rgb(100, 200, 255)
                    };
                    fg.circle_stroke(wpos, 8.0, egui::Stroke::new(2.0_f32, col));
                }
            }

            if let Some(ref t) = threats {
                let min_t = t
                    .threats
                    .iter()
                    .map(|x| x.t_hit_ms)
                    .fold(f32::INFINITY, f32::min);
                if min_t < 350.0 {
                    fg.text(
                        egui::pos2(center_x, text_y + 18.0),
                        egui::Align2::CENTER_TOP,
                        format!("THREAT {:.0}ms ({})", min_t, t.threats.len()),
                        egui::FontId::monospace(12.0),
                        egui::Color32::from_rgb(255, 90, 90),
                    );
                }
            }
        }

        // 5. Interactive 6-tab egui HUD
        if self.interactive {
            let win_resp = egui::Window::new("DankRealm")
                .default_pos([12.0, 40.0])
                .default_width(430.0)
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (tab, label) in [
                            (OverlayTab::Combat, "Combat"),
                            (OverlayTab::Defense, "Defense"),
                            (OverlayTab::Utility, "Utility"),
                            (OverlayTab::Movement, "Movement"),
                            (OverlayTab::Visual, "Visual"),
                            (OverlayTab::Network, "Network"),
                            (OverlayTab::Test, "Test"),
                        ] {
                            ui.selectable_value(&mut self.active_tab, tab, label);
                        }
                    });
                    ui.separator();

                    match self.active_tab {
                        OverlayTab::Combat => {
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.collapsing("Auto Aim", |ui| {
                                    self.checkbox(ui, "Enable Auto Aim", "autoAimEnabled");
                                    self.select_i64(ui, "Aim mode", "autoAimMode", &["Closest to player", "Highest HP", "Closest to mouse"], 0);
                                    self.checkbox(ui, "Prioritize bosses", "autoAimPrioritizeBosses");
                                    self.checkbox_default(ui, "Ignore walls / no-HP-bar", "autoAimIgnoreWalls", true);
                                    self.checkbox_default(ui, "Ignore walls / breakables", "autoAimIgnoreScenery", true);
                                    self.checkbox(ui, "Aim at invulnerable", "autoAimShootInvulnerable");
                                    self.checkbox_default(ui, "Shoot while stealthed", "autoAimShootWhileStealthed", true);
                                    self.checkbox(ui, "Projectile noclip", "projectileNoclipEnabled");
                                    self.checkbox_default(ui, "Mouse bounding", "autoAimMouseBoundingEnabled", true);
                                    self.slider_f32(ui, "Mouse bounding range", "autoAimMouseBoundingRange", 0.5..=25.0, 6.0);
                                    self.slider_f32(ui, "Extra lead range", "autoAimRangeLeadBias", 0.0..=5.0, 1.0);
                                });

                                ui.collapsing("Auto Dodge", |ui| {
                                    let dodge = self.get_i64("autoDodgeMode", 0);
                                    if dodge != 0 {
                                        self.last_dodge_preset = dodge;
                                    }
                                    let mut dodge_on = dodge != 0;
                                    if ui.checkbox(&mut dodge_on, "Enable Auto Dodge").changed() {
                                        let target = if dodge_on { self.last_dodge_preset } else { 0 };
                                        self.set_feature("autoDodgeMode", serde_json::json!(target));
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        for (m, name) in [
                                            (0, "Off"),
                                            (1, "RE-Plus"),
                                            (2, "Grid"),
                                            (3, "Quadtree"),
                                            (4, "zDodge"),
                                            (5, "RE++"),
                                            (6, "PJDodge"),
                                            (7, "Unified"),
                                        ] {
                                            if ui.selectable_label(dodge == m, name).clicked() {
                                                self.set_feature("autoDodgeMode", serde_json::json!(m));
                                            }
                                        }
                                    });
                                    self.checkbox_default(ui, "Cap FPS to 60 while dodging", "_ui_capFps60", true);
                                    self.slider_f32(ui, "Dodge hitbox scale", "dodgeHitScale", 0.5..=2.0, 1.0);

                                    match dodge {
                                        1 => {
                                            ui.separator();
                                            ui.label("RE-Plus Settings:");
                                            self.slider_f32(ui, "Hit scale", "xdodgeHitScale", 0.5..=2.0, 1.0);
                                            self.slider_i64(ui, "Rebuild every N frames", "xdodgeRebuildN", 1..=10, 3);
                                            self.slider_i64(ui, "Plan step (ms)", "xdodgePlanStepMs", 10..=200, 50);
                                            self.slider_f32(ui, "Danger sensitivity", "xdodgeDangerPenalty", 0.0..=5.0, 2.0);
                                            self.slider_f32(ui, "Stay-in-place cost", "xdodgeStayPenalty", 0.0..=2.0, 0.5);
                                            self.select_i64(ui, "Extended look-ahead", "xdodgeFutureSample", &["On", "Off"], 1);
                                            self.slider_i64(ui, "Future horizon (ms)", "xdodgeFutureHorizon", 500..=5000, 2500);
                                            self.slider_i64(ui, "Future stride (ms)", "xdodgeFutureStride", 8..=200, 50);
                                            self.checkbox_default(ui, "Draw path overlay", "xdodgeDrawPath", true);
                                            self.checkbox_default(ui, "WASD override", "xdodgeWasdYield", true);
                                            self.checkbox(ui, "Follow lock", "xdodgeLockFollow");
                                            self.checkbox_default(ui, "Avoid enemies", "xdodgeAvoidEnemies", true);
                                            self.checkbox_default(ui, "Smart goal", "xdodgeSmartGoal", true);
                                            self.checkbox_default(ui, "LoS goal", "xdodgeLosGoal", true);
                                            self.checkbox_default(ui, "Sticky goal", "xdodgeGoalSticky", true);
                                            self.checkbox(ui, "Speed matching", "xdodgeSpeedMatch");
                                            self.slider_f32(ui, "BFS bias", "xdodgeBfsBias", 0.0..=2.0, 0.5);
                                            self.slider_f32(ui, "Perp bias", "xdodgePerpBias", 0.0..=2.0, 0.3);
                                            self.slider_f32(ui, "Lateral preference", "xdodgeLateralPref", 0.0..=2.0, 0.5);
                                            self.slider_f32(ui, "Wall avoidance", "xdodgeWallAvoid", 0.0..=2.0, 0.5);
                                            self.checkbox_default(ui, "CCD", "xdodgeCcd", true);
                                            self.slider_f32(ui, "CCD pad", "xdodgeCcdPad", 0.0..=1.0, 0.1);
                                            self.checkbox_default(ui, "A* pathfinder", "xdodgeAstar", true);
                                            self.checkbox_default(ui, "Walk cache", "xdodgeWalkCache", true);
                                            self.select_i64(ui, "Auto-lock", "xdodgeAutoLock", &["Off", "Closest", "Aim target"], 0);
                                            self.checkbox_default(ui, "Proj catalog", "xdodgeCatalog", true);
                                            self.checkbox_default(ui, "Candidate weighting", "xdodgeWeighting", true);
                                            self.checkbox_default(ui, "Arbiter", "xdodgeArbiter", true);
                                        }
                                        2 | 3 => {
                                            ui.separator();
                                            ui.label("RE-Sim Settings:");
                                            self.slider_i64(ui, "Horizon (ticks)", "rolloutHorizonTicks", 10..=120, 60);
                                            self.slider_i64(ui, "Sample step (ms)", "rolloutSampleStepMs", 10..=200, 50);
                                            self.slider_i64(ui, "Headings", "rolloutHeadings", 4..=32, 16);
                                            self.slider_f32(ui, "Hit scale", "rolloutHitScale", 0.5..=2.0, 1.0);
                                            self.slider_f32(ui, "Intent weight", "rolloutIntentWeight", 0.0..=5.0, 1.0);
                                            self.slider_i64(ui, "Rebuild every N", "rolloutRebuildN", 1..=10, 3);
                                            self.checkbox_default(ui, "Draw path", "rolloutDrawPath", true);
                                            self.checkbox_default(ui, "WASD override", "rolloutWasdYield", true);
                                            self.checkbox_default(ui, "Avoid enemies", "rolloutAvoidEnemies", true);
                                        }
                                        4 => {
                                            ui.separator();
                                            ui.label("zDodge Settings:");
                                            self.slider_i64(ui, "React window (ms)", "zdodgeReactWindowMs", 100..=2500, 1200);
                                            self.slider_f32(ui, "Max distance (tiles)", "zdodgeMaxMoveTiles", 0.2..=4.0, 0.55);
                                            self.slider_f32(ui, "Player radius", "zdodgePlayerRadius", 0.0..=1.0, 0.05);
                                            self.slider_f32(ui, "Proj hit scale", "zdodgeProjectileHitScale", 0.0..=3.0, 0.9);
                                            self.slider_i64(ui, "Sample step (ms)", "zdodgeSampleStepMs", 20..=500, 100);
                                            self.slider_f32(ui, "Perp weight", "zdodgePerpWeight", 0.0..=10.0, 6.0);
                                            self.slider_f32(ui, "Intent weight", "zdodgeIntentWeight", 0.0..=10.0, 2.5);
                                            self.slider_f32(ui, "Backpedal penalty", "zdodgeBackpedalPenalty", 0.0..=10.0, 3.0);
                                            self.slider_f32(ui, "Enemy no-go", "zdodgeEnemyAvoidanceRadius", 0.0..=3.0, 2.0);
                                            self.slider_f32(ui, "Clearance", "zdodgeClearanceTiles", 0.0..=5.0, 1.0);
                                            self.slider_f32(ui, "Clearance weight", "zdodgeClearanceWeight", 0.0..=5.0, 1.0);
                                            self.slider_i64(ui, "Dmg threshold %", "zdodgeDamageThresholdPct", 0..=100, 5);
                                            self.checkbox_default(ui, "Debug overlay", "zdodgeDebugOverlay", true);
                                        }
                                        5 => {
                                            ui.separator();
                                            ui.label("RE++ Settings:");
                                            self.slider_i64(ui, "React window (ms)", "reppReactWindowMs", 100..=2500, 650);
                                            self.slider_f32(ui, "Max distance (tiles)", "reppMaxMoveTiles", 0.2..=4.0, 1.0);
                                            self.slider_f32(ui, "Danger weight", "reppDangerWeight", 0.0..=5.0, 2.0);
                                            self.slider_f32(ui, "Hit scale", "reppHitScale", 0.5..=2.0, 1.0);
                                            self.select_i64(ui, "Mode", "reppMode", &["Assist", "Autopilot"], 0);
                                            self.checkbox_default(ui, "Avoid hazards", "reppAvoidHazards", true);
                                            self.checkbox(ui, "Follow lantern", "reppFollowLantern");
                                            self.slider_i64(ui, "Stand-on type (0=off)", "reppStandOnType", 0..=65535, 0);
                                            self.checkbox_default(ui, "Debug overlay", "reppDebugOverlay", true);
                                        }
                                        6 => {
                                            ui.separator();
                                            ui.label("PJDodge Settings:");
                                            self.slider_i64(ui, "Horizon (ms)", "pjdodgeHorizonMs", 300..=1200, 600);
                                            self.slider_i64(ui, "Command lead (ms)", "pjdodgeLeadMs", 0..=150, 40);
                                            self.slider_f32(ui, "Hit scale", "pjdodgeHitScale", 0.5..=1.5, 1.0);
                                            self.slider_f32(ui, "Speed scale", "pjdodgeSpeedScale", 0.5..=2.0, 1.0);
                                            self.checkbox(ui, "Safe walk", "pjdodgeSafeWalk");
                                            self.checkbox(ui, "Lock follow", "pjdodgeLockFollow");
                                            self.checkbox_default(ui, "Debug overlay", "pjdodgeDebugOverlay", true);
                                        }
                                        7 => {
                                            ui.separator();
                                            ui.label("Unified (UDodge) Settings:");
                                            self.slider_f32(ui, "Lane length (tiles)", "udodgeLaneTiles", 2.0..=16.0, 12.0);
                                            self.slider_f32(ui, "React margin (tiles)", "udodgeReactMargin", 0.05..=2.0, 0.6);
                                            self.slider_f32(ui, "Hit scale", "udodgeHitScale", 0.5..=1.5, 1.0);
                                            self.slider_f32(ui, "Step (tiles, 0=auto)", "udodgeStepTiles", 0.0..=3.0, 0.0);
                                            self.slider_f32(ui, "Orbit range (0=auto)", "udodgeOrbitRange", 0.0..=16.0, 0.0);
                                            self.checkbox(ui, "Safe walk", "udodgeSafeWalk");
                                            self.checkbox(ui, "Lock follow", "udodgeLockFollow");
                                            self.checkbox(ui, "Follow lantern", "udodgeFollowLantern");
                                            self.checkbox_default(ui, "Field escape", "udodgeFieldEscape", true);
                                            self.checkbox_default(ui, "Fallback sidestep", "udodgeFallbackSidestep", true);
                                            self.checkbox(ui, "Autopilot", "udodgeAutopilot");
                                            self.checkbox_default(ui, "AoE packet dodge", "udodgeAoePacket", true);
                                            self.checkbox_default(ui, "Packet shot dodge", "udodgePacketShot", true);
                                            self.slider_f32(ui, "Enemy standoff", "udodgeEnemyStandoff", 0.0..=5.0, 1.0);
                                            self.checkbox_default(ui, "Draw path", "udodgeDrawPath", true);
                                            self.checkbox_default(ui, "Debug overlay", "udodgeDebugOverlay", true);
                                        }
                                        _ => {}
                                    }
                                });

                                ui.collapsing("Auto Fire", |ui| {
                                    self.checkbox(ui, "Enable Auto Fire", "autoFireEnabled");
                                });

                                ui.collapsing("Killaura", |ui| {
                                    self.checkbox(ui, "Enable Killaura", "killauraEnabled");
                                    self.select_i64(ui, "Aim mode", "killauraMode", &["At target", "At mouse"], 0);
                                    self.slider_f32(ui, "Range cap (tiles, 0=auto)", "killauraRangeTiles", 0.0..=30.0, 0.0);
                                    self.slider_f32(ui, "Standoff (tiles)", "killauraStandoffTiles", 0.0..=3.0, 0.35);
                                    self.checkbox(ui, "Shot-origin rewrite (exp)", "_ui_rewriteOutbound");
                                    self.checkbox_default(ui, "Spoof playerPosition", "_ui_spoofPlayerPosition", true);
                                });

                                ui.collapsing("Auto Ability", |ui| {
                                    self.checkbox(ui, "Enable Auto Ability", "autoAbilityEnabled");
                                    self.slider_i64(ui, "Minimum MP Left (%)", "autoAbilityMpPct", 0..=100, 25);
                                    self.slider_i64(ui, "Minimum Enemy HP (%)", "_ui_minEnemyHpPct", 0..=100, 0);
                                    self.slider_i64(ui, "Minimum Autoheal HP (%)", "_ui_minAutohealHpPct", 10..=100, 80);
                                    self.checkbox_default(ui, "Heal nearby allies (Priest)", "_ui_healAllies", true);
                                    self.slider_i64(ui, "Minimum Enemy Group Size", "_ui_minEnemyGroupSize", 0..=20, 0);
                                    self.select_i64(ui, "Target priority", "_ui_abilityTargetMode", &["Target Weakest", "Target Strongest", "Target Closest"], 2);
                                    self.slider_i64(ui, "Custom Cooldown (ms)", "_ui_customAbilityCooldownMs", 0..=10000, 1000);
                                    self.checkbox(ui, "Wizard spell-bomb mode", "autoAbilityWizardMode");
                                    self.checkbox(ui, "Offset Penetrating Blast", "_ui_offsetPenetratingBlast");
                                    self.checkbox(ui, "Mystic Orb Target Self", "_ui_mysticOrbTargetSelf");
                                    self.checkbox(ui, "Auto drink MP after Quiet", "_ui_autoDrinkMpAfterQuiet");
                                    self.checkbox(ui, "Show Activation Notifs", "_ui_showAutoAbilityNotifs");
                                    self.checkbox_default(ui, "Only with enemy in range", "_ui_selfNeedsTarget", true);
                                    self.checkbox_default(ui, "Pause in safe zones", "_ui_safeZonePause", true);
                                    self.checkbox_default(ui, "Skip walls / breakables", "_ui_skipScenery", true);
                                });
                            });
                        }
                        OverlayTab::Defense => {
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.collapsing("Auto Nexus", |ui| {
                                    self.checkbox_default(ui, "Enable Auto Nexus", "autoNexusEnabled", true);
                                    self.slider_i64(ui, "HP threshold (%)", "_ui_forceAutoNexusHealth", 5..=90, 30);
                                    self.checkbox_default(ui, "Burst guard", "_ui_burstGuard", true);
                                    self.checkbox_default(ui, "Predictive (projectile)", "autoNexusProjPredict", true);
                                    self.checkbox(ui, "Predictive (tile damage)", "autoNexusTilePredict");
                                    self.slider_i64(ui, "Prediction horizon (ms)", "autoNexusPredictedTimeMs", 100..=400, 250);
                                    self.checkbox(ui, "Debug draw", "autoNexusDebugDraw");
                                });

                                ui.collapsing("Auto Eat", |ui| {
                                    self.checkbox(ui, "Enable Auto Eat", "_ui_autoEatEnabled");
                                    self.checkbox_default(ui, "Auto drink HP potions", "_ui_autoEatHpEnabled", true);
                                    self.slider_i64(ui, "HP threshold (%)", "_ui_autoEatHpPct", 5..=95, 40);
                                    self.checkbox(ui, "Auto drink MP potions", "_ui_autoEatMpEnabled");
                                    self.slider_i64(ui, "MP threshold (%)", "_ui_autoEatMpPct", 5..=95, 25);
                                    self.slider_i64(ui, "Drink cooldown (ms)", "_ui_autoEatCooldownMs", 150..=3000, 400);
                                    self.checkbox_default(ui, "Use from inventory & backpack", "_ui_autoEatFromInventory", true);
                                    self.checkbox_default(ui, "Use from all 3 quickslots", "_ui_autoEatFromQuickSlots", true);
                                    self.checkbox_default(ui, "Pause in safe zones", "_ui_autoEatSafeZonePause", true);
                                });

                                ui.collapsing("Anti-Debuffs", |ui| {
                                    ui.label("Client Side (No DC):");
                                    self.checkbox_default(ui, "Ignore Blindness", "_ui_ignoreBlind", true);
                                    self.checkbox_default(ui, "Ignore Hallucination", "_ui_ignoreHallucinating", true);
                                    self.checkbox_default(ui, "Ignore Drunk", "_ui_ignoreDrunk", true);
                                    self.checkbox_default(ui, "Ignore Confused", "_ui_ignoreConfused", true);
                                    self.checkbox_default(ui, "Ignore Unstable", "_ui_ignoreUnstable", true);
                                    self.checkbox_default(ui, "Ignore Darkness", "_ui_ignoreDarkness", true);
                                    ui.separator();
                                    ui.label("Server Side (DC possible):");
                                    self.checkbox(ui, "Ignore Quiet", "_ui_ignoreQuiet");
                                    self.checkbox(ui, "Ignore Weak", "_ui_ignoreWeak");
                                    self.checkbox(ui, "Ignore Slowed", "_ui_ignoreSlowed");
                                    self.checkbox(ui, "Ignore Sick", "_ui_ignoreSick");
                                    self.checkbox(ui, "Ignore Dazed", "_ui_ignoreDazed");
                                    self.checkbox(ui, "Ignore Stunned", "_ui_ignoreStunned");
                                    self.checkbox(ui, "Ignore Curse", "_ui_ignoreCurse");
                                    self.checkbox(ui, "Ignore Paralyzed", "_ui_ignoreParalyzed");
                                    self.checkbox(ui, "Ignore Bleeding", "_ui_ignoreBleeding");
                                    self.checkbox(ui, "Ignore Armor Break", "_ui_ignoreArmorBreak");
                                    self.checkbox(ui, "Ignore Pet Stasis", "_ui_ignorePetStasis");
                                    self.checkbox(ui, "Ignore Petrified", "_ui_ignorePetrified");
                                    self.checkbox(ui, "Ignore Silence", "_ui_ignoreSilence");
                                    self.checkbox(ui, "Ignore Exposed", "_ui_ignoreExposed");
                                });
                            });
                        }
                        OverlayTab::Utility => {
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.collapsing("Auto Loot", |ui| {
                                    self.checkbox(ui, "Enable Auto Loot (Proxy)", "_ui_autoLootEnabled");
                                    self.checkbox_default(ui, "Walk to loot bags (DLL)", "bagLooterEnabled", true);
                                    self.slider_f32(ui, "Max walk distance (tiles)", "bagLooterMaxDist", 2.0..=30.0, 12.0);
                                    ui.separator();
                                    ui.label("Minimum Item Tiers:");
                                    self.slider_i64(ui, "Min Weapon Tier", "_ui_minWeaponTier", 0..=14, 14);
                                    self.slider_i64(ui, "Min Ability Tier", "_ui_minAbilityTier", 0..=7, 7);
                                    self.slider_i64(ui, "Min Armor Tier", "_ui_minArmorTier", 0..=15, 14);
                                    self.slider_i64(ui, "Min Ring Tier", "_ui_minRingTier", 0..=7, 7);
                                    ui.separator();
                                    ui.label("Loot Filters & Options:");
                                    self.checkbox(ui, "Show Quests", "_ui_showQuests");
                                    self.checkbox(ui, "Big Loot Bags", "_ui_bigLootBags");
                                    self.slider_i64(ui, "Bag scale (%)", "_ui_bagScale", 100..=300, 175);
                                    self.select_i64(ui, "Scale bag types", "_ui_bagScaleFilter", &["All Bags", "Soulbound+", "Rare", "White & Red Only"], 0);
                                    self.checkbox(ui, "Disable when AFK", "_ui_disableWhenAfk");
                                    self.checkbox(ui, "Public Delay", "_ui_publicDelay");
                                    self.checkbox_default(ui, "Loot HP Pots", "_ui_lootHpPots", true);
                                    self.checkbox(ui, "Loot MP Pots", "_ui_lootMpPots");
                                    self.checkbox(ui, "Overfill HP Pots", "_ui_overfillHpPots");
                                    self.checkbox(ui, "Overfill MP Pots", "_ui_overfillMpPots");
                                    self.checkbox(ui, "Loot Marks", "_ui_lootMarks");
                                    self.checkbox_default(ui, "Loot UTs", "_ui_lootUts", true);
                                    self.checkbox_default(ui, "Loot Stat Potions", "_ui_lootStatPots", true);
                                    self.checkbox(ui, "Loot Eggs", "_ui_lootEggs");
                                    self.checkbox_default(ui, "Stack Consumables into Quick Slots", "_ui_stackConsumables", true);
                                });

                                ui.collapsing("Chat Filter", |ui| {
                                    self.checkbox(ui, "Enable Chat Filter", "_ui_chatFilterEnabled");
                                    self.checkbox_default(ui, "Block ads", "_ui_blockAds", true);
                                    self.checkbox(ui, "Block Oryx says", "_ui_blockOryx");
                                    self.checkbox(ui, "Block server msgs", "_ui_blockServerMsg");
                                });

                                ui.collapsing("Damage Sniffer", |ui| {
                                    self.checkbox(ui, "Enable Damage Sniffer", "_ui_damageSnifferEnabled");
                                    self.checkbox(ui, "Log hits", "_ui_logHits");
                                    self.slider_i64(ui, "DPS window (s)", "_ui_dpsWindow", 1..=60, 10);
                                });

                                ui.collapsing("Packet Logger", |ui| {
                                    self.checkbox(ui, "Enable Packet Logger", "_ui_packetLoggerEnabled");
                                    self.checkbox_default(ui, "Log server", "_ui_logServer", true);
                                    self.checkbox(ui, "Log client", "_ui_logClient");
                                });

                                ui.collapsing("Admin / Debug", |ui| {
                                    self.checkbox_default(ui, "Draw proj predictions", "xdodgeDrawProjPred", true);
                                    self.slider_i64(ui, "Tracking HUD probe (ms)", "xdodgeDebugPredLongMs", 50..=2000, 250);
                                    self.checkbox_default(ui, "Plugin floating text", "showPluginFloatingText", true);
                                    self.button_action(ui, "Unload DLL", "internalUnloadDll");
                                });
                            });
                        }
                        OverlayTab::Movement => {
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.collapsing("Collider Manipulation", |ui| {
                                    self.checkbox(ui, "Enable Collider", "colliderEnabled");
                                    self.slider_f32(ui, "Radius multiplier", "colliderMultiplier", 0.0..=1.5, 0.5);
                                });

                                ui.collapsing("Auto Follow", |ui| {
                                    self.checkbox(ui, "Enable Auto Follow", "followEntityActive");
                                    self.text_edit(ui, "Player name", "followEntityName", "");
                                });

                                ui.collapsing("Projectile Noclip", |ui| {
                                    self.checkbox(ui, "Projectile Noclip", "projectileNoclipEnabled");
                                });
                            });
                        }
                        OverlayTab::Visual => {
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.collapsing("Camera Controls", |ui| {
                                    if let Some(ref c) = cam {
                                        ui.label(format!(
                                            "Cam: ({:.2}, {:.2}) | Zoom: {:.2} | Angle: {:.0}°",
                                            c.cam_x, c.cam_y, c.zoom, c.angle_deg
                                        ));
                                        ui.label(format!(
                                            "PixelRect: ({:.0},{:.0}) {:.0}x{:.0}",
                                            c.px, c.py, c.pw, c.ph
                                        ));
                                        ui.separator();
                                    }
                                    self.checkbox(ui, "Lock zoom", "cameraZoomActive");
                                    self.slider_f32(ui, "Zoom value", "cameraZoomValue", 0.5..=28.0, 8.0);
                                    self.checkbox(ui, "Lock angle", "cameraAngleActive");
                                    self.slider_i64(ui, "Angle (degrees)", "cameraAngleValue", -180..=180, 0);
                                    self.checkbox(ui, "Force centering", "cameraCenteringActive");
                                    self.checkbox_default(ui, "Center on player", "cameraCentered", true);
                                });

                                ui.collapsing("FPS Setter", |ui| {
                                    self.slider_i64(ui, "Target FPS (-1=uncapped)", "targetFrameRate", -1..=300, -1);
                                });

                                ui.collapsing("Glow", |ui| {
                                    self.checkbox(ui, "Red Glow", "_ui_enableGlow");
                                    self.checkbox(ui, "Purple Glow", "_ui_purpleGlow");
                                });

                                ui.collapsing("Spoofing", |ui| {
                                    self.checkbox(ui, "Spoof name", "_ui_spoofName");
                                    self.text_edit(ui, "Name", "_ui_displayedName", "Streamer");
                                    self.checkbox(ui, "Spoof stars", "_ui_spoofStars");
                                    self.slider_i64(ui, "Stars", "_ui_displayedStars", 0..=90, 0);
                                    self.checkbox(ui, "Spoof guild", "_ui_spoofGuild");
                                    self.text_edit(ui, "Guild", "_ui_displayedGuild", "");
                                    ui.separator();
                                    self.checkbox(ui, "Override skin", "skinOverrideEnabled");
                                    self.text_edit(ui, "Skin ID", "skinOverrideId", "");
                                    self.checkbox(ui, "Override pet", "petSkinOverrideEnabled");
                                    self.text_edit(ui, "Pet skin ID", "petSkinOverrideId", "");
                                    self.checkbox(ui, "Override title", "titleOverrideEnabled");
                                    self.text_edit(ui, "Title ID", "titleOverrideId", "");
                                    self.checkbox(ui, "Override entrance", "entranceOverrideEnabled");
                                    self.text_edit(ui, "Entrance ID", "entranceOverrideId", "");
                                });
                            });
                        }
                        OverlayTab::Network => {
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.collapsing("Socket (Full Lag)", |ui| {
                                    self.checkbox(ui, "Enable hotkey", "socketHotkeyActive");
                                    self.text_edit(ui, "Hotkey", "socketHotkey", "V");
                                });

                                ui.collapsing("Anti-Lag", |ui| {
                                    self.checkbox(ui, "Enable Anti-Lag", "_ui_antiLagEnabled");
                                    self.checkbox(ui, "Hide other characters", "_ui_hideOtherPlayers");
                                    self.checkbox_default(ui, "Show guild characters", "_ui_showGuildPlayers", true);
                                    self.slider_i64(ui, "Ally player size (0=hide)", "_ui_allyPlayerSize", 0..=150, 100);
                                    self.slider_i64(ui, "Local player size", "_ui_localPlayerSize", 20..=150, 100);
                                    self.select_i64(ui, "Pet visibility", "_ui_petVisibility", &["Show All Pets", "Hide Ally Pets", "Hide All Pets"], 0);
                                    self.checkbox_default(ui, "Strip particles", "_ui_stripParticles", true);
                                    self.checkbox_default(ui, "Strip ally projectiles", "_ui_stripProjectileVisuals", true);
                                });
                            });
                        }
                        OverlayTab::Test => {
                            if let Some(ref d) = dbg_snap {
                                ui.colored_label(
                                    egui::Color32::from_rgb(150, 210, 255),
                                    format!("AppMgr: {}  |  WorldMgr: {}", d.app_mgr, d.world_mgr),
                                );
                                ui.colored_label(
                                    egui::Color32::from_rgb(120, 230, 255),
                                    format!("LocalPlayer: {}", d.local_player),
                                );
                                ui.label(format!(
                                    "Objects: {}  |  Tiles: {}  |  Projectiles: {}",
                                    d.entities, d.tiles, d.projectiles
                                ));
                            } else {
                                ui.label("Waiting for WorldMgr pointers…");
                            }
                            if let Some(ref p) = proxy_player {
                                ui.label(format!(
                                    "Map: {}   Pos: ({:.2}, {:.2})   HP: {}/{}   MP: {}/{}",
                                    p.map_name, p.x, p.y, p.hp, p.max_hp, p.mp, p.max_mp
                                ));
                            }
                            ui.separator();
                            let menu_bind_resp = ui.horizontal(|ui| {
                                ui.label("HUD Toggle Key (hover + press key):");
                                ui.colored_label(
                                    egui::Color32::from_rgb(95, 212, 255),
                                    format!("[{}]", self.menu_toggle_key.2),
                                );
                            });
                            if menu_bind_resp.response.hovered() && self.pending_bind.is_none() && !ui.ctx().wants_keyboard_input() {
                                if ui.input(|i| i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete)) {
                                    self.menu_toggle_key = (egui::Key::Insert, 0x2D, "Insert".to_string());
                                    save_hud_keybinds(&self.keybinds, &self.menu_toggle_key);
                                } else if let Some((ek, vk, kname)) = detect_pressed_bind_key(ui.ctx()) {
                                    self.pending_bind = Some(PendingHudBind {
                                        key: "menuToggle".to_string(),
                                        label: "HUD Toggle".to_string(),
                                        is_menu_toggle: true,
                                        proposed: (ek, vk, kname),
                                        conflict_label: None,
                                    });
                                }
                            }
                            ui.separator();
                            if let Some(ref d) = dbg_snap {
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        if d.bindings_ready {
                                            egui::Color32::from_rgb(120, 240, 140)
                                        } else {
                                            egui::Color32::from_rgb(255, 180, 90)
                                        },
                                        format!("Bindings: {}", if d.bindings_ready { "READY" } else { "WAIT" }),
                                    );
                                    ui.label(format!(
                                        "| Resolved: {}  Fallback: {}  Suspect: {}  Pending: {}  | PP: {}",
                                        d.resolved, d.fallback, d.suspect, d.pending, d.pp_witness
                                    ));
                                });
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut self.offsets_issues_only, "Issues only");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.offsets_filter)
                                            .hint_text("Filter class/field…")
                                            .desired_width(140.0),
                                    );
                                });
                                let needle = self.offsets_filter.to_ascii_lowercase();
                                let filtered: Vec<usize> = d
                                    .offsets
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, row)| {
                                        if self.offsets_issues_only && (row.state == 1 || row.state == 2) {
                                            return false;
                                        }
                                        if !needle.is_empty()
                                            && !row.class_name.to_ascii_lowercase().contains(&needle)
                                            && !row.field_name.to_ascii_lowercase().contains(&needle)
                                        {
                                            return false;
                                        }
                                        true
                                    })
                                    .map(|(i, _)| i)
                                    .collect();
                                egui::ScrollArea::vertical()
                                    .max_height(210.0)
                                    .show_rows(ui, 18.0, filtered.len(), |ui, row_range| {
                                        egui::Grid::new("offsets_grid")
                                            .striped(true)
                                            .spacing([8.0, 2.0])
                                            .show(ui, |ui| {
                                                for &idx in &filtered[row_range] {
                                                    let row = &d.offsets[idx];
                                                    let (st_str, st_col) = match row.state {
                                                        0 => ("Pending", egui::Color32::from_rgb(240, 210, 90)),
                                                        1 => ("Match", egui::Color32::from_rgb(110, 235, 130)),
                                                        2 => ("Shifted", egui::Color32::from_rgb(110, 220, 255)),
                                                        3 => ("FB:Field", egui::Color32::from_rgb(255, 110, 110)),
                                                        4 => ("FB:GaveUp", egui::Color32::from_rgb(255, 90, 90)),
                                                        _ => ("Suspect", egui::Color32::from_rgb(255, 80, 160)),
                                                    };
                                                    ui.monospace(&row.class_name);
                                                    ui.monospace(&row.field_name);
                                                    ui.monospace(format!("0x{:X}", row.fallback));
                                                    ui.monospace(format!("0x{:X}", row.value));
                                                    ui.colored_label(st_col, st_str);
                                                    ui.end_row();
                                                }
                                            });
                                    });
                            } else {
                                ui.label(if unresolved.is_empty() {
                                    "Offset Health: waiting for DLL debug snapshot…".to_string()
                                } else {
                                    format!("Offset Health: {} stale ({})", unresolved.len(), unresolved.join(", "))
                                });
                            }
                            ui.separator();
                            if let Some(ref c) = cam {
                                ui.label(format!(
                                    "W2S: cam=({:.2},{:.2}) zoom={:.2} ang={:.0}° rect=({:.0},{:.0} {:.0}x{:.0})",
                                    c.cam_x, c.cam_y, c.zoom, c.angle_deg, c.px, c.py, c.pw, c.ph
                                ));
                            }
                            if let Some(ref t) = threats {
                                ui.label(format!(
                                    "Threat Bus: {} proj, ground={}dmg",
                                    t.threats.len(),
                                    t.ground_raw_damage
                                ));
                            }
                            if let Some(ref a) = aim {
                                ui.label(format!(
                                    "Aim Bus: armed={} target={} ({:.1},{:.1})",
                                    a.armed, a.target_id, a.tx, a.ty
                                ));
                            }
                        }
                    }
                });
            if let Some(inner) = win_resp {
                self.hud_rect = Some(inner.response.rect);
            }

            // Keybind Confirmation Modal (Escape to cancel, Confirm / Unbind)
            if let Some(pb) = self.pending_bind.clone() {
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.pending_bind = None;
                } else {
                    let modal_resp = egui::Window::new("Confirm Keybind")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.label(format!("Bind \"{}\" to [{}]?", pb.label, pb.proposed.2));
                            if let Some(ref c) = pb.conflict_label {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 190, 90),
                                    format!("Replaces existing bind on \"{}\"", c),
                                );
                            }
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if ui.button("Confirm").clicked() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    if pb.is_menu_toggle {
                                        self.menu_toggle_key = pb.proposed;
                                    } else {
                                        if let Some(c) = pb.conflict_label {
                                            self.keybinds.remove(&c);
                                        }
                                        self.keybinds.insert(pb.key.clone(), pb.proposed);
                                    }
                                    save_hud_keybinds(&self.keybinds, &self.menu_toggle_key);
                                    self.pending_bind = None;
                                }
                                if !pb.is_menu_toggle && self.keybinds.contains_key(&pb.key) && ui.button("Unbind").clicked() {
                                    self.keybinds.remove(&pb.key);
                                    save_hud_keybinds(&self.keybinds, &self.menu_toggle_key);
                                    self.pending_bind = None;
                                }
                                if ui.button("Cancel (Esc)").clicked() {
                                    self.pending_bind = None;
                                }
                            });
                        });
                    if let Some(m) = modal_resp {
                        if let Some(r) = self.hud_rect {
                            self.hud_rect = Some(r.union(m.response.rect));
                        }
                    }
                }
            }
        } else {
            self.hud_rect = None;
            self.pending_bind = None;
        }
    }
}

#[cfg(windows)]
fn is_game_or_overlay_foreground(game_pid: u32, overlay_hwnd: isize) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg == 0 {
        return false;
    }
    if overlay_hwnd != 0 && fg == overlay_hwnd {
        return true;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(fg, &mut pid) };
    pid == game_pid
}

/// World-to-screen projection matching `internal/src/game/math/W2S.h` (`CamState::Get()`),
/// converted from physical game pixels to `egui` logical points via `ppp`.
pub fn world_to_screen(cam: &CameraSnapshot, ppp: f32, wx: f32, wy: f32) -> Option<egui::Pos2> {
    if cam.zoom <= 0.5 || cam.pw <= 1.0 || cam.ph <= 1.0 || cam.sh <= 1.0 {
        return None;
    }
    let dx = wx - cam.cam_x;
    let dy = wy - cam.cam_y;
    let rad = cam.angle_deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();
    let sx = cam.px + (dx * cos_a - dy * sin_a) * cam.zoom;
    let sy = cam.py + (dx * sin_a + dy * cos_a) * cam.zoom;
    Some(egui::pos2(sx / ppp, sy / ppp))
}

fn apply_dank_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    let bg_panel = egui::Color32::from_rgba_unmultiplied(16, 18, 24, 228);
    let bg_elev = egui::Color32::from_rgb(26, 30, 40);
    let line = egui::Color32::from_rgb(48, 56, 72);
    let accent = egui::Color32::from_rgb(95, 212, 255);
    let frost = egui::Color32::from_rgb(232, 236, 244);

    visuals.window_fill = bg_panel;
    visuals.panel_fill = bg_panel;
    visuals.extreme_bg_color = egui::Color32::from_rgb(10, 12, 16);
    visuals.window_stroke = egui::Stroke::new(1.0_f32, line);
    visuals.window_rounding = egui::Rounding::same(6.0_f32);
    visuals.selection.bg_fill = egui::Color32::from_rgb(28, 54, 74);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, accent);
    visuals.widgets.noninteractive.bg_fill = bg_panel;
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, frost);
    visuals.widgets.inactive.bg_fill = bg_elev;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, line);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, frost);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(34, 40, 54);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, accent);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(40, 50, 68);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, accent);
    ctx.set_visuals(visuals);
}

fn detect_pressed_bind_key(ctx: &egui::Context) -> Option<(egui::Key, i32, String)> {
    const TABLE: &[(egui::Key, i32, &str)] = &[
        (egui::Key::A, 0x41, "A"), (egui::Key::B, 0x42, "B"), (egui::Key::C, 0x43, "C"),
        (egui::Key::D, 0x44, "D"), (egui::Key::E, 0x45, "E"), (egui::Key::F, 0x46, "F"),
        (egui::Key::G, 0x47, "G"), (egui::Key::H, 0x48, "H"), (egui::Key::I, 0x49, "I"),
        (egui::Key::J, 0x4A, "J"), (egui::Key::K, 0x4B, "K"), (egui::Key::L, 0x4C, "L"),
        (egui::Key::M, 0x4D, "M"), (egui::Key::N, 0x4E, "N"), (egui::Key::O, 0x4F, "O"),
        (egui::Key::P, 0x50, "P"), (egui::Key::Q, 0x51, "Q"), (egui::Key::R, 0x52, "R"),
        (egui::Key::S, 0x53, "S"), (egui::Key::T, 0x54, "T"), (egui::Key::U, 0x55, "U"),
        (egui::Key::V, 0x56, "V"), (egui::Key::W, 0x57, "W"), (egui::Key::X, 0x58, "X"),
        (egui::Key::Y, 0x59, "Y"), (egui::Key::Z, 0x5A, "Z"),
        (egui::Key::F1, 0x70, "F1"), (egui::Key::F2, 0x71, "F2"), (egui::Key::F3, 0x72, "F3"),
        (egui::Key::F4, 0x73, "F4"), (egui::Key::F5, 0x74, "F5"), (egui::Key::F6, 0x75, "F6"),
        (egui::Key::F7, 0x76, "F7"), (egui::Key::F8, 0x77, "F8"), (egui::Key::F9, 0x78, "F9"),
        (egui::Key::F10, 0x79, "F10"), (egui::Key::F11, 0x7A, "F11"), (egui::Key::F12, 0x7B, "F12"),
        (egui::Key::Insert, 0x2D, "Insert"), (egui::Key::Home, 0x24, "Home"),
        (egui::Key::End, 0x23, "End"), (egui::Key::PageUp, 0x21, "PageUp"),
        (egui::Key::PageDown, 0x22, "PageDown"),
    ];
    ctx.input(|i| {
        for &(ek, vk, name) in TABLE {
            if i.key_pressed(ek) {
                return Some((ek, vk, name.to_string()));
            }
        }
        None
    })
}

fn key_from_name(name: &str) -> Option<(egui::Key, i32, String)> {
    const TABLE: &[(egui::Key, i32, &str)] = &[
        (egui::Key::A, 0x41, "A"), (egui::Key::B, 0x42, "B"), (egui::Key::C, 0x43, "C"),
        (egui::Key::D, 0x44, "D"), (egui::Key::E, 0x45, "E"), (egui::Key::F, 0x46, "F"),
        (egui::Key::G, 0x47, "G"), (egui::Key::H, 0x48, "H"), (egui::Key::I, 0x49, "I"),
        (egui::Key::J, 0x4A, "J"), (egui::Key::K, 0x4B, "K"), (egui::Key::L, 0x4C, "L"),
        (egui::Key::M, 0x4D, "M"), (egui::Key::N, 0x4E, "N"), (egui::Key::O, 0x4F, "O"),
        (egui::Key::P, 0x50, "P"), (egui::Key::Q, 0x51, "Q"), (egui::Key::R, 0x52, "R"),
        (egui::Key::S, 0x53, "S"), (egui::Key::T, 0x54, "T"), (egui::Key::U, 0x55, "U"),
        (egui::Key::V, 0x56, "V"), (egui::Key::W, 0x57, "W"), (egui::Key::X, 0x58, "X"),
        (egui::Key::Y, 0x59, "Y"), (egui::Key::Z, 0x5A, "Z"),
        (egui::Key::F1, 0x70, "F1"), (egui::Key::F2, 0x71, "F2"), (egui::Key::F3, 0x72, "F3"),
        (egui::Key::F4, 0x73, "F4"), (egui::Key::F5, 0x74, "F5"), (egui::Key::F6, 0x75, "F6"),
        (egui::Key::F7, 0x76, "F7"), (egui::Key::F8, 0x77, "F8"), (egui::Key::F9, 0x78, "F9"),
        (egui::Key::F10, 0x79, "F10"), (egui::Key::F11, 0x7A, "F11"), (egui::Key::F12, 0x7B, "F12"),
        (egui::Key::Insert, 0x2D, "Insert"), (egui::Key::Home, 0x24, "Home"),
        (egui::Key::End, 0x23, "End"), (egui::Key::PageUp, 0x21, "PageUp"),
        (egui::Key::PageDown, 0x22, "PageDown"),
    ];
    TABLE
        .iter()
        .find(|&&(_, _, n)| n.eq_ignore_ascii_case(name))
        .map(|&(ek, vk, n)| (ek, vk, n.to_string()))
}

fn load_hud_keybinds() -> (HashMap<String, (egui::Key, i32, String)>, (egui::Key, i32, String)) {
    let default_menu = (egui::Key::Insert, 0x2D, "Insert".to_string());
    let Some(dir) = crate::logger::dankrealm_dir() else {
        return (HashMap::new(), default_menu);
    };
    let path = dir.join("hud-keybinds.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return (HashMap::new(), default_menu);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (HashMap::new(), default_menu);
    };
    let menu = val
        .get("menuToggle")
        .and_then(|v| v.as_str())
        .and_then(key_from_name)
        .unwrap_or(default_menu);
    let mut map = HashMap::new();
    if let Some(obj) = val.get("features").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(name) = v.as_str() {
                if let Some(parsed) = key_from_name(name) {
                    map.insert(k.clone(), parsed);
                }
            }
        }
    }
    (map, menu)
}

fn save_hud_keybinds(
    keybinds: &HashMap<String, (egui::Key, i32, String)>,
    menu_toggle: &(egui::Key, i32, String),
) {
    let Some(dir) = crate::logger::dankrealm_dir() else {
        return;
    };
    let path = dir.join("hud-keybinds.json");
    let mut feats = serde_json::Map::new();
    for (k, (_, _, name)) in keybinds {
        feats.insert(k.clone(), serde_json::json!(name));
    }
    let payload = serde_json::json!({
        "menuToggle": menu_toggle.2,
        "features": feats,
    });
    if let Ok(s) = serde_json::to_string_pretty(&payload) {
        let _ = std::fs::write(path, s);
    }
}

#[cfg(windows)]
fn find_process_client_rect(target_pid: u32) -> Option<(f32, f32, f32, f32)> {
    struct SearchCtx {
        pid: u32,
        hwnd: HWND,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut SearchCtx);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.pid {
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetClientRect(hwnd, &mut rc) != 0 && (rc.right - rc.left) > 200 && (rc.bottom - rc.top) > 200 {
                ctx.hwnd = hwnd;
                return 0;
            }
        }
        1
    }

    let mut ctx = SearchCtx { pid: target_pid, hwnd: 0 };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut SearchCtx as LPARAM);
        if ctx.hwnd == 0 {
            return None;
        }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetClientRect(ctx.hwnd, &mut rc) == 0 {
            return None;
        }
        let mut pt = POINT { x: rc.left, y: rc.top };
        if ClientToScreen(ctx.hwnd, &mut pt) == 0 {
            return None;
        }
        let w = (rc.right - rc.left) as f32;
        let h = (rc.bottom - rc.top) as f32;
        if w < 100.0 || h < 100.0 {
            return None;
        }
        Some((pt.x as f32, pt.y as f32, w, h))
    }
}
