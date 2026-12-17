use crate::config;
use image::RgbaImage;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct OcrBox {
    pub text: String,
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

pub fn copy_png_to_clipboard(img: &RgbaImage) -> Result<(), String> {
    let mut png_bytes: Vec<u8> = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png_bytes,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    );
    image::ImageEncoder::write_image(
        encoder,
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| format!("PNG encode failed: {e}"))?;

    let mut child = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn wl-copy: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&png_bytes)
            .map_err(|e| format!("Failed to write PNG to wl-copy: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("Failed waiting for wl-copy: {e}"))?;
    if !status.success() {
        return Err(format!("wl-copy exited with status {status}"));
    }
    Ok(())
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn wl-copy: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("Failed to write text to wl-copy: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("Failed waiting for wl-copy: {e}"))?;
    if !status.success() {
        return Err(format!("wl-copy exited with status {status}"));
    }
    Ok(())
}

pub fn run_ocr_on_image(img: &RgbaImage) -> Result<String, String> {
    let tmp_path = config::fast_temp_dir().join(format!(
        "snappy_ocr_{}_{}.png",
        std::process::id(),
        chrono::Local::now().timestamp_millis()
    ));
    img.save(&tmp_path)
        .map_err(|e| format!("Failed to save temp OCR image: {e}"))?;

    let text_res = run_rapidocr_warm(&format!("TEXT {}", tmp_path.display()))
        .or_else(|_| run_tesseract(&tmp_path));
    let _ = std::fs::remove_file(&tmp_path);

    let text = text_res?;
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return Err("未识别到文字".to_string());
    }
    copy_text_to_clipboard(&trimmed)?;
    Ok(trimmed)
}

pub fn run_ocr_boxes(img: &RgbaImage) -> Result<Vec<OcrBox>, String> {
    let tmp_path = config::fast_temp_dir().join(format!(
        "snappy_ocr_boxes_{}_{}.png",
        std::process::id(),
        chrono::Local::now().timestamp_millis()
    ));
    img.save(&tmp_path)
        .map_err(|e| format!("Failed to save temp OCR image: {e}"))?;

    let json_res = run_rapidocr_warm(&format!("BOXES {}", tmp_path.display()));
    let _ = std::fs::remove_file(&tmp_path);

    let json_str = json_res?;
    let boxes: Vec<OcrBox> =
        serde_json::from_str(&json_str).map_err(|e| format!("OCR box parse error: {e}"))?;
    Ok(boxes)
}

/// Detect likely sensitive tokens (API keys, emails, Chinese phone numbers, IPv4, secrets).
pub fn is_sensitive_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    if lower.contains("sk-")
        || lower.contains("ghp_")
        || lower.contains("aiza")
        || lower.contains("bearer ")
        || lower.contains("api_key")
        || lower.contains("apikey")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("token=")
        || lower.contains("passwd")
    {
        return true;
    }

    // Email-like
    if text.contains('@') && text.contains('.') {
        return true;
    }

    // Chinese 11-digit mobile number or 15-18 digit ID
    let mut consec_digits = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            consec_digits += 1;
            if consec_digits == 11 || consec_digits >= 15 {
                return true;
            }
        } else {
            consec_digits = 0;
        }
    }

    // IPv4 address (4 dot-separated numbers, optionally followed by :port)
    for token in text.split_whitespace() {
        let host = token.split(':').next().unwrap_or(token);
        let parts: Vec<&str> = host.trim_matches(|c: char| !c.is_ascii_digit() && c != '.').split('.').collect();
        if parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.parse::<u8>().is_ok()) {
            return true;
        }
        // Long alphanumeric/hex secret token (>= 24 chars with mixed digits/letters)
        let clean = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
        if clean.len() >= 24
            && clean.chars().any(|c| c.is_ascii_digit())
            && clean.chars().any(|c| c.is_ascii_alphabetic())
        {
            return true;
        }
    }

    false
}

fn ocr_socket_path() -> PathBuf {
    dirs::runtime_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("snappy-shot-ocr-v2.sock")
}

