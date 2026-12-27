//! What happens on a server, written down while it happens and handed over when it is over. The files belong to the agent,
//! so the person who is being recorded can't get at them. The format is asciicast 2, which other players read too.

use super::ssh::Visitor;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use pintu_core::proto::{valid_recording_key, Recorded};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Notify;

/// Room for a burst of output, and how much comes back every second. Eight hours of it stay below `MAX_RECORDING`.
const BURST: f64 = 4.0 * 1024.0 * 1024.0;
const REFILL: f64 = 1024.0;
/// How much text one line of a recording has at most. Far more can come in at once.
const PIECE: usize = 16 * 1024;

/// The recordings that this agent still has.
pub struct Shelf {
    dir: PathBuf,
    running: Mutex<HashSet<String>>,
    /// There is something new to hand over.
    pub finished: Notify,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Someone at a keyboard.
    Terminal,
    /// One command, or a script that comes in, without a terminal.
    Command,
    /// Files going back and forth with sftp, which scp uses too.
    Files,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Terminal => "terminal",
            Kind::Command => "command",
            Kind::Files => "files",
        }
    }
}

/// What starts now.
pub struct About {
    pub kind: Kind,
    pub command: String,
    pub term: String,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Serialize, Deserialize)]
struct Header {
    version: u32,
    width: u32,
    height: u32,
    timestamp: i64,
    title: String,
    command: String,
    env: std::collections::BTreeMap<String, String>,
    pintu: Extra,
}
#[derive(Serialize, Deserialize)]
struct Extra {
    access: i64,
    who: String,
    kind: String,
    began_ms: i64,
}

impl Shelf {
    pub fn new(state: &Path) -> Arc<Shelf> {
        Arc::new(Shelf { dir: state.join("recordings"), running: Default::default(), finished: Notify::new() })
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.cast"))
    }

    pub fn begin(self: &Arc<Self>, access: i64, resource: &str, who: &Visitor, about: About) -> Result<Tape> {
        let key = format!("{access}-{}", hex::encode(pintu_core::random_bytes::<8>()));
        let began_ms = pintu_core::now_ms();
        let header = Header {
            version: 2,
            width: about.cols,
            height: about.rows,
            timestamp: began_ms / 1000,
            title: format!("{} on {resource}", who.level),
            command: about.command,
            env: if about.term.is_empty() { Default::default() } else { [("TERM".to_string(), about.term)].into() },
            pintu: Extra { access, who: who.email.clone(), kind: about.kind.as_str().into(), began_ms },
        };
        // Before the file is there, so nobody takes it for a finished one.
        self.running.lock().insert(key.clone());
        let begun = (|| {
            super::journal::write_private(&self.path(&key), format!("{}\n", serde_json::to_string(&header)?).as_bytes())?;
            std::fs::OpenOptions::new().append(true).open(self.path(&key)).context("can't write the recording")
        })();
        match begun {
            Ok(file) => Ok(Tape { shelf: self.clone(), key, file, began: Instant::now(), kind: about.kind, room: BURST, filled: 0.0, left_out: 0, enter: false, binary: [false; 2], halves: Default::default(), exit: String::new() }),
            Err(e) => {
                self.running.lock().remove(&key);
                Err(e)
            }
        }
    }

    /// Everything that is over. Also what a crash cut short, up to where it came.
    pub fn waiting(&self) -> Vec<Recorded> {
        let mut out = vec![];
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(key) = name.strip_suffix(".cast").filter(|k| valid_recording_key(k)) else { continue };
            if self.running.lock().contains(key) {
                continue;
            }
            match look(&self.path(key), key) {
                Ok(r) => out.push(r),
                Err(e) => tracing::warn!("the recording {key} can't be read: {e:#}"),
            }
        }
        out.sort_by_key(|r| r.started_at);
        out
    }

    /// The whole recording, compressed. The server says which one, but only gets what is here for it.
    pub fn packed(&self, key: &str) -> Result<Vec<u8>> {
        anyhow::ensure!(valid_recording_key(key) && !self.running.lock().contains(key), "there is no such recording");
        let mut all = std::fs::read(self.path(key)).context("there is no such recording")?;
        // A crash can leave half a line.
        all.truncate(all.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1));
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&all)?;
        Ok(z.finish()?)
    }

    /// The server has it now.
    pub fn remove(&self, key: &str) {
        if valid_recording_key(key) && !self.running.lock().contains(key) {
            let _ = std::fs::remove_file(self.path(key));
        }
    }
}

