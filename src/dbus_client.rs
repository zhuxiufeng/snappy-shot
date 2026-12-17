use serde::Deserialize;
use zbus::blocking::Connection;

const BUS_NAME: &str = "io.github.zxf.SnappyShotHelper";
const OBJ_PATH: &str = "/io/github/zxf/SnappyShotHelper";
const IFACE_NAME: &str = "io.github.zxf.SnappyShotHelper";

#[derive(Debug, Clone, Deserialize)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub wm_class: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct MonitorInfo {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub is_primary: bool,
}

pub fn capture_screen(path: &str) -> Result<(), String> {
    let conn = Connection::session().map_err(|e| format!("DBus session error: {e}"))?;
    let reply = conn
        .call_method(Some(BUS_NAME), OBJ_PATH, Some(IFACE_NAME), "CaptureScreen", &(path,))
        .map_err(|e| {
            format!(
                "Failed to call SnappyShotHelper.CaptureScreen (is GNOME extension enabled?): {e}"
            )
        })?;
    let (success, err_msg): (bool, String) = reply
        .body()
        .deserialize()
        .map_err(|e| format!("DBus deserialize error: {e}"))?;
    if success {
        Ok(())
    } else {
        Err(format!("CaptureScreen failed: {err_msg}"))
    }
}

pub fn capture_area(x: i32, y: i32, width: i32, height: i32, path: &str) -> Result<(), String> {
    let conn = Connection::session().map_err(|e| format!("DBus session error: {e}"))?;
    let reply = conn
        .call_method(
            Some(BUS_NAME),
            OBJ_PATH,
            Some(IFACE_NAME),
            "CaptureArea",
            &(x, y, width, height, path),
        )
        .map_err(|e| format!("CaptureArea DBus error: {e}"))?;
    let (success, err_msg): (bool, String) = reply
        .body()
        .deserialize()
        .map_err(|e| format!("DBus deserialize error: {e}"))?;
    if success {
        Ok(())
    } else {
        Err(format!("CaptureArea failed: {err_msg}"))
    }
}

pub fn get_window_rects() -> Vec<WindowRect> {
    let Ok(conn) = Connection::session() else {
        return Vec::new();
    };
    let Ok(reply) = conn.call_method(
        Some(BUS_NAME),
        OBJ_PATH,
        Some(IFACE_NAME),
        "GetWindowRects",
        &(),
    ) else {
        return Vec::new();
    };
    let Ok(json_str): Result<String, _> = reply.body().deserialize() else {
        return Vec::new();
    };
    serde_json::from_str(&json_str).unwrap_or_default()
}

pub fn get_monitors() -> Vec<MonitorInfo> {
    let Ok(conn) = Connection::session() else {
        return Vec::new();
    };
    let Ok(reply) = conn.call_method(
        Some(BUS_NAME),
        OBJ_PATH,
        Some(IFACE_NAME),
        "GetMonitors",
        &(),
    ) else {
        return Vec::new();
    };
    let Ok(json_str): Result<String, _> = reply.body().deserialize() else {
        return Vec::new();
    };
    serde_json::from_str(&json_str).unwrap_or_default()
}

pub fn get_cursor_position() -> Option<(i32, i32)> {
    let conn = Connection::session().ok()?;
    let reply = conn
        .call_method(
            Some(BUS_NAME),
            OBJ_PATH,
            Some(IFACE_NAME),
            "GetCursorPosition",
            &(),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

pub fn pin_window(title_prefix: &str) -> bool {
    let Ok(conn) = Connection::session() else {
        return false;
    };
    let Ok(reply) = conn.call_method(
        Some(BUS_NAME),
        OBJ_PATH,
        Some(IFACE_NAME),
        "PinWindow",
        &(title_prefix,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

pub fn set_window_click_through(title_prefix: &str, enabled: bool) -> bool {
    let Ok(conn) = Connection::session() else {
        return false;
    };
    let Ok(reply) = conn.call_method(
        Some(BUS_NAME),
        OBJ_PATH,
        Some(IFACE_NAME),
        "SetWindowClickThrough",
        &(title_prefix, enabled),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}
