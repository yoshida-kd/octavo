//! Writing a zip as Python's `zipfile` does (deflated, the files' own times and permissions).

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use chrono::{DateTime, Datelike, Local, Timelike};

/// Without zip64, no entry, no offset and no archive may be larger, nor may there be more entries.
pub const MOST_BYTES: u64 = 0xf000_0000;
pub const MOST_FILES: usize = 0xffff;

/// Whether the file ends as a zip does (`zipfile.is_zipfile`).
pub fn is_zip(path: &Path) -> bool {
    let tail = || -> io::Result<Vec<u8>> {
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(22 + 65535)))?;
        let mut tail = Vec::new();
        f.read_to_end(&mut tail)?;
        Ok(tail)
    };
    tail().is_ok_and(|t| has_end(&t))
}

/// The end record of a zip in its last bytes.
pub fn has_end(tail: &[u8]) -> bool {
    tail.len() >= 22 && tail[..tail.len() - 18].windows(4).any(|w| w == b"PK\x05\x06")
}

struct Entry {
    /// What the two headers of a file have in common, from the version needed to the name's length.
    head: Vec<u8>,
    name: String,
    mode: u32,
    at: u32,
}

#[cfg(unix)]
fn mode(meta: &fs::Metadata) -> u32 {
    std::os::unix::fs::MetadataExt::mode(meta)
}

#[cfg(not(unix))]
fn mode(meta: &fs::Metadata) -> u32 {
    if meta.permissions().readonly() { 0o100444 } else { 0o100666 }
}

fn dos_time(meta: &fs::Metadata) -> io::Result<(u16, u16)> {
    let t: DateTime<Local> = meta.modified()?.into();
    if !(1980..=2107).contains(&t.year()) {
        return Ok((0, 0x21));
    }
    let time = t.hour() << 11 | t.minute() << 5 | (t.second() / 2);
    let date = (t.year() as u32 - 1980) << 9 | t.month() << 5 | t.day();
    Ok((time as u16, date as u16))
}

/// A writer that counts and sums what goes through to the compressor.
fn add(out: &mut BufWriter<File>, src: &Path, name: &str) -> io::Result<Entry> {
    let meta = fs::metadata(src)?;
    let (time, date) = dos_time(&meta)?;
    let at = out.stream_position()?;
    out.write_all(&[0; 30])?;
    out.write_all(name.as_bytes())?;
    let mut plain = BufReader::new(File::open(src)?);
    let mut packed = flate2::write::DeflateEncoder::new(&mut *out, flate2::Compression::default());
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = plain.read(&mut buf)?;
        if n == 0 {
            break;
        }
        crc.update(&buf[..n]);
        packed.write_all(&buf[..n])?;
    }
    packed.finish()?;
    let end = out.stream_position()?;
    let small = |n: u64| u32::try_from(n).map_err(|_| io::Error::other("too large for a zip"));
    let packed = small(end - at - 30 - name.len() as u64)?;
    let mut head = Vec::new();
    // bit 11: the name is UTF-8
    for n in [20, if name.is_ascii() { 0 } else { 0x800 }, 8, time, date] {
        head.extend_from_slice(&u16::to_le_bytes(n));
    }
    for n in [crc.sum(), packed, small(u64::from(crc.amount()))?, name.len() as u32] {
        head.extend_from_slice(&n.to_le_bytes());
    }
    out.seek(SeekFrom::Start(at))?;
    out.write_all(b"PK\x03\x04")?;
    out.write_all(&head)?;
    out.seek(SeekFrom::Start(end))?;
    Ok(Entry { head, name: name.to_string(), mode: mode(&meta), at: small(at)? })
}

/// Write the files, each under the name given.
pub fn write<'a>(path: &Path, files: impl Iterator<Item = (&'a Path, String)>) -> io::Result<()> {
    let mut out = BufWriter::new(File::create(path)?);
    let entries = files.map(|(src, name)| add(&mut out, src, &name)).collect::<io::Result<Vec<_>>>()?;
    let at = out.stream_position()?;
    let made_by = if cfg!(windows) { 0 } else { 3 };
    for e in &entries {
        out.write_all(b"PK\x01\x02")?;
        out.write_all(&[20, made_by])?;
        out.write_all(&e.head)?;
        out.write_all(&[0; 6])?;
        out.write_all(&(e.mode << 16).to_le_bytes())?;
        out.write_all(&e.at.to_le_bytes())?;
        out.write_all(e.name.as_bytes())?;
    }
    let size = out.stream_position()? - at;
    let n = (entries.len() as u16).to_le_bytes();
    out.write_all(b"PK\x05\x06\0\0\0\0")?;
    out.write_all(&n)?;
    out.write_all(&n)?;
    out.write_all(&(size as u32).to_le_bytes())?;
    out.write_all(&(at as u32).to_le_bytes())?;
    out.write_all(&[0, 0])?;
    out.flush()
}