/// The first line says what it is, and the last one when it ended and how.
fn look(path: &Path, key: &str) -> Result<Recorded> {
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let mut first = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(&f), &mut first)?;
    let h: Header = serde_json::from_str(&first)?;
    // Longer than the last line and half of one after it can be, also when every byte is written as six.
    let tail = size.min(256 * 1024);
    f.seek(SeekFrom::End(-(tail as i64)))?;
    let mut end = vec![];
    f.read_to_end(&mut end)?;
    let last = end.split(|b| *b == b'\n').rev().find_map(|l| serde_json::from_slice::<(f64, String, String)>(l).ok());
    let (after, exit) = last.map_or((0.0, None), |(t, code, text)| (t, if code == "x" { text.parse().ok() } else { None }));
    Ok(Recorded { access: h.pintu.access, key: key.into(), kind: h.pintu.kind, command: h.command.chars().take(500).collect(), started_at: h.pintu.began_ms, ended_at: h.pintu.began_ms + (after * 1000.0) as i64, exit })
}

/// Text that comes in pieces, where a piece can end in the middle of a letter.
#[derive(Default)]
struct Half(Vec<u8>);

impl Half {
    fn text(&mut self, data: &[u8]) -> String {
        self.0.extend_from_slice(data);
        let (mut out, mut at) = (String::with_capacity(self.0.len()), 0);
        loop {
            let rest = &self.0[at..];
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    at = self.0.len();
                    break;
                }
                Err(e) => {
                    out.push_str(std::str::from_utf8(&rest[..e.valid_up_to()]).unwrap_or_default());
                    at += e.valid_up_to();
                    let Some(bad) = e.error_len() else { break };
                    out.push('\u{fffd}');
                    at += bad;
                }
            }
        }
        self.0.drain(..at);
        out
    }
}

/// Where something came from.
#[derive(Clone, Copy)]
pub enum Side {
    Out = 0,
    Err = 1,
}

/// One recording that is being made. It ends when this goes away, however that happens.
pub struct Tape {
    shelf: Arc<Shelf>,
    key: String,
    file: std::fs::File,
    began: Instant,
    kind: Kind,
    /// How much may still be written now, and when it was counted last.
    room: f64,
    filled: f64,
    left_out: u64,
    /// Enter was pressed, and what it did is not on the screen yet.
    enter: bool,
    /// What came in, and what went out.
    binary: [bool; 2],
    halves: [Half; 3],
    /// How it ended. Output can still follow, so this is written last.
    exit: String,
}

impl Tape {
    fn line(&self, code: &str, text: &str) -> Result<String> {
        let t = self.began.elapsed().as_millis() as f64 / 1000.0;
        Ok(serde_json::to_string(&(t, code, text))? + "\n")
    }

    fn put(&mut self, code: &str, mut text: &str) -> Result<()> {
        while !text.is_empty() {
            let (piece, rest) = text.split_at(text.floor_char_boundary(PIECE));
            self.put_piece(code, piece)?;
            text = rest;
        }
        Ok(())
    }

    /// Writes one event if there is room. Someone who floods the screen loses the middle of the flood, not what follows.
    fn put_piece(&mut self, code: &str, text: &str) -> Result<()> {
        let now = self.began.elapsed().as_secs_f64();
        self.room = (self.room + (now - self.filled) * REFILL).min(BURST);
        self.filled = now;
        let mut lines = self.line(code, text)?;
        if self.left_out > 0 {
            lines = self.line("o", &format!("\r\n[pintu: {} left out here, too much at once]\r\n", size(self.left_out)))? + &lines;
        }
        if lines.len() as f64 > self.room {
            self.left_out += text.len() as u64;
            return Ok(());
        }
        self.room -= lines.len() as f64;
        self.left_out = 0;
        self.file.write_all(lines.as_bytes()).context("can't write the recording")
    }

