//! The last seconds of a recording that never ends, ready to be kept.
//!
//! ffmpeg hands over its MP4 in pieces of about a second, and each one can be seen with only the beginning of the file. So
//! the old ones are forgotten, and keeping the last seconds is writing the beginning and the pieces there are. Keeping what
//! comes from a moment on is the same: nothing is compressed twice, however much is kept at once.

use super::encoder;
use crate::log;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Memory that the pieces may take, whatever they last.
const MOST: usize = 700 << 20;

#[derive(Default)]
struct Inside {
    /// What goes before any piece.
    head: Vec<u8>,
    pieces: VecDeque<(Instant, Arc<Vec<u8>>)>,
    /// Where they are also written, from some moment on.
    file: Option<(PathBuf, File, Instant)>,
    trouble: Option<String>,
}

pub struct Tape {
    lasts: Duration,
    inside: Mutex<Inside>,
}

/// The start of each part of an MP4: its name and how long it is, with this.
fn header(bytes: &[u8]) -> Option<([u8; 4], u64, usize)> {
    let word = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let name = bytes.get(4..8)?.try_into().ok()?;
    match word(0)? {
        1 => Some((name, (word(8)? as u64) << 32 | word(12)? as u64, 16)),
        size => Some((name, size as u64, 8)),
    }
}

/// A part, whole.
fn part(from: &mut impl Read) -> std::io::Result<Option<([u8; 4], Vec<u8>)>> {
    let mut data = vec![0; 8];
    if let Err(e) = from.read_exact(&mut data) {
        return if e.kind() == std::io::ErrorKind::UnexpectedEof { Ok(None) } else { Err(e) };
    }
    if data[..4] == [0, 0, 0, 1] {
        data.resize(16, 0);
        from.read_exact(&mut data[8..])?;
    }
    let (name, size, start) = header(&data).ok_or(std::io::ErrorKind::InvalidData)?;
    let size = usize::try_from(size).ok().filter(|s| (start..=MOST).contains(s)).ok_or(std::io::ErrorKind::InvalidData)?;
    data.resize(size, 0);
    from.read_exact(&mut data[start..])?;
    Ok(Some((name, data)))
}

impl Tape {
    /// With the last `seconds`, at least.
    pub fn new(seconds: u32) -> Arc<Self> {
        Arc::new(Self { lasts: Duration::from_secs(seconds as u64), inside: Mutex::default() })
    }

    /// Takes everything ffmpeg writes, until it ends.
    pub(super) fn fill(&self, mut from: impl Read) -> std::io::Result<()> {
        let mut piece: Vec<u8> = Vec::new();
        while let Some((name, data)) = part(&mut from)? {
            match &name {
                b"ftyp" | b"moov" => self.inside.lock().unwrap().head.extend(data),
                b"mdat" => {
                    piece.extend(data);
                    self.take(std::mem::take(&mut piece), Instant::now());
                }
                // What comes at the end is an index of the whole.
                b"mfra" => {}
                _ => piece.extend(data),
            }
        }
        Ok(())
    }

    fn take(&self, piece: Vec<u8>, now: Instant) {
        let mut inside = self.inside.lock().unwrap();
        let Inside { pieces, file, trouble, .. } = &mut *inside;
        if let Some((path, open, _)) = file
            && let Err(e) = open.write_all(&piece)
        {
            log!("{}: {e}", path.display());
            trouble.get_or_insert(e.to_string());
        }
        pieces.push_back((now, Arc::new(piece)));
        // The one that begins right before the first second that is wanted is needed too.
        let old = |pieces: &VecDeque<(Instant, Arc<Vec<u8>>)>| pieces.get(1).is_some_and(|(when, _)| now.duration_since(*when) > self.lasts);
        let weight = |pieces: &VecDeque<(Instant, Arc<Vec<u8>>)>| pieces.iter().map(|(_, p)| p.len()).sum::<usize>();
        while pieces.len() > 1 && (old(pieces) || weight(pieces) > MOST) {
            pieces.pop_front();
        }
    }

    /// Whether there is something to keep.
    pub fn is_ready(&self) -> bool {
        !self.inside.lock().unwrap().pieces.is_empty()
    }

