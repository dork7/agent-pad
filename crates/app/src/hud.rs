use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_pad_core::{hud_summaries, Core, HudSummary, Session, SessionStatus};
use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::config::{load_config, save_config};

pub const HUD: &str = "hud";

pub struct HudState {
    path: PathBuf,
    move_generation: Arc<Mutex<u64>>,
    collapsed: Mutex<Option<CollapsedHud>>,
}

#[derive(Clone, Copy)]
struct CollapsedHud {
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

impl HudState {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            move_generation: Arc::new(Mutex::new(0)),
            collapsed: Mutex::new(None),
        }
    }
}

pub fn start(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<HudState>();
    let config = load_config(&state.path).unwrap_or_default();
    let builder = WebviewWindowBuilder::new(app, HUD, WebviewUrl::App("hud.html".into()))
        .title("Agent Pad HUD")
        .inner_size(66.0, 112.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(config.hud_visible);
    let window = builder.build()?;
    if let Some((x, y)) = config.hud_position {
        window.set_position(PhysicalPosition::new(x, y))?;
    }
    dock(app);
    Ok(())
}

#[derive(Serialize)]
pub struct HudGroup {
    #[serde(flatten)]
    summary: HudSummary,
    sessions: Vec<Session>,
}

#[tauri::command]
pub fn hud_summaries_command(core: tauri::State<'_, Core>) -> Vec<HudGroup> {
    let sessions = core.list_sessions();
    hud_summaries(&sessions)
        .into_iter()
        .map(|summary| {
            let sessions = sessions.iter().filter(|session| {
                session.harness == summary.harness && session.status != SessionStatus::Ended
            }).cloned().collect();
            HudGroup { summary, sessions }
        })
        .collect()
}

#[tauri::command]
pub async fn hud_raise_session(app: AppHandle, session_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Core>().raise_session_window(&session_id)
            .map_err(|_| "The session window was not found.".to_string())
    }).await.map_err(|error| error.to_string())?
}

#[derive(Serialize)]
pub struct PanelLayout {
    rail_on_right: bool,
    rail_top: f64,
    rail_width: f64,
    rail_height: f64,
}

fn panel_horizontal_position(
    rail_x: i32,
    rail_width: u32,
    panel_width: u32,
    area_left: i32,
    area_width: u32,
) -> (i32, bool) {
    let rail_right = area_left + area_width.saturating_sub(rail_width) as i32;
    let rail_on_right = rail_x - area_left > rail_right - rail_x;
    let extra_width = panel_width.saturating_sub(rail_width) as i32;
    let x = if rail_on_right { rail_x - extra_width } else { rail_x };
    let panel_right = area_left + area_width.saturating_sub(panel_width) as i32;
    (x.clamp(area_left, panel_right), rail_on_right)
}

#[tauri::command]
pub fn hud_session_panel(app: AppHandle, open: bool) -> Result<Option<PanelLayout>, String> {
    let state = app.state::<HudState>();
    let window = app.get_webview_window(HUD).ok_or("HUD window is unavailable")?;
    let collapsed = *state.collapsed.lock().unwrap();
    if !open {
        if let Some(collapsed) = collapsed {
            let moved = window.set_position(collapsed.position);
            let resized = window.set_size(collapsed.size);
            *state.collapsed.lock().unwrap() = None;
            moved.and(resized).map_err(|error| error.to_string())?;
        }
        return Ok(None);
    }

    let monitor = window.current_monitor().map_err(|error| error.to_string())?
        .ok_or("HUD monitor is unavailable")?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let collapsed = match collapsed {
        Some(collapsed) => collapsed,
        None => CollapsedHud {
            position: window.outer_position().map_err(|error| error.to_string())?,
            size: window.outer_size().map_err(|error| error.to_string())?,
        },
    };
    let width = ((360.0 * scale) as u32).min(area.size.width).max(collapsed.size.width);
    let height = ((320.0 * scale) as u32).min(area.size.height).max(collapsed.size.height);
    let top = area.position.y;
    let bottom = top + area.size.height.saturating_sub(height) as i32;
    let (x, rail_on_right) = panel_horizontal_position(
        collapsed.position.x, collapsed.size.width, width, area.position.x, area.size.width,
    );
    let y = collapsed.position.y.clamp(top, bottom);

    *state.collapsed.lock().unwrap() = Some(collapsed);
    if let Err(error) = window.set_size(PhysicalSize::new(width, height)).and_then(|_| {
        window.set_position(PhysicalPosition::new(x, y))
    }) {
        let _ = hud_session_panel(app.clone(), false);
        return Err(error.to_string());
    }
    Ok(Some(PanelLayout {
        rail_on_right,
        rail_top: ((collapsed.position.y - y).max(0) as f64 / scale).min((height - collapsed.size.height) as f64 / scale),
        rail_width: collapsed.size.width as f64 / scale,
        rail_height: collapsed.size.height as f64 / scale,
    }))
}

