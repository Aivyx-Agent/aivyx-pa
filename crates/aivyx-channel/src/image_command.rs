//! `/image <path> [caption]`: a picture from this machine, sent with a
//! message. Every terminal chat reads the line here.

use std::path::Path;

use aivyx_ipc::protocol::{IpcAttachment, MAX_PAYLOAD_SIZE};

/// The most a picture can weigh and still reach the daemon in one message,
/// base64 and a long caption included.
const MAX_BYTES: u64 = (MAX_PAYLOAD_SIZE as u64 / 4 - 256 * 1024) * 3;

const USAGE: &str = "usage: /image <path> [caption text]";

#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub media_type: &'static str,
    pub data: Vec<u8>,
    /// Empty when only the picture was sent.
    pub caption: String,
}

impl Picture {
    /// The text and the attachment to send it to the daemon with.
    pub fn for_the_daemon(self) -> (String, IpcAttachment) {
        use base64::Engine;
        let data_base64 = base64::engine::general_purpose::STANDARD.encode(self.data);
        (self.caption, IpcAttachment { media_type: self.media_type.into(), data_base64, filename: None })
    }
}

/// Reads the picture a line asks for. `None`: the line is no `/image`.
pub fn read(line: &str) -> Option<Result<Picture, String>> {
    let line = line.trim();
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    if !word.eq_ignore_ascii_case("/image") {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(Err(USAGE.into()));
    }
    let (path, caption) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    Some(load(Path::new(path)).map(|(media_type, data)| Picture { media_type, data, caption: caption.trim().into() }))
}

fn load(path: &Path) -> Result<(&'static str, Vec<u8>), String> {
    let media_type = media_type(path)?;
    let unreadable = |e: std::io::Error| format!("cannot read '{}': {e}", path.display());
    match std::fs::metadata(path).map_err(unreadable)?.len() {
        0 => return Err(format!("file '{}' is empty", path.display())),
        size if size > MAX_BYTES => {
            return Err(format!("'{}' is too large: a picture can be up to 12 MB", path.display()));
        }
        _ => {}
    }
    Ok((media_type, std::fs::read(path).map_err(unreadable)?))
}

fn media_type(path: &Path) -> Result<&'static str, String> {
    let extension = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png") => Ok("image/png"),
        Some("jpg" | "jpeg") => Ok("image/jpeg"),
        Some("gif") => Ok("image/gif"),
        Some("webp") => Ok("image/webp"),
        Some(other) => Err(format!(
            "unsupported image extension '.{other}' — expected png, jpg, jpeg, gif, or webp"
        )),
        None => Err(format!("cannot detect image type: '{}' has no file extension", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_read_with_its_caption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.PNG");
        std::fs::write(&path, b"png").unwrap();
        let path = path.display();
        let picture = |caption: &str| Some(Ok(Picture { media_type: "image/png", data: b"png".into(), caption: caption.into() }));
        assert_eq!(read(&format!("/image {path}")), picture(""));
        assert_eq!(read(&format!("  /Image   {path}  what is this?  ")), picture("what is this?"));
    }

    #[test]
    fn other_lines_are_left_alone() {
        for line in ["hello", "/images a.png", "/help", "look at /image a.png", ""] {
            assert_eq!(read(line), None, "{line}");
        }
    }

    #[test]
    fn what_is_wrong_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).display().to_string();
        std::fs::write(at("a.txt"), b"x").unwrap();
        std::fs::write(at("empty.png"), b"").unwrap();
        std::fs::File::create(at("big.png")).unwrap().set_len(MAX_BYTES + 1).unwrap();
        for (line, said) in [
            ("/image".to_string(), "usage"),
            (format!("/image {}", at("a.txt")), "unsupported image extension '.txt'"),
            (format!("/image {}", at("gone.png")), "cannot read"),
            (format!("/image {}", at("empty.png")), "is empty"),
            (format!("/image {}", at("big.png")), "12 MB"),
        ] {
            let told = read(&line).expect(&line).expect_err(&line);
            assert!(told.contains(said), "{line}: {told}");
        }
    }

    #[test]
    fn the_largest_picture_fits_in_a_message_to_the_daemon() {
        let picture = Picture { media_type: "image/png", data: vec![7; MAX_BYTES as usize], caption: "c".repeat(100_000) };
        let (text, attachment) = picture.for_the_daemon();
        let message = aivyx_ipc::protocol::FrontendMessage::SubmitInput {
            session_id: "s".repeat(64),
            text,
            mission_id: None,
            attachments: vec![attachment],
            headless: false,
        };
        assert!(aivyx_ipc::protocol::encode_frame(&message).is_ok());
    }
}
