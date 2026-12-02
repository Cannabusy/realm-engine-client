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
    World,
    Camera,
    Player,
    Combat,
    Visuals,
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
        let state = self.app.state::<AppState>();
        let s = state.inner.lock().unwrap();
        s.last_sent_features
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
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
        let mut on = self.get_bool(key);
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
                            (OverlayTab::World, "World"),
                            (OverlayTab::Camera, "Camera"),
                            (OverlayTab::Player, "Player"),
                            (OverlayTab::Combat, "Combat"),
                            (OverlayTab::Visuals, "Visuals"),
                            (OverlayTab::Test, "Test"),
                        ] {
                            ui.selectable_value(&mut self.active_tab, tab, label);
                        }
                    });
                    ui.separator();

                    match self.active_tab {
                        OverlayTab::World => {
                            if let Some(ref d) = dbg_snap {
                                ui.colored_label(
                                    egui::Color32::from_rgb(150, 210, 255),
                                    format!("AppMgr:   {}", d.app_mgr),
                                );
                                ui.colored_label(
                                    egui::Color32::from_rgb(150, 255, 200),
                                    format!("WorldMgr: {}", d.world_mgr),
                                );
                                ui.label(format!(
                                    "Objects: {}  |  Tiles: {}  |  Projectiles: {}",
                                    d.entities, d.tiles, d.projectiles
                                ));
                            } else {
                                ui.label("Waiting for WorldMgr pointers…");
                            }
                            if let Some(ref p) = proxy_player {
                                ui.label(format!("Map: {}   Pos: ({:.2}, {:.2})", p.map_name, p.x, p.y));
                            }
                            ui.separator();
                            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                self.checkbox(ui, "Bag Looter (Walk)", "bagLooterEnabled");
                                self.slider_f32(ui, "Max Walk Dist", "bagLooterMaxDist", 1.0..=25.0, 12.0);
                                self.checkbox(ui, "Auto Loot (Proxy)", "_ui_autoLootEnabled");
                                self.checkbox(ui, "Public Bag Delay", "_ui_publicDelay");
                                self.checkbox(ui, "Loot HP Pots", "_ui_lootHpPots");
                                self.checkbox(ui, "Loot MP Pots", "_ui_lootMpPots");
                                self.checkbox(ui, "Overfill HP Pots", "_ui_overfillHpPots");
                                self.checkbox(ui, "Overfill MP Pots", "_ui_overfillMpPots");
                                self.checkbox(ui, "Loot UTs", "_ui_lootUts");
                                self.checkbox(ui, "Loot Stat Pots", "_ui_lootStatPots");
                                self.checkbox(ui, "Loot Marks", "_ui_lootMarks");
                                self.checkbox(ui, "Loot Eggs", "_ui_lootEggs");
                                self.checkbox(ui, "Stack Consumables", "_ui_stackConsumables");
                                self.checkbox(ui, "Disable When AFK", "_ui_disableWhenAfk");
                                self.checkbox(ui, "Big Loot Bags", "_ui_bigLootBags");
                                self.slider_i64(ui, "Bag Scale %", "_ui_bagScale", 100..=300, 175);
                                self.slider_i64(ui, "Min Weapon Tier", "_ui_minWeaponTier", 0..=14, 14);
                                self.slider_i64(ui, "Min Ability Tier", "_ui_minAbilityTier", 0..=7, 7);
                                self.slider_i64(ui, "Min Armor Tier", "_ui_minArmorTier", 0..=15, 14);
                                self.slider_i64(ui, "Min Ring Tier", "_ui_minRingTier", 0..=7, 7);
                                ui.separator();
                                self.checkbox(ui, "Player Collider", "colliderEnabled");
                                self.slider_f32(ui, "Collider Mult", "colliderMultiplier", 0.1..=1.5, 0.5);
                                self.checkbox(ui, "Projectile Noclip", "projectileNoclipEnabled");
                                self.checkbox(ui, "Auto Follow", "followEntityActive");
                                self.checkbox(ui, "Anti-Lag", "_ui_antiLagEnabled");
                                self.checkbox(ui, "Socket Lag", "socketHotkeyActive");
                            });
                        }
                        OverlayTab::Camera => {
                            if let Some(ref c) = cam {
                                ui.label(format!(
                                    "Cam: ({:.2}, {:.2}) | Zoom: {:.2} | Angle: {:.0}°",
                                    c.cam_x, c.cam_y, c.zoom, c.angle_deg
                                ));
                                ui.label(format!(
                                    "PixelRect: ({:.0},{:.0}) {:.0}x{:.0}",
                                    c.px, c.py, c.pw, c.ph
                                ));
                            }
                            ui.separator();
                            self.checkbox(ui, "Zoom Override", "cameraZoomActive");
                            self.slider_f32(ui, "Zoom", "cameraZoomValue", 4.0..=28.0, 12.0);
                            self.checkbox(ui, "Angle Override", "cameraAngleActive");
                            self.slider_i64(ui, "Angle", "cameraAngleValue", -180..=180, 0);
                            self.checkbox(ui, "Centering Override", "cameraCenteringActive");
                            self.checkbox(ui, "Centered", "cameraCentered");
                        }
                        OverlayTab::Player => {
                            if let Some(ref d) = dbg_snap {
                                ui.colored_label(
                                    egui::Color32::from_rgb(120, 230, 255),
                                    format!("LocalPlayer: {}", d.local_player),
                                );
                            }
                            if let Some(ref p) = proxy_player {
                                ui.label(format!("Pos: ({:.2}, {:.2})", p.x, p.y));
                                ui.label(format!("HP: {}/{}   MP: {}/{}", p.hp, p.max_hp, p.mp, p.max_mp));
                                ui.label(format!(
                                    "ATK {}  DEF {}  SPD {}  DEX {}  VIT {}  WIS {}",
                                    p.atk, p.def, p.spd, p.dex, p.vit, p.wis
                                ));
                                ui.label(format!("Equip: {:?}", p.equipment));
                                ui.label(format!("QuickSlots: {:?}", p.quick_slots));
                            } else {
                                ui.label("Waiting for player snapshot…");
                            }
                            ui.separator();
                            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                self.checkbox(ui, "Auto Eat", "_ui_autoEatEnabled");
                                self.slider_i64(ui, "Eat HP %", "_ui_autoEatHpPct", 10..=95, 40);
                                self.slider_i64(ui, "Eat MP %", "_ui_autoEatMpPct", 10..=95, 25);
                                self.slider_i64(ui, "Eat Cooldown (ms)", "_ui_autoEatCooldownMs", 150..=2000, 400);
                                self.checkbox(ui, "Eat From Inventory", "_ui_autoEatFromInventory");
                                self.checkbox(ui, "Eat From QuickSlots", "_ui_autoEatFromQuickSlots");
                                self.checkbox(ui, "Eat Safe Zone Pause", "_ui_autoEatSafeZonePause");
                                self.checkbox(ui, "Auto Ability", "autoAbilityEnabled");
                                self.slider_i64(ui, "Min MP Left %", "autoAbilityMpPct", 0..=95, 25);
                                self.slider_i64(ui, "Heal HP %", "_ui_minAutohealHpPct", 10..=99, 80);
                                self.slider_i64(ui, "Min Enemy HP %", "_ui_minEnemyHpPct", 0..=99, 0);
                                self.slider_i64(ui, "Ability Cooldown (ms)", "_ui_customAbilityCooldownMs", 200..=3000, 1000);
                                self.checkbox(ui, "Heal Allies (Priest)", "_ui_healAllies");
                                self.checkbox(ui, "Ability Safe Pause", "_ui_safeZonePause");
                                ui.separator();
                                ui.label("Anti-Debuffs:");
                                self.checkbox(ui, "Ignore Quiet", "_ui_ignoreQuiet");
                                self.checkbox(ui, "Ignore Weak", "_ui_ignoreWeak");
                                self.checkbox(ui, "Ignore Slowed", "_ui_ignoreSlowed");
                                self.checkbox(ui, "Ignore Blind", "_ui_ignoreBlind");
                                self.checkbox(ui, "Ignore Hallucinating", "_ui_ignoreHallucinating");
                                self.checkbox(ui, "Ignore Drunk", "_ui_ignoreDrunk");
                                self.checkbox(ui, "Ignore Confused", "_ui_ignoreConfused");
                                self.checkbox(ui, "Ignore Unstable", "_ui_ignoreUnstable");
                                self.checkbox(ui, "Ignore Darkness", "_ui_ignoreDarkness");
                            });
                        }
                        OverlayTab::Combat => {
                            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                                self.checkbox(ui, "Auto Aim", "autoAimEnabled");
                                let aim_mode = self.get_i64("autoAimMode", 0);
                                ui.horizontal(|ui| {
                                    ui.label("Aim Mode:");
                                    for (m, lbl) in [(0, "Closest"), (1, "High HP"), (2, "Mouse")] {
                                        if ui.selectable_label(aim_mode == m, lbl).clicked() {
                                            self.set_feature("autoAimMode", serde_json::json!(m));
                                        }
                                    }
                                });
                                self.checkbox(ui, "Prioritize Bosses", "autoAimPrioritizeBosses");
                                self.checkbox(ui, "Ignore Walls", "autoAimIgnoreWalls");
                                self.checkbox(ui, "Ignore Scenery", "autoAimIgnoreScenery");
                                self.checkbox(ui, "Shoot Invulnerable", "autoAimShootInvulnerable");
                                self.checkbox(ui, "Shoot Stealthed", "autoAimShootWhileStealthed");
                                self.checkbox(ui, "Mouse Bounding", "autoAimMouseBoundingEnabled");
                                self.slider_f32(ui, "Mouse Radius", "autoAimMouseBoundingRange", 0.5..=25.0, 6.0);
                                self.slider_f32(ui, "Lead Bias", "autoAimRangeLeadBias", 0.0..=5.0, 1.0);
                                self.checkbox(ui, "Auto Fire", "autoFireEnabled");
                                self.checkbox(ui, "KillAura", "killauraEnabled");
                                self.slider_f32(ui, "KillAura Range", "killauraRangeTiles", 2.0..=15.0, 8.0);
                                self.checkbox(ui, "Auto Nexus", "autoNexusEnabled");
                                self.slider_i64(ui, "Nexus HP %", "autoNexusHpPct", 5..=80, 25);
                                self.checkbox(ui, "Nexus Proj Predict", "autoNexusProjPredict");
                                self.checkbox(ui, "Nexus Tile Predict", "autoNexusTilePredict");
                                self.slider_f32(ui, "Dodge Hitbox Scale", "dodgeHitScale", 0.5..=2.0, 1.0);
                                ui.separator();
                                let dodge = self.get_i64("autoDodgeMode", 0);
                                if dodge != 0 {
                                    self.last_dodge_preset = dodge;
                                }
                                let mut dodge_on = dodge != 0;
                                if ui.checkbox(&mut dodge_on, "Auto Dodge").changed() {
                                    let target = if dodge_on { self.last_dodge_preset } else { 0 };
                                    self.set_feature("autoDodgeMode", serde_json::json!(target));
                                }
                                ui.label("Auto Dodge Mode:");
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
                            });
                        }
                        OverlayTab::Visuals => {
                            self.checkbox(ui, "Red Glow", "_ui_enableGlow");
                            self.checkbox(ui, "Purple Glow", "_ui_purpleGlow");
                            self.checkbox(ui, "Chat Filter", "_ui_chatFilterEnabled");
                            self.checkbox(ui, "Damage Sniffer", "_ui_damageSnifferEnabled");
                            self.checkbox(ui, "Packet Logger", "_ui_packetLoggerEnabled");
                            ui.separator();
                            self.checkbox(ui, "Skin Override", "skinOverrideEnabled");
                            self.slider_i64(ui, "Skin ID", "skinOverrideId", 0..=65535, 0);
                            self.checkbox(ui, "Pet Skin Override", "petSkinOverrideEnabled");
                            self.slider_i64(ui, "Pet Skin ID", "petSkinOverrideId", 0..=65535, 0);
                            self.checkbox(ui, "Title Override", "titleOverrideEnabled");
                            self.slider_i64(ui, "Title ID", "titleOverrideId", 0..=500, 0);
                            self.checkbox(ui, "Entrance Override", "entranceOverrideEnabled");
                            self.slider_i64(ui, "Entrance ID", "entranceOverrideId", 0..=500, 0);
                        }
                        OverlayTab::Test => {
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
                            self.slider_i64(ui, "Target FPS (-1=unlim)", "targetFrameRate", -1..=240, -1);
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
