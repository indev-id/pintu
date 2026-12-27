//! Reads along with sftp and says in plain words which files were touched. What is in them is never kept.

use anyhow::{ensure, Result};
use std::collections::HashMap;

/// Longer than any name can be. The rest of a packet is the content of a file.
const KEEP: usize = 16 * 1024;
/// What an sftp server takes at most.
const LONGEST: usize = 256 * 1024 + 1024;
/// How many questions can be open at once. sshd lets nobody go this far.
const OPEN: usize = 4096;

#[derive(Default)]
struct Packets {
    head: Vec<u8>,
    /// How much of the packet is still to come, after its length was read.
    left: Option<usize>,
}

impl Packets {
    /// The beginning of every packet that is complete now.
    fn feed(&mut self, mut data: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        while !data.is_empty() {
            match &mut self.left {
                None => {
                    let n = (4 - self.head.len()).min(data.len());
                    self.head.extend_from_slice(&data[..n]);
                    data = &data[n..];
                    if let Ok(len) = <[u8; 4]>::try_from(&self.head[..]) {
                        let len = u32::from_be_bytes(len) as usize;
                        ensure!((1..=LONGEST).contains(&len), "this is not sftp");
                        self.left = Some(len);
                        self.head.clear();
                    }
                }
                Some(left) => {
                    let n = (*left).min(data.len());
                    let keep = n.min(KEEP - self.head.len());
                    self.head.extend_from_slice(&data[..keep]);
                    *left -= n;
                    data = &data[n..];
                    if *left == 0 {
                        self.left = None;
                        out.push(std::mem::take(&mut self.head));
                    }
                }
            }
        }
        Ok(out)
    }
}

struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn number(&mut self) -> Option<u32> {
        let (n, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_be_bytes(*n))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.number()? as usize;
        let (t, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        // One line each, so a name can't pretend to be more than that.
        Some(String::from_utf8_lossy(t).chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).collect())
    }
}

#[derive(Default)]
pub struct Sftp {
    asked: Packets,
    answered: Packets,
    greeted: bool,
    open: HashMap<u32, String>,
}

impl Sftp {
    /// From the person. Gives the lines to write down before it goes on.
    pub fn asks(&mut self, data: &[u8]) -> Result<Vec<String>> {
        let mut out = vec![];
        for p in self.asked.feed(data)? {
            if !std::mem::replace(&mut self.greeted, true) {
                ensure!(p[0] == 1, "this is not sftp");
                continue;
            }
            let mut f = Fields(&p[1..]);
            let id = f.number();
            let said = says(p[0], &mut f);
            ensure!(id.is_some() && !matches!(said, Said::Strange), "this is not sftp");
            if let (Some(id), Said::Line(line)) = (id, said) {
                ensure!(self.open.len() < OPEN, "too many questions at once");
                out.push(line.clone());
                self.open.insert(id, line);
            }
        }
        Ok(out)
    }

    /// From the server. Only what didn't work is worth another line.
    pub fn answers(&mut self, data: &[u8]) -> Result<Vec<String>> {
        let mut out = vec![];
        for p in self.answered.feed(data)? {
            let mut f = Fields(&p[1..]);
            let Some(line) = f.number().and_then(|id| self.open.remove(&id)) else { continue };
            if p[0] == 101 && f.number().is_some_and(|code| code > 1) {
                out.push(format!("  didn't work: {line} ({})", f.text().unwrap_or_default().to_lowercase()));
            }
        }
        Ok(out)
    }
}

enum Said {
    Line(String),
    /// Looking around, and parts of something that was already said.
    Nothing,
    Strange,
}