fn query_ocr_socket(sock_path: &Path, request: &str) -> Result<String, String> {
    let mut stream = UnixStream::connect(sock_path).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
    writeln!(stream, "{request}").map_err(|e| e.to_string())?;
    stream.flush().ok();

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).map_err(|e| e.to_string())?;
    let mut body = String::new();
    std::io::Read::read_to_string(&mut reader, &mut body).map_err(|e| e.to_string())?;
    if status_line.trim() == "OK" {
        Ok(body)
    } else {
        Err(body)
    }
}

fn run_rapidocr_warm(request: &str) -> Result<String, String> {
    let sock_path = ocr_socket_path();
    if let Ok(res) = query_ocr_socket(&sock_path, request) {
        return Ok(res);
    }

    let venv_py = dirs::data_local_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local/share"))
        .join("snappy-shot/ocr-venv/bin/python");
    if !venv_py.exists() {
        return Err("RapidOCR venv not found".to_string());
    }

    let worker_script = r#"
import json, os, socket, sys
from rapidocr_onnxruntime import RapidOCR

sock_path = sys.argv[1]
if os.path.exists(sock_path):
    try:
        os.unlink(sock_path)
    except OSError:
        pass

ocr = RapidOCR()
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sock_path)
srv.listen(4)
srv.settimeout(300.0)

while True:
    try:
        conn, _ = srv.accept()
    except socket.timeout:
        break
    with conn:
        try:
            line = conn.makefile('r', encoding='utf-8').readline().strip()
            if not line:
                conn.sendall(b"ERR\nempty request")
                continue
            if line.startswith("BOXES "):
                img_path = line[6:].strip()
                res, _ = ocr(img_path)
                out = []
                if res:
                    for item in res:
                        pts, text = item[0], item[1]
                        xs = [p[0] for p in pts]
                        ys = [p[1] for p in pts]
                        out.append({
                            "text": text,
                            "x1": float(min(xs)),
                            "y1": float(min(ys)),
                            "x2": float(max(xs)),
                            "y2": float(max(ys)),
                        })
                conn.sendall(("OK\n" + json.dumps(out)).encode('utf-8'))
            else:
                img_path = line[5:].strip() if line.startswith("TEXT ") else line
                res, _ = ocr(img_path)
                text = "\n".join(line[1] for line in res) if res else ""
                conn.sendall(("OK\n" + text).encode('utf-8'))
        except Exception as e:
            conn.sendall(("ERR\n" + str(e)).encode('utf-8'))
"#;

    let _child = Command::new(&venv_py)
        .args(["-c", worker_script])
        .arg(&sock_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to spawn RapidOCR worker: {e}"))?;

    for _ in 0..45 {
        std::thread::sleep(Duration::from_millis(80));
        if let Ok(res) = query_ocr_socket(&sock_path, request) {
            return Ok(res);
        }
    }
    Err("RapidOCR worker startup timeout".to_string())
}

fn run_tesseract(img_path: &Path) -> Result<String, String> {
    let langs = detect_tesseract_langs();
    let output = Command::new("tesseract")
        .arg(img_path)
        .arg("stdout")
        .args(["-l", &langs, "--psm", "6"])
        .output()
        .map_err(|e| format!("Failed to run tesseract: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("tesseract failed: {stderr}"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn detect_tesseract_langs() -> String {
    if let Ok(out) = Command::new("tesseract").arg("--list-langs").output() {
        let s = String::from_utf8_lossy(&out.stdout);
        let has_chi_sim = s.lines().any(|l| l.trim() == "chi_sim");
        let has_eng = s.lines().any(|l| l.trim() == "eng");
        if has_chi_sim && has_eng {
            return "chi_sim+eng".to_string();
        } else if has_chi_sim {
            return "chi_sim".to_string();
        }
    }
    "eng".to_string()
}

#[cfg(test)]
mod tests {
    use super::is_sensitive_text;

    #[test]
    fn test_sensitive_text_detection() {
        assert!(is_sensitive_text("OPENAI_API_KEY=sk-1234567890abcdef"));
        assert!(is_sensitive_text("ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ123456"));
        assert!(is_sensitive_text("联系邮箱: zxf@example.com"));
        assert!(is_sensitive_text("手机号 13800138000 请勿外传"));
        assert!(is_sensitive_text("内网地址 192.168.1.100:8080"));
        assert!(!is_sensitive_text("cargo build --release"));
        assert!(!is_sensitive_text("今天天气不错"));
    }
}
