//! Bracketed-paste wrapping for text sent to a pane.

const START: &str = "\x1b[200~";
const END: &str = "\x1b[201~";

/// Bytes to send for a paste. In bracketed mode, embedded markers are stripped
/// (repeatedly, so fragments cannot rebuild one) before wrapping. Otherwise each
/// line break is sent as Enter (`\r`).
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    if !bracketed {
        return text.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
    }
    let mut clean = text.to_string();
    while clean.contains(START) || clean.contains(END) {
        clean = clean.replace(START, "").replace(END, "");
    }
    format!("{START}{clean}{END}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbracketed_unchanged() {
        assert_eq!(paste_bytes("a\x1b[201~b", false), b"a\x1b[201~b");
    }

    #[test]
    fn bracketed_wraps() {
        assert_eq!(paste_bytes("hi", true), b"\x1b[200~hi\x1b[201~");
    }

    #[test]
    fn end_marker_removed() {
        assert_eq!(paste_bytes("a\x1b[201~b", true), b"\x1b[200~ab\x1b[201~");
    }

    #[test]
    fn start_marker_removed() {
        assert_eq!(paste_bytes("a\x1b[200~b", true), b"\x1b[200~ab\x1b[201~");
    }

    #[test]
    fn fragment_cannot_rebuild_marker() {
        assert_eq!(
            paste_bytes("\x1b[2\x1b[201~01~", true),
            b"\x1b[200~\x1b[201~"
        );
    }

    #[test]
    fn empty_bracketed() {
        assert_eq!(paste_bytes("", true), b"\x1b[200~\x1b[201~");
    }
}
