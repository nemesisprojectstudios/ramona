//! Interactive line editing for `ramona -C`: raw-mode terminal input with
//! command history (up/down), cursor movement (left/right/home/end),
//! character and word deletion (backspace, ctrl+backspace/ctrl+w) and
//! ctrl/alt+left/right word jumps on unix terminals. Falls back to plain
//! buffered `read_line` when stdin is not a terminal or on other platforms.

#[cfg(unix)]
mod unix {
    use std::io::Read;
    use std::os::fd::FromRawFd;
    use std::{fs::File, mem::ManuallyDrop};

    const STDIN: i32 = 0;
    const TCSANOW: i32 = 0;
    const ICANON: u32 = 0x2;
    const ECHO: u32 = 0x8;
    const ISIG: u32 = 0x1;
    const IEXTEN: u32 = 0x8000;
    const VMIN: usize = 6;
    const VTIME: usize = 5;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Termios {
        c_iflag: u32,
        c_oflag: u32,
        c_cflag: u32,
        c_lflag: u32,
        c_line: u8,
        c_cc: [u8; 32],
        c_ispeed: u32,
        c_ospeed: u32,
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    extern "C" {
        fn tcgetattr(fd: i32, t: *mut Termios) -> i32;
        fn tcsetattr(fd: i32, act: i32, t: *const Termios) -> i32;
        fn isatty(fd: i32) -> i32;
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }

    fn stdin_is_tty() -> bool {
        unsafe { isatty(STDIN) == 1 }
    }

    /// True when stdin has bytes ready within `ms` milliseconds.
    fn stdin_ready(ms: i32) -> bool {
        let mut fds = PollFd {
            fd: STDIN,
            events: 1,
            revents: 0,
        };
        unsafe { poll(&mut fds, 1, ms) > 0 && (fds.revents & 1) != 0 }
    }

    /// Byte-level input for key decoding. The tty source reads the file
    /// descriptor directly (raw `read`, no buffering) so that `poll` on the
    /// same fd stays authoritative — a buffered reader would swallow whole
    /// escape sequences on the first 1-byte read and break arrow keys.
    trait ByteSource {
        fn read_byte(&mut self) -> Option<u8>;
        fn ready(&mut self, ms: i32) -> bool;
    }

    struct TtySource {
        /// Raw fd 0 without std's buffering (ManuallyDrop: we do not own
        /// the descriptor).
        file: ManuallyDrop<File>,
    }

    impl TtySource {
        fn new() -> TtySource {
            TtySource {
                file: ManuallyDrop::new(unsafe { File::from_raw_fd(STDIN) }),
            }
        }
    }

    impl ByteSource for TtySource {
        fn read_byte(&mut self) -> Option<u8> {
            let mut b = 0u8;
            match self.file.read(std::slice::from_mut(&mut b)) {
                Ok(1) => Some(b),
                _ => None,
            }
        }

        fn ready(&mut self, ms: i32) -> bool {
            stdin_ready(ms)
        }
    }

    /// Restores the original terminal attributes on drop.
    struct RawGuard {
        saved: Termios,
    }

    impl RawGuard {
        fn new() -> Option<RawGuard> {
            let mut t = Termios {
                c_iflag: 0,
                c_oflag: 0,
                c_cflag: 0,
                c_lflag: 0,
                c_line: 0,
                c_cc: [0; 32],
                c_ispeed: 0,
                c_ospeed: 0,
            };
            if unsafe { tcgetattr(STDIN, &mut t) } != 0 {
                return None;
            }
            let saved = t;
            t.c_lflag &= !(ICANON | ECHO | ISIG | IEXTEN);
            t.c_cc[VMIN] = 1;
            t.c_cc[VTIME] = 0;
            if unsafe { tcsetattr(STDIN, TCSANOW, &t) } != 0 {
                return None;
            }
            Some(RawGuard { saved })
        }
    }

    impl Drop for RawGuard {
        fn drop(&mut self) {
            unsafe { tcsetattr(STDIN, TCSANOW, &self.saved) };
        }
    }

    #[derive(Debug, PartialEq, Eq, Clone)]
    pub enum Key {
        Char(char),
        Enter,
        Backspace,
        DeleteWord,
        Delete,
        Left,
        Right,
        WordLeft,
        WordRight,
        Home,
        End,
        Up,
        Down,
        Esc,
        CtrlC,
        CtrlD,
        Ignore,
    }

    /// Decodes the front of `buf` into a key. Returns the key and how many
    /// bytes were consumed. `(None, 0)` means "incomplete escape sequence,
    /// feed more bytes".
    pub fn decode(buf: &[u8]) -> (Option<Key>, usize) {
        if buf.is_empty() {
            return (None, 0);
        }
        let b = buf[0];
        match b {
            b'\r' | b'\n' => (Some(Key::Enter), 1),
            0x7f => (Some(Key::Backspace), 1),
            0x08 | 0x17 => (Some(Key::DeleteWord), 1),
            0x03 => (Some(Key::CtrlC), 1),
            0x04 => (Some(Key::CtrlD), 1),
            0x1b => {
                if buf.len() == 1 {
                    return (None, 0);
                }
                match buf[1] {
                    0x7f | 0x08 => (Some(Key::DeleteWord), 2),
                    b'[' | b'O' => decode_csi(buf),
                    _ => (Some(Key::Esc), 1),
                }
            }
            0x00..=0x1f => (Some(Key::Ignore), 1),
            _ => {
                let len = utf8_len(b);
                if buf.len() < len {
                    return (Some(Key::Ignore), 1);
                }
                match std::str::from_utf8(&buf[..len]) {
                    Ok(s) => s
                        .chars()
                        .next()
                        .map_or((Some(Key::Ignore), len), |c| (Some(Key::Char(c)), len)),
                    Err(_) => (Some(Key::Ignore), 1),
                }
            }
        }
    }

    /// `ESC [ <params> <final>` cursor and editing keys. The parameter
    /// list is split on `;` so modified sequences like `ESC [ 1 ; 5 D`
    /// (ctrl+left) are consumed whole instead of leaking `5D` into the
    /// input as literal characters.
    fn decode_csi(buf: &[u8]) -> (Option<Key>, usize) {
        let mut i = 2;
        while i < buf.len() && (buf[i].is_ascii_digit() || buf[i] == b';') {
            i += 1;
        }
        if i >= buf.len() {
            return (None, 0);
        }
        let raw = std::str::from_utf8(&buf[2..i]).unwrap_or("");
        let mut params = raw.split(';').map(|p| p.parse::<u32>().unwrap_or(0));
        let first = params.next().unwrap_or(0);
        let modifier = params.next().unwrap_or(0);
        let key = match (buf[i], modifier, first) {
            (b'A', 0, 0..=1) => Key::Up,
            (b'B', 0, 0..=1) => Key::Down,
            (b'C', 0, 0..=1) => Key::Right,
            (b'D', 0, 0..=1) => Key::Left,
            (b'C', 3, _) | (b'C', 5, _) => Key::WordRight,
            (b'D', 3, _) | (b'D', 5, _) => Key::WordLeft,
            // urxvt encodes the modifier as the single first parameter
            // (5 = ctrl, 3 = alt): ctrl+left is `ESC [ 5 D` there.
            (b'C', 0, 3) | (b'C', 0, 5) => Key::WordRight,
            (b'D', 0, 3) | (b'D', 0, 5) => Key::WordLeft,
            (b'H', 0, _) | (b'~', 0, 1) => Key::Home,
            (b'F', 0, _) | (b'~', 0, 4) => Key::End,
            (b'~', 0, 3) => Key::Delete,
            _ => Key::Ignore,
        };
        (Some(key), i + 1)
    }

    fn utf8_len(lead: u8) -> usize {
        match lead {
            0x00..=0x7f => 1,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => 1,
        }
    }

    /// Reads one key, assembling escape sequences as they arrive.
    fn read_key(src: &mut dyn ByteSource) -> Option<Key> {
        let first = src.read_byte()?;
        let mut buf = [0u8; 16];
        buf[0] = first;
        let mut len = 1;
        loop {
            let (key, used) = decode(&buf[..len]);
            if used > 0 {
                return Some(key.unwrap_or(Key::Ignore));
            }
            if len >= buf.len() || !src.ready(25) {
                return Some(Key::Esc);
            }
            let Some(b) = src.read_byte() else {
                return Some(Key::Esc);
            };
            buf[len] = b;
            len += 1;
        }
    }

    /// Single-line editor state. The cursor is a char index into `buf`.
    struct Editor {
        buf: String,
        cursor: usize,
    }

    impl Editor {
        fn new() -> Editor {
            Editor {
                buf: String::new(),
                cursor: 0,
            }
        }

        fn chars(&self) -> usize {
            self.buf.chars().count()
        }

        fn set(&mut self, text: &str) {
            self.buf = text.to_string();
            self.cursor = self.chars();
        }

        fn clear(&mut self) {
            self.buf.clear();
            self.cursor = 0;
        }

        fn byte_index(&self, char_idx: usize) -> usize {
            self.buf
                .char_indices()
                .nth(char_idx)
                .map(|(i, _)| i)
                .unwrap_or(self.buf.len())
        }

        fn insert(&mut self, c: char) {
            let at = self.byte_index(self.cursor);
            self.buf.insert(at, c);
            self.cursor += 1;
        }

        fn remove_before(&mut self) {
            if self.cursor == 0 {
                return;
            }
            let at = self.byte_index(self.cursor - 1);
            self.buf.remove(at);
            self.cursor -= 1;
        }

        fn backspace(&mut self) {
            self.remove_before();
        }

        fn delete(&mut self) {
            if self.cursor < self.chars() {
                self.cursor += 1;
                self.remove_before();
            }
        }

        /// Ctrl+backspace / ctrl+w: delete the word left of the cursor.
        fn word_backspace(&mut self) {
            while self.cursor > 0 && self.prev_char().is_some_and(char::is_whitespace) {
                self.remove_before();
            }
            while self.cursor > 0 && !self.prev_char().is_some_and(char::is_whitespace) {
                self.remove_before();
            }
        }

        fn prev_char(&self) -> Option<char> {
            let at = self.byte_index(self.cursor);
            self.buf[..at].chars().last()
        }

        fn char_at(&self, idx: usize) -> Option<char> {
            let at = self.byte_index(idx);
            self.buf[at..].chars().next()
        }

        fn left(&mut self) {
            self.cursor = self.cursor.saturating_sub(1);
        }

        fn right(&mut self) {
            if self.cursor < self.chars() {
                self.cursor += 1;
            }
        }

        fn word_left(&mut self) {
            while self.cursor > 0 && self.prev_char().is_some_and(char::is_whitespace) {
                self.cursor -= 1;
            }
            while self.cursor > 0 && !self.prev_char().is_some_and(char::is_whitespace) {
                self.cursor -= 1;
            }
        }

        fn word_right(&mut self) {
            let n = self.chars();
            while self.cursor < n && self.char_at(self.cursor).is_some_and(char::is_whitespace) {
                self.cursor += 1;
            }
            while self.cursor < n && !self.char_at(self.cursor).is_some_and(char::is_whitespace) {
                self.cursor += 1;
            }
        }

        fn home(&mut self) {
            self.cursor = 0;
        }

        fn end(&mut self) {
            self.cursor = self.chars();
        }
    }

    /// One step of history navigation. `idx` is `None` when the user is not
    /// browsing history; `stash` holds the not-yet-submitted line.
    fn history_step(
        ed: &mut Editor,
        up: bool,
        history: &[String],
        idx: &mut Option<usize>,
        stash: &mut String,
    ) {
        if history.is_empty() {
            return;
        }
        if up {
            let mut i = idx.unwrap_or(history.len());
            if i == 0 {
                return;
            }
            if idx.is_none() {
                *stash = ed.buf.clone();
            }
            i -= 1;
            ed.set(&history[i]);
            *idx = Some(i);
        } else if let Some(i) = *idx {
            if i + 1 < history.len() {
                ed.set(&history[i + 1]);
                *idx = Some(i + 1);
            } else {
                let text = std::mem::take(stash);
                ed.set(&text);
                *idx = None;
            }
        }
    }

    fn redraw(prompt: &str, ed: &Editor) {
        let mut out = format!("\r\x1b[K{prompt}{}", ed.buf);
        let remaining = ed.chars() - ed.cursor;
        if remaining > 0 {
            out.push_str(&format!("\x1b[{remaining}D"));
        }
        print!("{out}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }

    /// Reads one edited line. `None` means EOF / ctrl+D on an empty line.
    pub fn read_line(prompt: &str, history: &mut Vec<String>) -> Option<String> {
        if !stdin_is_tty() {
            return read_line_plain(prompt);
        }
        let _guard = RawGuard::new()?;
        let mut ed = Editor::new();
        let mut idx: Option<usize> = None;
        let mut stash = String::new();
        redraw(prompt, &ed);
        loop {
            match read_key(&mut TtySource::new()) {
                None => {
                    println!();
                    return None;
                }
                Some(Key::Enter) => {
                    let line = std::mem::take(&mut ed.buf);
                    println!();
                    if !line.trim().is_empty() && history.last() != Some(&line) {
                        history.push(line.clone());
                    }
                    return Some(line);
                }
                Some(Key::CtrlD) => {
                    if ed.buf.is_empty() {
                        println!();
                        return None;
                    }
                    ed.delete();
                }
                Some(Key::CtrlC) => ed.clear(),
                Some(Key::Esc) => ed.clear(),
                Some(Key::Char(c)) => ed.insert(c),
                Some(Key::Backspace) => ed.backspace(),
                Some(Key::DeleteWord) => ed.word_backspace(),
                Some(Key::Delete) => ed.delete(),
                Some(Key::Left) => ed.left(),
                Some(Key::Right) => ed.right(),
                Some(Key::WordLeft) => ed.word_left(),
                Some(Key::WordRight) => ed.word_right(),
                Some(Key::Home) => ed.home(),
                Some(Key::End) => ed.end(),
                Some(Key::Up) => history_step(&mut ed, true, history, &mut idx, &mut stash),
                Some(Key::Down) => history_step(&mut ed, false, history, &mut idx, &mut stash),
                Some(Key::Ignore) => {}
            }
            redraw(prompt, &ed);
        }
    }

    fn read_line_plain(prompt: &str) -> Option<String> {
        if stdin_is_tty() {
            print!("{prompt}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches(['\n', '\r']).to_string()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn key(bytes: &[u8]) -> Key {
            decode(bytes).0.unwrap()
        }

        #[test]
        fn decodes_simple_keys() {
            assert_eq!(key(b"a"), Key::Char('a'));
            assert_eq!(key(b"\r"), Key::Enter);
            assert_eq!(key(b"\x7f"), Key::Backspace);
            assert_eq!(key(b"\x08"), Key::DeleteWord);
            assert_eq!(key(b"\x17"), Key::DeleteWord);
            assert_eq!(key(b"\x03"), Key::CtrlC);
            assert_eq!(key(b"\x04"), Key::CtrlD);
        }

        #[test]
        fn decodes_escape_sequences() {
            assert_eq!(key(b"\x1b[A"), Key::Up);
            assert_eq!(key(b"\x1b[B"), Key::Down);
            assert_eq!(key(b"\x1b[C"), Key::Right);
            assert_eq!(key(b"\x1b[D"), Key::Left);
            assert_eq!(key(b"\x1b[H"), Key::Home);
            assert_eq!(key(b"\x1b[F"), Key::End);
            assert_eq!(key(b"\x1bOA"), Key::Up);
            assert_eq!(key(b"\x1b[1~"), Key::Home);
            assert_eq!(key(b"\x1b[4~"), Key::End);
            assert_eq!(key(b"\x1b[3~"), Key::Delete);
            assert_eq!(key(b"\x1b[5~"), Key::Ignore);
            assert_eq!(decode(b"\x1b[1").1, 0);
            assert_eq!(decode(b"\x1b[").1, 0);
            assert_eq!(decode(b"\x1b").1, 0);
            assert_eq!(key(b"\x1b\x7f"), Key::DeleteWord);
            assert_eq!(key(b"\x1bx"), Key::Esc);
        }

        #[test]
        fn decodes_modifier_sequences() {
            assert_eq!(key(b"\x1b[1;5D"), Key::WordLeft);
            assert_eq!(key(b"\x1b[1;5C"), Key::WordRight);
            assert_eq!(key(b"\x1b[1;3D"), Key::WordLeft);
            assert_eq!(key(b"\x1b[1;3C"), Key::WordRight);
            assert_eq!(key(b"\x1b[5D"), Key::WordLeft);
            assert_eq!(key(b"\x1b[5C"), Key::WordRight);
            assert_eq!(key(b"\x1b[3D"), Key::WordLeft);
            assert_eq!(key(b"\x1b[3C"), Key::WordRight);
            assert_eq!(key(b"\x1b[5A"), Key::Ignore);
            assert_eq!(key(b"\x1b[5B"), Key::Ignore);
            assert_eq!(key(b"\x1b[2D"), Key::Ignore);
            assert_eq!(key(b"\x1b[1;5A"), Key::Ignore);
            assert_eq!(key(b"\x1b[1;5B"), Key::Ignore);
            assert_eq!(key(b"\x1b[1;2D"), Key::Ignore);
            assert_eq!(decode(b"\x1b[1;5A").1, 6);
            assert_eq!(decode(b"\x1b[1;5C").1, 6);
        }

        #[test]
        fn editor_word_jumps() {
            let mut ed = Editor::new();
            ed.set("peek 0x100 u8");
            ed.home();
            ed.word_right();
            assert_eq!(ed.cursor, 4);
            ed.word_right();
            assert_eq!(ed.cursor, 10);
            ed.word_right();
            assert_eq!(ed.cursor, 13);
            ed.word_right();
            assert_eq!(ed.cursor, 13);
            ed.word_left();
            assert_eq!(ed.cursor, 11);
            ed.word_left();
            assert_eq!(ed.cursor, 5);
            ed.word_left();
            assert_eq!(ed.cursor, 0);
            ed.word_left();
            assert_eq!(ed.cursor, 0);
        }

        #[test]
        fn decodes_utf8() {
            assert_eq!(key("é".as_bytes()), Key::Char('é'));
            assert_eq!(key("ß".as_bytes()), Key::Char('ß'));
        }

        #[test]
        fn editor_word_backspace() {
            let mut ed = Editor::new();
            ed.set("peek 0x100 u8");
            ed.word_backspace();
            assert_eq!(ed.buf, "peek 0x100 ");
            ed.word_backspace();
            assert_eq!(ed.buf, "peek ");
            ed.word_backspace();
            assert_eq!(ed.buf, "");
            ed.word_backspace();
            assert_eq!(ed.buf, "");
        }

        #[test]
        fn editor_cursor_movement() {
            let mut ed = Editor::new();
            ed.set("abc");
            ed.left();
            ed.insert('X');
            assert_eq!(ed.buf, "abXc");
            ed.home();
            ed.insert('<');
            assert_eq!(ed.buf, "<abXc");
            ed.end();
            ed.insert('>');
            assert_eq!(ed.buf, "<abXc>");
            ed.delete();
            assert_eq!(ed.buf, "<abXc>");
            ed.left();
            ed.delete();
            assert_eq!(ed.buf, "<abXc");
            ed.backspace();
            assert_eq!(ed.buf, "<abX");
        }

        #[test]
        fn read_key_assembles_escape_sequences() {
            struct Fake {
                bytes: Vec<u8>,
            }
            impl ByteSource for Fake {
                fn read_byte(&mut self) -> Option<u8> {
                    if self.bytes.is_empty() {
                        None
                    } else {
                        Some(self.bytes.remove(0))
                    }
                }
                fn ready(&mut self, _ms: i32) -> bool {
                    !self.bytes.is_empty()
                }
            }
            let mut src = Fake {
                bytes: b"\x1b[A".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::Up));
            let mut src = Fake {
                bytes: b"\x1b[D".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::Left));
            let mut src = Fake {
                bytes: b"\x1b[3~".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::Delete));
            let mut src = Fake {
                bytes: b"\x1b[1;5D".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::WordLeft));
            let mut src = Fake {
                bytes: b"\x1b[1;5C".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::WordRight));
            let mut src = Fake {
                bytes: b"\x08".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::DeleteWord));
            let mut src = Fake {
                bytes: b"\x1b".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::Esc));
            let mut src = Fake {
                bytes: b"\x1b[".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::Esc));
            let mut src = Fake {
                bytes: b"a\x1b[B".to_vec(),
            };
            assert_eq!(read_key(&mut src), Some(Key::Char('a')));
            assert_eq!(read_key(&mut src), Some(Key::Down));
        }

        #[test]
        fn history_cycles() {
            let hist = vec!["list".to_string(), "attach 42".to_string()];
            let mut ed = Editor::new();
            ed.set("partial");
            let mut idx = None;
            let mut stash = String::new();
            history_step(&mut ed, true, &hist, &mut idx, &mut stash);
            assert_eq!(ed.buf, "attach 42");
            history_step(&mut ed, true, &hist, &mut idx, &mut stash);
            assert_eq!(ed.buf, "list");
            history_step(&mut ed, true, &hist, &mut idx, &mut stash);
            assert_eq!(ed.buf, "list");
            history_step(&mut ed, false, &hist, &mut idx, &mut stash);
            assert_eq!(ed.buf, "attach 42");
            history_step(&mut ed, false, &hist, &mut idx, &mut stash);
            assert_eq!(ed.buf, "partial");
            assert_eq!(idx, None);
        }
    }
}

#[cfg(unix)]
pub use unix::read_line;

#[cfg(not(unix))]
pub fn read_line(prompt: &str, _history: &mut Vec<String>) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end_matches(['\n', '\r']).to_string()),
    }
}
