use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MAX_CHAT_IMAGES_PER_MESSAGE: usize = 10;
pub const MAX_CHAT_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const CHAT_UPLOADS_REL_DIR: &str = ".bridge/chat_uploads";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatImageAttachment {
    pub image_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub abs_path: String,
    pub rel_path: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub original_selected_path: String,
    #[serde(default)]
    pub origin: String,
}

/// Checks symlink / Windows reparse point to prevent path escape on attachment reads/writes (§15.1).
pub fn is_symlink_or_reparse_point(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        return (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn sha256_hex_bytes(bytes: &[u8]) -> String {
    crate::orchestration::workspace::sha256_bytes(bytes)
}

/// Encodes raw RGBA8 pixels into a valid uncompressed PNG (zero external dependencies) for PC clipboard paste.
pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "Kích thước ảnh clipboard không hợp lệ.".to_string())?;
    if width == 0 || height == 0 || rgba.len() < expected {
        return Err("Dữ liệu pixel clipboard không hợp lệ.".to_string());
    }
    let row_bytes = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for y in 0..(height as usize) {
        raw.push(0u8); // filter type 0 (None)
        let start = y * row_bytes;
        raw.extend_from_slice(&rgba[start..start + row_bytes]);
    }
    // Wrap in zlib stored blocks (no compression needed, strictly valid RFC 1950 + Adler-32)
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut offset = 0usize;
    while offset < raw.len() {
        let end = (offset + 65535).min(raw.len());
        let is_last = end == raw.len();
        let len = (end - offset) as u16;
        zlib.push(if is_last { 0x01 } else { 0x00 });
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..end]);
        offset = end;
    }
    // Adler-32
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in &raw {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    fn write_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in tag.iter().chain(data.iter()) {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
    }

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

/// Detects MIME type and canonical extension using magic bytes (never trusts client headers).
pub fn detect_chat_image_magic(bytes: &[u8]) -> Result<(&'static str, &'static str), String> {
    if bytes.is_empty() {
        return Err("Tệp ảnh rỗng.".into());
    }
    if bytes.len() > MAX_CHAT_IMAGE_BYTES {
        return Err("Ảnh vượt quá dung lượng tối đa 8 MB.".into());
    }
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Ok(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Ok(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok(("image/webp", "webp"));
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Ok(("image/gif", "gif"));
    }
    Err("Định dạng tệp không phải ảnh hợp lệ (chỉ hỗ trợ PNG, JPEG, WEBP, GIF).".into())
}

pub fn mime_from_image_ext(path_or_id: &str) -> &'static str {
    let low = path_or_id.to_ascii_lowercase();
    if low.ends_with(".png") {
        "image/png"
    } else if low.ends_with(".webp") {
        "image/webp"
    } else if low.ends_with(".gif") {
        "image/gif"
    } else {
        "image/jpeg"
    }
}

pub fn is_safe_chat_image_id(id: &str) -> bool {
    let s = id.trim();
    if s.is_empty() || s.len() > 120 || !s.starts_with("img_") || s.contains("..") {
        return false;
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return false;
    }
    let low = s.to_ascii_lowercase();
    low.ends_with(".png")
        || low.ends_with(".jpg")
        || low.ends_with(".jpeg")
        || low.ends_with(".webp")
        || low.ends_with(".gif")
}

pub fn sanitize_image_display_name(raw: &str, fallback_ext: &str) -> String {
    let base = Path::new(raw.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\r' | '\n'))
        .take(80)
        .collect();
    if cleaned.trim().is_empty() {
        format!("image.{}", fallback_ext)
    } else {
        cleaned.trim().to_string()
    }
}

pub fn save_uploaded_chat_image(
    workspace_path: &str,
    orig_name: &str,
    bytes: &[u8],
) -> Result<ChatImageAttachment, String> {
    let ws = workspace_path.trim();
    if ws.is_empty() || !Path::new(ws).is_dir() {
        return Err("Thư mục workspace hiện tại chưa hợp lệ để lưu ảnh.".into());
    }
    let (mime_type, ext) = detect_chat_image_magic(bytes)?;
    let uploads_dir = PathBuf::from(ws).join(".bridge").join("chat_uploads");
    if is_symlink_or_reparse_point(&PathBuf::from(ws).join(".bridge"))
        || is_symlink_or_reparse_point(&uploads_dir)
    {
        return Err("Từ chối ghi ảnh qua symlink/reparse point vì lý do bảo mật.".into());
    }
    std::fs::create_dir_all(&uploads_dir)
        .map_err(|e| format!("Không tạo được thư mục lưu ảnh chat: {}", e))?;

    let image_id = format!(
        "img_{}_{}.{}",
        Utc::now().format("%Y%m%d_%H%M%S"),
        &Uuid::new_v4().simple().to_string()[..8],
        ext
    );
    let dest_path = uploads_dir.join(&image_id);
    let tmp_path = uploads_dir.join(format!("{}.tmp", image_id));
    std::fs::write(&tmp_path, bytes)
        .map_err(|e| format!("Không ghi được tệp ảnh tạm: {}", e))?;
    if let Err(e) = std::fs::rename(&tmp_path, &dest_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Không lưu được tệp ảnh: {}", e));
    }

    let canon_abs = std::fs::canonicalize(&dest_path)
        .unwrap_or_else(|_| dest_path.clone())
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();

    Ok(ChatImageAttachment {
        file_name: sanitize_image_display_name(orig_name, ext),
        mime_type: mime_type.to_string(),
        rel_path: format!("{}/{}", CHAT_UPLOADS_REL_DIR, image_id),
        abs_path: canon_abs,
        size_bytes: bytes.len() as u64,
        sha256: sha256_hex_bytes(bytes),
        original_selected_path: orig_name.to_string(),
        origin: "upload".to_string(),
        image_id,
    })
}

pub fn resolve_chat_image_in_workspace(
    workspace_path: &str,
    image_id: &str,
) -> Result<ChatImageAttachment, String> {
    let trimmed = image_id.trim();
    if !is_safe_chat_image_id(trimmed) {
        return Err(format!("Mã ảnh không hợp lệ: '{}'.", trimmed));
    }
    let ws = workspace_path.trim();
    if ws.is_empty() {
        return Err("Chưa có workspace để tải ảnh.".into());
    }
    let uploads_dir = PathBuf::from(ws).join(".bridge").join("chat_uploads");
    let canon_uploads = std::fs::canonicalize(&uploads_dir)
        .map_err(|_| "Chưa tìm thấy thư mục ảnh chat trong workspace.".to_string())?;
    let target = uploads_dir.join(trimmed);
    if is_symlink_or_reparse_point(&target) {
        return Err("Từ chối đọc liên kết symlink/reparse point vì lý do bảo mật.".into());
    }
    let canon_file = std::fs::canonicalize(&target)
        .map_err(|_| format!("Không tìm thấy tệp ảnh '{}'.", trimmed))?;
    if !canon_file.starts_with(&canon_uploads) || !canon_file.is_file() {
        return Err("Đường dẫn ảnh nằm ngoài thư mục cho phép.".into());
    }
    let meta = std::fs::metadata(&canon_file)
        .map_err(|e| format!("Không đọc được thông tin tệp ảnh: {}", e))?;
    if meta.len() > MAX_CHAT_IMAGE_BYTES as u64 {
        return Err("Ảnh vượt quá dung lượng tối đa 8 MB.".into());
    }
    let abs_path = canon_file
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let sha256 = std::fs::read(&canon_file)
        .map(|b| sha256_hex_bytes(&b))
        .unwrap_or_default();
    Ok(ChatImageAttachment {
        image_id: trimmed.to_string(),
        file_name: trimmed.to_string(),
        mime_type: mime_from_image_ext(trimmed).to_string(),
        abs_path,
        rel_path: format!("{}/{}", CHAT_UPLOADS_REL_DIR, trimmed),
        size_bytes: meta.len(),
        sha256,
        original_selected_path: String::new(),
        origin: "managed".to_string(),
    })
}

pub fn append_chat_images_to_meta(base_meta: &str, image_ids: &[String]) -> String {
    let valid: Vec<&str> = image_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| is_safe_chat_image_id(s))
        .take(MAX_CHAT_IMAGES_PER_MESSAGE)
        .collect();
    if valid.is_empty() {
        return base_meta.to_string();
    }
    let tag = format!("IMAGES={}", valid.join(","));
    if base_meta.trim().is_empty() {
        tag
    } else {
        format!("{} · {}", base_meta.trim(), tag)
    }
}

pub fn parse_chat_image_ids_from_meta(meta: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in meta.split('·') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("IMAGES=") {
            for raw_id in rest.split(',') {
                let id = raw_id.trim();
                if is_safe_chat_image_id(id) && !out.iter().any(|x| x == id) {
                    out.push(id.to_string());
                    if out.len() >= MAX_CHAT_IMAGES_PER_MESSAGE {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// Saves a PC-selected image/screenshot while preserving its canonical original host path
/// (`original_selected_path`), rejecting symlinks/reparse points and recording SHA-256 (§15.1).
pub fn save_pc_selected_chat_image(
    workspace_path: &str,
    original_path: &Path,
) -> Result<ChatImageAttachment, String> {
    if is_symlink_or_reparse_point(original_path) {
        return Err("Từ chối đọc ảnh qua symlink/reparse point vì lý do bảo mật.".into());
    }
    let meta = std::fs::metadata(original_path)
        .map_err(|e| format!("Không đọc được thông tin tệp ảnh đã chọn: {}", e))?;
    if !meta.is_file() {
        return Err("Đường dẫn ảnh đã chọn không phải tệp hợp lệ.".into());
    }
    if meta.len() > MAX_CHAT_IMAGE_BYTES as u64 {
        return Err("Ảnh vượt quá dung lượng tối đa 8 MB.".into());
    }
    let bytes = std::fs::read(original_path)
        .map_err(|e| format!("Không đọc được tệp ảnh đã chọn: {}", e))?;
    let disp_name = original_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "screenshot.png".to_string());
    let mut att = save_uploaded_chat_image(workspace_path, &disp_name, &bytes)?;
    let orig_canon = std::fs::canonicalize(original_path)
        .unwrap_or_else(|_| original_path.to_path_buf())
        .to_string_lossy()
        .to_string();
    att.original_selected_path = crate::governance::normalize_workspace_path_display(&orig_canon);
    att.origin = "pc_file".to_string();
    Ok(att)
}

/// Picks verified `original_selected_path` if still present on disk with matching SHA-256;
/// otherwise falls back to the managed `.bridge/chat_uploads/...` snapshot (§15.1.4).
pub fn resolve_preferred_host_image_path(img: &ChatImageAttachment) -> String {
    let orig = img.original_selected_path.trim();
    if !orig.is_empty() && img.origin == "pc_file" {
        let p = Path::new(orig);
        if p.is_file() && !is_symlink_or_reparse_point(p) {
            if let Ok(bytes) = std::fs::read(p) {
                if img.sha256.is_empty() || sha256_hex_bytes(&bytes) == img.sha256 {
                    return orig.to_string();
                }
            }
        }
    }
    img.abs_path.clone()
}

pub fn build_chat_image_wire_prefix(images: &[ChatImageAttachment]) -> String {
    if images.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "[ĐÍNH KÈM ẢNH TỪ NGƯỜI DÙNG ({} ảnh đã xác thực SHA-256)]:\n",
        images.len()
    );
    for img in images.iter().take(MAX_CHAT_IMAGES_PER_MESSAGE) {
        let host_path = resolve_preferred_host_image_path(img);
        let short_sha: String = img.sha256.chars().take(12).collect();
        if short_sha.is_empty() {
            out.push_str(&format!("- id={} | path=\"{}\" | rel={}\n", img.image_id, host_path, img.rel_path));
        } else {
            out.push_str(&format!(
                "- id={} | sha256={} | path=\"{}\" | rel={}\n",
                img.image_id, short_sha, host_path, img.rel_path
            ));
        }
    }
    out.push_str("[KẾT THÚC ĐÍNH KÈM ẢNH]\n\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::agy::build_agy_prompt_blocks;
    use crate::adapters::codex::build_codex_turn_input;
    use crate::mobile_sync::dto::{
        clean_visible_user_message_body, is_internal_bridge_machine_prompt,
    };

    #[test]
    fn chat_image_magic_and_safety_checks() {
        let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 1];
        assert_eq!(detect_chat_image_magic(&png).unwrap(), ("image/png", "png"));

        let jpg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0, 1];
        assert_eq!(detect_chat_image_magic(&jpg).unwrap(), ("image/jpeg", "jpg"));

        let webp = b"RIFF1234WEBPxxxx";
        assert_eq!(detect_chat_image_magic(webp).unwrap(), ("image/webp", "webp"));

        let gif = b"GIF89a1234";
        assert_eq!(detect_chat_image_magic(gif).unwrap(), ("image/gif", "gif"));

        assert!(detect_chat_image_magic(b"not-an-image").is_err());
        assert!(detect_chat_image_magic(&[]).is_err());
        let too_big = vec![0xFFu8; MAX_CHAT_IMAGE_BYTES + 1];
        assert!(detect_chat_image_magic(&too_big).is_err());

        assert!(is_safe_chat_image_id("img_20261224_175501_a1b2c3d4.jpg"));
        assert!(!is_safe_chat_image_id("../evil.png"));
        assert!(!is_safe_chat_image_id("img_123.exe"));
        assert!(!is_safe_chat_image_id("bad_name.png"));
    }

    #[test]
    fn chat_images_meta_round_trip_caps_at_ten() {
        let ids: Vec<String> = (0..12)
            .map(|i| format!("img_20261224_180000_{:08}.jpg", i))
            .collect();
        let meta = append_chat_images_to_meta("To Codex · ab12cd34", &ids);
        let parsed = parse_chat_image_ids_from_meta(&meta);
        assert_eq!(parsed.len(), 10);
        assert_eq!(parsed[0], ids[0]);
        assert_eq!(parsed[9], ids[9]);
    }

    #[test]
    fn machine_prompt_filter_and_wire_header_stripper() {
        assert!(is_internal_bridge_machine_prompt(
            "",
            "",
            "[Bridge Governance v4.0.1 | Slot: Neon | Role: Executor]\n..."
        ));
        assert!(is_internal_bridge_machine_prompt(
            "",
            "",
            "[KIỂM THỬ NGHIỆM THU THỰC TẾ — TASK-20261223-2244-98B9]\nBạn là Carbon..."
        ));
        assert!(!is_internal_bridge_machine_prompt(
            "",
            "",
            "hãy kiểm tra giúp tôi lỗi nút lưu"
        ));

        let wrapped = "[VAI TRÒ: CARBON COORDINATOR — CHỈ ĐỌC]\nHướng dẫn.\n\n\
            [BÀN GIAO NGỮ CẢNH ĐIỀU PHỐI (Codex → Carbon) — MỘT LẦN KHI TIẾP QUẢN]:\n- cũ\n[KẾT THÚC BÀN GIAO]\n\n\
            [SỔ NGỮ CẢNH CHUNG DỰ ÁN]\n- khảo sát\n[KẾT THÚC NGỮ CẢNH KẾ THỪA]\n\n\
            [ĐÍNH KÈM ẢNH TỪ NGƯỜI DÙNG (1 ảnh lưu trong workspace)]:\n- .bridge/chat_uploads/img_1.jpg\n[KẾT THÚC ĐÍNH KÈM ẢNH]\n\n\
            [CHẾ ĐỘ: Khảo sát — CHỈ ĐỌC]\n\n\
            Câu hỏi thật của người dùng";
        assert_eq!(
            clean_visible_user_message_body(wrapped),
            "Câu hỏi thật của người dùng"
        );
    }

    #[test]
    fn codex_and_agy_multimodal_payload_builders() {
        let paths: Vec<String> = (0..12).map(|i| format!("C:/tmp/img_{}.png", i)).collect();
        let codex_items = build_codex_turn_input("phân tích ảnh", &paths);
        assert_eq!(codex_items.len(), 11);
        assert_eq!(codex_items[0]["type"], "localImage");
        assert_eq!(codex_items[0]["path"], "C:/tmp/img_0.png");
        assert_eq!(codex_items[10]["type"], "text");
        assert_eq!(codex_items[10]["text"], "phân tích ảnh");

        let tmp_dir =
            std::env::temp_dir().join(format!("bridge_img_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let img_path = tmp_dir.join("tiny.png");
        let png_bytes = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        std::fs::write(&img_path, png_bytes).unwrap();
        let blocks = build_agy_prompt_blocks(
            "xem ảnh",
            &[("image/png".to_string(), img_path.to_string_lossy().to_string())],
        )
        .unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "image");
        assert_eq!(blocks[0]["mimeType"], "image/png");
        assert_eq!(
            blocks[0]["data"],
            crate::mobile_sync::ws::base64_encode(&png_bytes)
        );
        assert_eq!(blocks[1]["type"], "text");
        assert_eq!(blocks[1]["text"], "xem ảnh");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