    /// Writes the last seconds as a video like any other. Not for the thread of a window.
    pub fn keep(&self, file: &Path) -> Result<(), String> {
        let (head, pieces) = {
            let inside = self.inside.lock().unwrap();
            (inside.head.clone(), inside.pieces.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>())
        };
        if pieces.is_empty() {
            return Err("nothing to keep yet".into());
        }
        let rough = rough(file);
        let write = || -> std::io::Result<()> {
            let mut to = File::create(&rough)?;
            to.write_all(&head)?;
            pieces.iter().try_for_each(|p| to.write_all(p))
        };
        write().map_err(|e| e.to_string())?;
        finish(&rough, file)
    }

    /// Writes also what comes from now on, until [`Tape::end`].
    pub fn begin(&self, file: &Path) -> Result<(), String> {
        let rough = rough(file);
        let mut inside = self.inside.lock().unwrap();
        let open = File::create(&rough).and_then(|mut f| f.write_all(&inside.head).map(|()| f)).map_err(|e| e.to_string())?;
        inside.trouble = None;
        inside.file = Some((rough, open, Instant::now()));
        Ok(())
    }

    /// For how long it has been writing what comes.
    pub fn writing(&self) -> Option<Duration> {
        self.inside.lock().unwrap().file.as_ref().map(|(_, _, since)| since.elapsed())
    }

    /// Ends the file that [`Tape::begin`] began. Not for the thread of a window.
    pub fn end(&self, file: &Path) -> Result<(), String> {
        let (rough, trouble) = {
            let mut inside = self.inside.lock().unwrap();
            let (rough, ..) = inside.file.take().ok_or("nothing was being kept")?;
            (rough, inside.trouble.take())
        };
        finish(&rough, file)?;
        trouble.map_or(Ok(()), Err)
    }
}

/// Where the pieces go before they are a video like any other. It can be seen as it is, if the computer goes off.
fn rough(file: &Path) -> PathBuf {
    file.with_extension("recording.mp4")
}

/// The same video with its index at the beginning and its time from zero, without compressing it again.
fn finish(rough: &Path, file: &Path) -> Result<(), String> {
    let mut child = encoder::ffmpeg()?
        .arg("-i")
        .arg(rough)
        .args(["-map", "0", "-c", "copy"])
        .args(encoder::output(file))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let said = encoder::listen(&mut child);
    if child.wait().map_err(|e| e.to_string())?.success() {
        let _ = std::fs::remove_file(rough);
        return Ok(());
    }
    log!("ffmpeg: {}", said.lock().unwrap().trim());
    // It is the only one there is, and it can be seen.
    let _ = std::fs::remove_file(file);
    std::fs::rename(rough, file).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(name: &[u8; 4], inside: &[u8]) -> Vec<u8> {
        [&(inside.len() as u32 + 8).to_be_bytes()[..], name, inside].concat()
    }

    #[test]
    fn pieces_are_told_apart() {
        let tape = Tape::new(30);
        let all = [made(b"ftyp", b"a"), made(b"moov", b"bc"), made(b"moof", b"1"), made(b"mdat", b"one"), made(b"moof", b"2"), made(b"mdat", b"two"), made(b"mfra", b"end")].concat();
        tape.fill(&all[..]).unwrap();
        let inside = tape.inside.lock().unwrap();
        assert_eq!(inside.head, [made(b"ftyp", b"a"), made(b"moov", b"bc")].concat());
        assert_eq!(*inside.pieces[1].1, [made(b"moof", b"2"), made(b"mdat", b"two")].concat());
        drop(inside);
        // One with a long size, and one that is cut in the middle.
        let long = [&[0, 0, 0, 1][..], b"mdat", &20u64.to_be_bytes(), b"long"].concat();
        assert_eq!(part(&mut &long[..]).unwrap().unwrap().1.len(), 20);
        assert!(part(&mut &made(b"mdat", b"cut")[..9]).is_err() && part(&mut &[0, 0, 0, 2, 1, 1, 1, 1][..]).is_err());
    }

    #[test]
    fn only_the_last_seconds_are_there() {
        let (tape, start) = (Tape::new(3), Instant::now());
        (0..10u64).for_each(|i| tape.take(vec![i as u8], start + Duration::from_secs(i)));
        let left: Vec<u8> = tape.inside.lock().unwrap().pieces.iter().map(|(_, p)| p[0]).collect();
        // From the one that was being shown three seconds ago.
        assert_eq!(left, [5, 6, 7, 8, 9]);
    }
}