    /// What the server answers, as the person sees it.
    pub fn shown(&mut self, from: Side, data: &[u8]) -> Result<()> {
        if self.kind == Kind::Files || self.skip(1, data)? {
            return Ok(());
        }
        let text = self.halves[from as usize].text(data);
        if self.kind == Kind::Command {
            return self.put("o", &lines(&text));
        }
        // The line that Enter was pressed on is complete right before the next one starts. Marked there, the player can
        // read commands from the screen, and nobody has to keep the keys. Those could be a password.
        if self.enter {
            if let Some(i) = text.find('\n') {
                self.enter = false;
                let i = if text[..i].ends_with('\r') { i - 1 } else { i };
                self.put("o", &text[..i])?;
                self.put("m", "enter")?;
                return self.put("o", &text[i..]);
            }
        }
        self.put("o", &text)
    }

    /// What the person sends. With a terminal, the server shows it, and hides what is secret. Without one, nobody would
    /// ever see what came in, like the script in `ssh web-1 sh < script.sh`.
    pub fn sent(&mut self, data: &[u8]) -> Result<()> {
        match self.kind {
            Kind::Terminal => self.enter |= data.iter().any(|b| matches!(b, b'\r' | b'\n')),
            Kind::Command => {
                if !self.skip(0, data)? {
                    let text = self.halves[2].text(data);
                    self.put("i", &lines(&text))?;
                }
            }
            Kind::Files => {}
        }
        Ok(())
    }

    /// Nobody can read a program or an archive, so only that it was there is kept.
    fn skip(&mut self, way: usize, data: &[u8]) -> Result<bool> {
        if self.kind == Kind::Command && !self.binary[way] && data.contains(&0) {
            self.binary[way] = true;
            self.put("o", &format!("\r\n[pintu: what {} from here on is not text, and not kept]\r\n", if way == 0 { "came in" } else { "went out" }))?;
        }
        Ok(self.binary[way])
    }

    pub fn note(&mut self, text: &str) -> Result<()> {
        self.put("o", &format!("{text}\r\n"))
    }

    pub fn resized(&mut self, cols: u32, rows: u32) -> Result<()> {
        self.put("r", &format!("{cols}x{rows}"))
    }

    pub fn exited(&mut self, how: String) {
        self.exit = how;
    }
}

impl Drop for Tape {
    fn drop(&mut self) {
        if let Err(e) = self.line("x", &self.exit).and_then(|l| Ok(self.file.write_all(l.as_bytes())?)) {
            tracing::error!("the recording {} has no end: {e:#}", self.key);
        }
        self.shelf.running.lock().remove(&self.key);
        self.shelf.finished.notify_one();
    }
}

/// A terminal wants to hear that it should also go back to the left.
fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