fn says(kind: u8, f: &mut Fields) -> Said {
    let line = match kind {
        3 => f.text().zip(f.number()).map(|(p, how)| match (how & 1 != 0, how & 0b11110 != 0) {
            (true, true) => format!("change {p}"),
            (_, true) => format!("upload {p}"),
            _ => format!("download {p}"),
        }),
        9 => f.text().map(|p| settings(&p, f)),
        11 => f.text().map(|p| format!("list {p}")),
        13 => f.text().map(|p| format!("delete {p}")),
        14 => f.text().map(|p| format!("make folder {p}")),
        15 => f.text().map(|p| format!("delete folder {p}")),
        18 => f.text().zip(f.text()).map(|(a, b)| format!("rename {a} to {b}")),
        // OpenSSH has these two the other way around than the standard says, and everybody follows it.
        20 => f.text().zip(f.text()).map(|(to, link)| format!("link {link} to {to}")),
        200 => match f.text().as_deref() {
            Some("posix-rename@openssh.com") => f.text().zip(f.text()).map(|(a, b)| format!("rename {a} to {b}")),
            Some("hardlink@openssh.com") => f.text().zip(f.text()).map(|(to, link)| format!("link {link} to {to}")),
            Some("lsetstat@openssh.com") => f.text().map(|p| settings(&p, f)),
            Some("statvfs@openssh.com" | "fstatvfs@openssh.com" | "fsync@openssh.com" | "limits@openssh.com" | "expand-path@openssh.com" | "home-directory" | "users-groups-by-id@openssh.com") => return Said::Nothing,
            Some("copy-data") => Some("copy on the server, from one opened file to another".into()),
            Some(other) => Some(format!("ask for {other}")),
            None => None,
        },
        4..=8 | 10 | 12 | 16 | 17 | 19 => return Said::Nothing,
        _ => None,
    };
    line.map_or(Said::Strange, Said::Line)
}

fn settings(path: &str, f: &mut Fields) -> String {
    let flags = f.number().unwrap_or(0);
    let mut what = vec![];
    if flags & 1 != 0 {
        let (high, low) = (f.number().unwrap_or(0) as u64, f.number().unwrap_or(0) as u64);
        what.push(format!("size {}", high << 32 | low));
    }
    if flags & 2 != 0 {
        what.push(format!("owner {}:{}", f.number().unwrap_or(0), f.number().unwrap_or(0)));
    }
    if flags & 4 != 0 {
        what.push(format!("rights {:o}", f.number().unwrap_or(0) & 0o7777));
    }
    if flags & 8 != 0 {
        what.push("time".into());
    }
    format!("set {} of {path}", if what.is_empty() { "nothing".into() } else { what.join(", ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u8> {
        [&(s.len() as u32).to_be_bytes()[..], s.as_bytes()].concat()
    }
    fn packet(kind: u8, id: u32, rest: &[&[u8]]) -> Vec<u8> {
        let body = [&[kind][..], &id.to_be_bytes(), &rest.concat()].concat();
        [&(body.len() as u32).to_be_bytes()[..], &body].concat()
    }

    #[test]
    fn says_which_files_were_touched() {
        let mut s = Sftp::default();
        let all = [
            packet(1, 3, &[]),
            packet(17, 1, &[&text("/srv")]),
            packet(3, 2, &[&text("/srv/a\nb"), &0x1au32.to_be_bytes(), &0u32.to_be_bytes()]),
            packet(6, 3, &[&text("h"), &[0; 8], &text(&"x".repeat(200_000))]),
            packet(9, 4, &[&text("/srv/a"), &4u32.to_be_bytes(), &0o100755u32.to_be_bytes()]),
            packet(200, 5, &[&text("posix-rename@openssh.com"), &text("/srv/a"), &text("/srv/b")]),
            packet(13, 6, &[&text("/etc/passwd")]),
        ]
        .concat();
        let mut lines = vec![];
        // However it is cut into pieces.
        for piece in all.chunks(7) {
            lines.extend(s.asks(piece).unwrap());
        }
        assert_eq!(lines, ["upload /srv/a\u{fffd}b", "set rights 755 of /srv/a", "rename /srv/a to /srv/b", "delete /etc/passwd"]);
        let back = [packet(2, 3, &[]), packet(102, 2, &[&text("h")]), packet(101, 5, &[&0u32.to_be_bytes(), &text("Success")]), packet(101, 6, &[&3u32.to_be_bytes(), &text("Permission denied")])].concat();
        assert_eq!(s.answers(&back).unwrap(), ["  didn't work: delete /etc/passwd (permission denied)"]);
        assert!(s.open.len() == 1, "the one that sets rights was never answered");
    }

    #[test]
    fn something_else_does_not_pass_as_sftp() {
        assert!(Sftp::default().asks(b"rm -rf /\n").is_err());
        assert!(Sftp::default().asks(&packet(13, 6, &[&text("/etc/passwd")])).is_err(), "nobody said hello");
        let mut s = Sftp::default();
        s.asks(&packet(1, 3, &[])).unwrap();
        assert!(s.asks(&packet(99, 1, &[])).is_err());
        assert!(s.asks(&packet(13, 1, &[&[0, 0, 0, 99]])).is_err(), "a name that is longer than its packet");
    }
}