#[cfg(test)]
mod tests {
    use super::panel_horizontal_position;

    #[test]
    fn panel_opens_toward_the_side_with_more_room() {
        // A rail on the left half of a narrow monitor should move only 10 px as the panel opens.
        assert_eq!(panel_horizontal_position(150, 66, 360, 0, 500), (140, false));
        assert_eq!(panel_horizontal_position(284, 66, 360, 0, 500), (0, true));
        // A secondary monitor can have negative screen coordinates.
        assert_eq!(panel_horizontal_position(-66, 66, 360, -1024, 1024), (-360, true));
    }
}

#[tauri::command]
pub fn hud_visible(state: tauri::State<'_, HudState>) -> bool {
    load_config(&state.path).map(|config| config.hud_visible).unwrap_or(true)
}

#[tauri::command]
pub fn set_hud_visible(app: AppHandle, visible: bool) -> Result<(), String> {
    let state = app.state::<HudState>();
    let mut config = load_config(&state.path).map_err(|error| error.to_string())?;
    config.hud_visible = visible;
    save_config(&state.path, &config).map_err(|error| error.to_string())?;
    let hud = app.get_webview_window(HUD).ok_or("HUD window is unavailable")?;
    if !visible {
        hud_session_panel(app.clone(), false)?;
    }
    if visible { hud.show() } else { hud.hide() }.map_err(|error| error.to_string())
}

pub fn moved(app: &AppHandle) {
    let state = app.state::<HudState>();
    if state.collapsed.lock().unwrap().is_some() { return; }
    let generation = {
        let mut value = state.move_generation.lock().unwrap();
        *value += 1;
        *value
    };
    let generations = state.move_generation.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(350));
        if *generations.lock().unwrap() != generation { return; }
        let app_for_callback = app.clone();
        let _ = app.run_on_main_thread(move || dock(&app_for_callback));
    });
}

fn dock(app: &AppHandle) {
    let state = app.state::<HudState>();
    if state.collapsed.lock().unwrap().is_some() { return; }
    let Some(window) = app.get_webview_window(HUD) else { return };
    let (Ok(position), Ok(size), Ok(Some(monitor))) =
        (window.outer_position(), window.outer_size(), window.current_monitor()) else { return };
    let area = monitor.work_area();
    let left = area.position.x;
    let right = left + area.size.width.saturating_sub(size.width) as i32;
    let top = area.position.y;
    let bottom = top + area.size.height.saturating_sub(size.height) as i32;
    let x = position.x.clamp(left, right);
    let y = position.y.clamp(top, bottom);
    let distances = [(x - left, left, y), (right - x, right, y), (y - top, x, top), (bottom - y, x, bottom)];
    let (_, snapped_x, snapped_y) = *distances.iter().min_by_key(|item| item.0).unwrap();
    let snapped = PhysicalPosition::new(snapped_x, snapped_y);
    if position != snapped {
        let _ = window.set_position(snapped);
    }
    if let Ok(mut config) = load_config(&state.path) {
        config.hud_position = Some((snapped_x, snapped_y));
        if let Err(error) = save_config(&state.path, &config) {
            eprintln!("Agent Pad could not save HUD position: {error}");
        }
    }
}
