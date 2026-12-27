//! Log files, to read and to follow. Only files that the agent's own settings name.

use super::config::Guarded;
use futures_util::{SinkExt, StreamExt};
use pintu_core::proto::LogOptions;
use pintu_core::wire::{Message, Ws, PING_EVERY};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};

/// * stands for anything but a slash.
fn fits(name: &str, pattern: &str) -> bool {
    match pattern.split_once('*') {
        None => name == pattern,
        Some((head, tail)) => name.strip_prefix(head).is_some_and(|rest| (0..=rest.len()).filter(|i| rest.is_char_boundary(*i)).any(|i| fits(&rest[i..], tail))),
    }
}

/// Plain files only, and never through a link: it could lead somewhere that nobody meant to share. Asked again each time,
/// because whoever may write in the folder can put a link in the place of a file at any moment.
fn open(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(not(unix))]
    if std::fs::symlink_metadata(path)?.is_symlink() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let f = o.open(path)?;
    if f.metadata()?.is_file() { Ok(f) } else { Err(std::io::ErrorKind::PermissionDenied.into()) }
}

/// Folders can be big or slow, so this doesn't hold up the others.
async fn aside<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::io::Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(std::io::Error::other)
}

pub async fn files(r: &Guarded) -> Vec<PathBuf> {
    let patterns = r.files.clone();
    aside(move || find(&patterns)).await.unwrap_or_default()
}

fn find(patterns: &[String]) -> Vec<PathBuf> {
    let mut out = vec![];
    for f in patterns {
        let Some((dir, pattern)) = f.rsplit_once('/') else { continue };
        let Ok(list) = std::fs::read_dir(if dir.is_empty() { "/" } else { dir }) else { continue };
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if fits(&name, pattern) && open(&e.path()).is_ok() {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

pub async fn stream(r: &Guarded, o: LogOptions, ws: Ws) {
    let (mut tx, mut rx) = ws.split();
    let list = files(r).await;
    let send = async {
        let picked = match o.file.as_str() {
            "" if list.len() == 1 => list.first(),
            "" => None,
            f => list.iter().find(|p| p.to_string_lossy() == f || p.file_name().is_some_and(|n| n.to_string_lossy() == f)),
        };
        let Some(path) = picked else {
            let head = if o.file.is_empty() { "Choose one of these files:\n".to_string() } else { format!("There is no file {}. There are:\n", o.file) };
            let text = list.iter().fold(head, |a, p| a + "  " + &p.to_string_lossy() + "\n");
            let _ = tx.send(Message::Binary(text.into_bytes().into())).await;
            let _ = tx.send(Message::Close(None)).await;
            return Some(());
        };
        let again = || async {
            let path = path.clone();
            aside(move || open(&path)).await?.map(tokio::fs::File::from_std)
        };
        let mut f = again().await.ok()?;
        let mut at = tail(&mut f, o.lines.clamp(1, 100_000)).await.ok()?;
        let mut buf = vec![0u8; 32 * 1024];
        let mut pinged = tokio::time::Instant::now();
        // The file that took the place of this one, which is read to its end first.
        let mut next = None;
        loop {
            // Also while there is a lot to send: the answer to it is all that pintu hears from the other side.
            if pinged.elapsed() >= PING_EVERY {
                pinged = tokio::time::Instant::now();
                tx.send(Message::Ping(Default::default())).await.ok()?;
            }
            f.seek(SeekFrom::Start(at)).await.ok()?;
            let n = f.read(&mut buf).await.ok()?;
            if n > 0 {
                at += n as u64;
                tx.send(Message::Binary(buf[..n].to_vec().into())).await.ok()?;
                continue;
            }
            if !o.follow {
                let _ = tx.send(Message::Close(None)).await;
                return Some(());
            }
            if let Some(new) = next.take() {
                f = new;
                at = 0;
                continue;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            // Logs get renamed and started again, or emptied.
            if let Ok(now) = again().await {
                if !same(&f, &now).await {
                    next = Some(now);
                } else if now.metadata().await.ok()?.len() < at {
                    at = 0;
                }
            }
        }
    };
    let gone = async { while let Some(Ok(m)) = rx.next().await { if m.is_close() { break; } } };
    tokio::select! { _ = send => {}, _ = gone => {} }
}

#[cfg(unix)]
async fn same(a: &tokio::fs::File, b: &tokio::fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.metadata().await, b.metadata().await) {
        (Ok(a), Ok(b)) => a.ino() == b.ino() && a.dev() == b.dev(),
        _ => true,
    }
}
#[cfg(not(unix))]
async fn same(_: &tokio::fs::File, _: &tokio::fs::File) -> bool {
    true
}

/// Where the last `lines` lines begin. Looks at the last 8 MB at most.
async fn tail(f: &mut tokio::fs::File, lines: u32) -> std::io::Result<u64> {
    let len = f.metadata().await?.len();
    let (mut at, mut seen) = (len, 0);
    let mut buf = vec![0u8; 64 * 1024];
    while at > 0 && len - at < 8 << 20 {
        let n = at.min(buf.len() as u64) as usize;
        f.seek(SeekFrom::Start(at - n as u64)).await?;
        f.read_exact(&mut buf[..n]).await?;
        for i in (0..n).rev() {
            if buf[i] == b'\n' && at - (n - i) as u64 + 1 != len {
                seen += 1;
                if seen == lines {
                    return Ok(at - (n - i) as u64 + 1);
                }
            }
        }
        at -= n as u64;
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_stay_in_their_folder() {
        assert!(fits("access.log", "*.log") && fits("a.b.log", "a*b*g") && fits("x", "*"));
        assert!(!fits("access.log.1", "*.log") && !fits("access.log", "error*"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn links_are_left_out() {
        let d = std::env::temp_dir().join(format!("pintu-logs-{}", pintu_core::random_token()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.log"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("b.log")).unwrap();
        let r = Guarded { files: vec![format!("{}/*.log", d.display())], ..Default::default() };
        assert_eq!(files(&r).await, [d.join("a.log")]);
        // Also when the link comes after the list was made.
        std::fs::remove_file(d.join("a.log")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("a.log")).unwrap();
        assert!(open(&d.join("a.log")).is_err() && open(&d).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[tokio::test]
    async fn the_last_lines() {
        let p = std::env::temp_dir().join(format!("pintu-tail-{}", pintu_core::random_token()));
        std::fs::write(&p, "one\ntwo\nthree\n").unwrap();
        let mut f = tokio::fs::File::open(&p).await.unwrap();
        assert_eq!((tail(&mut f, 1).await.unwrap(), tail(&mut f, 2).await.unwrap(), tail(&mut f, 9).await.unwrap()), (8, 4, 0));
        std::fs::remove_file(p).unwrap();
    }
}