pub fn size(n: u64) -> String {
    match n {
        0..1_000 => format!("{n} bytes"),
        1_000..1_000_000 => format!("{:.1} kB", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.1} GB", n as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pintu_core::proto::MAX_RECORDING;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn shelf() -> (Arc<Shelf>, Dir) {
        let dir = std::env::temp_dir().join(format!("pintu-tape-{}", pintu_core::random_token()));
        (Shelf::new(&dir), Dir(dir))
    }
    fn begin(s: &Arc<Shelf>, kind: Kind) -> Tape {
        let who = Visitor { level: "deploy".into(), email: "budi@example.com".into(), ssh_key: String::new() };
        s.begin(7, "web-1", &who, About { kind, command: "uptime".into(), term: "xterm".into(), cols: 80, rows: 24 }).unwrap()
    }
    fn events(s: &Shelf) -> Vec<(String, String)> {
        let mut text = String::new();
        flate2::read::GzDecoder::new(&s.packed(&s.waiting()[0].key).unwrap()[..]).read_to_string(&mut text).unwrap();
        text.lines().skip(1).map(|l| serde_json::from_str::<(f64, String, String)>(l).unwrap()).map(|(_, c, t)| (c, t)).collect()
    }
    fn ev(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn marks_the_line_that_enter_was_pressed_on() {
        let (s, _d) = shelf();
        let mut t = begin(&s, Kind::Terminal);
        t.shown(Side::Out, b"$ ").unwrap();
        t.sent(b"ls\r").unwrap();
        t.shown(Side::Out, b"ls\r\nfile\r\n$ ").unwrap();
        t.sent(b"secret").unwrap();
        t.exited("0".into());
        assert!(s.waiting().is_empty(), "it still runs");
        drop(t);
        assert_eq!(events(&s), ev(&[("o", "$ "), ("o", "ls"), ("m", "enter"), ("o", "\r\nfile\r\n$ "), ("x", "0")]));
        let w = &s.waiting()[0];
        assert_eq!((w.access, w.exit, w.kind.as_str(), w.command.as_str()), (7, Some(0), "terminal", "uptime"));
        s.remove(&w.key);
        assert!(s.waiting().is_empty());
    }

    #[test]
    fn letters_survive_being_cut_in_half() {
        let mut h = Half::default();
        assert_eq!(h.text("a\u{e9}".as_bytes().split_at(2).0), "a");
        assert_eq!(h.text(b"\xa9b\xffc"), "\u{e9}b\u{fffd}c");
        assert_eq!(h.text(b"\xf0\x9f"), "");
        assert_eq!(h.text(b"\x9a\xaa"), "\u{1f6aa}");
    }

    #[test]
    fn as_much_as_fits_is_kept_of_what_comes_at_once() {
        let (s, _d) = shelf();
        let mut t = begin(&s, Kind::Terminal);
        // Three bytes each, so no piece ends exactly between two of them.
        let flood = "\u{20ac}".repeat(3_000_000);
        t.shown(Side::Out, flood.as_bytes()).unwrap();
        std::mem::forget(t); // like after a crash, without an end
        s.running.lock().clear();
        let r = &s.waiting()[0];
        let size = std::fs::metadata(s.path(&r.key)).unwrap().len() as f64;
        assert!(size <= BURST + 2500.0 && size > BURST - 2.0 * PIECE as f64, "{size}");
        assert!(events(&s).iter().all(|(_, x)| x.len() <= PIECE && !x.contains('\u{fffd}')));
        let last = std::fs::read_to_string(s.path(&r.key)).unwrap().lines().last().map(|l| serde_json::from_str::<(f64, String, String)>(l).unwrap().0).unwrap();
        assert_eq!(r.ended_at - r.started_at, (last * 1000.0) as i64);
    }

    #[test]
    fn a_flood_is_cut_but_what_follows_is_kept() {
        let (s, _d) = shelf();
        let mut t = begin(&s, Kind::Terminal);
        // Escape characters take six times their size.
        let flood = vec![0x1b; 32 * 1024];
        for _ in 0..400 {
            t.shown(Side::Out, &flood).unwrap();
        }
        t.room = 2000.0;
        t.shown(Side::Out, b"$ rm -rf /\r\n").unwrap();
        drop(t);
        let e = events(&s);
        assert!(e[e.len() - 3].1.contains("left out here"), "{:?}", e[e.len() - 3]);
        assert_eq!(e[e.len() - 2].1, "$ rm -rf /\r\n");
        let size = std::fs::metadata(s.path(&s.waiting()[0].key)).unwrap().len();
        assert!(size as f64 <= BURST + 2500.0, "{size}");
        assert!(BURST + REFILL * 60.0 * (pintu_core::proto::MAX_ACCESS_MINUTES as f64) < MAX_RECORDING as f64);
    }

    #[test]
    fn without_a_terminal_it_keeps_what_comes_in_but_no_archives() {
        let (s, _d) = shelf();
        let mut t = begin(&s, Kind::Command);
        t.sent(b"rm x\n").unwrap();
        t.shown(Side::Err, b"no x\n").unwrap();
        t.shown(Side::Out, b"PK\0\x03").unwrap();
        t.shown(Side::Out, b"more").unwrap();
        drop(t);
        let e = events(&s);
        assert_eq!(e[..2], ev(&[("i", "rm x\r\n"), ("o", "no x\r\n")])[..]);
        assert!(e.len() == 4 && e[2].1.contains("not text") && e[3] == ("x".into(), String::new()), "{e:?}");
    }

    #[test]
    fn a_crash_loses_half_a_line_at_most() {
        let (s, _d) = shelf();
        drop(begin(&s, Kind::Terminal));
        let key = s.waiting()[0].key.clone();
        let mut f = std::fs::OpenOptions::new().append(true).open(s.path(&key)).unwrap();
        f.write_all(b"[90.5,\"o\",\"$ \"]\n[91.0,\"o\",\"half").unwrap();
        // After a restart nobody remembers that it was running.
        let again = Shelf::new(s.dir.parent().unwrap());
        let w = &again.waiting()[0];
        assert_eq!((w.ended_at - w.started_at, w.exit), (90_500, None));
        assert_eq!(events(&again).last().unwrap().1, "$ ");
        assert!(again.packed("../journal").is_err() && again.packed("7-zz").is_err());
    }
}
