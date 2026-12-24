//! Pre-rendered movie container and `ffmpeg` transcoder.
//!
//! Adapted from KJK (`kjk-engine/kjk`, MIT).
//!
//! SWTOR's cutscenes are Bink (`.bik`), which OpenHero does not decode
//! directly. `ffmpeg::Ffmpeg::transcode` converts a Bink file once into a
//! simple frame-indexed file kept in the cache: JPEG frames and an MP3 (or
//! FLAC) audio track.
//!
//! Binary layout: `OHMOVIE1`, width, height, frame rate numerator and
//! denominator, frame count, sound coding (0 none, 1 MP3, 2 FLAC), sound
//! offset and length, then each frame's offset and length, followed by the
//! sound bytes and frame bytes. Counts are little-endian `u32`, and offsets
//! and lengths are little-endian `u64`.

pub mod ffmpeg;

use std::ops::Range;

const MAGIC: &[u8; 8] = b"OHMOVIE1";

/// How a movie's sound is coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    Mp3,
    Flac,
}

impl Coding {
    fn code(coding: Option<Coding>) -> u32 {
        match coding {
            None => 0,
            Some(Coding::Mp3) => 1,
            Some(Coding::Flac) => 2,
        }
    }

    fn from_code(code: u32) -> Result<Option<Coding>, String> {
        match code {
            0 => Ok(None),
            1 => Ok(Some(Coding::Mp3)),
            2 => Ok(Some(Coding::Flac)),
            _ => Err(format!("sound coding {code}")),
        }
    }
}

/// A movie: JPEG frames at a steady rate, and an optional audio track.
pub struct Movie<B = Vec<u8>> {
    bytes: B,
    pub width: u32,
    pub height: u32,
    /// Frames per second as a fraction (29.97 is 2997/100).
    pub rate: (u32, u32),
    frames: Vec<Range<usize>>,
    sound: Option<(Coding, Range<usize>)>,
}

impl Movie<Vec<u8>> {
    /// Encodes `frames` (JPEGs) and optional `sound` into a `Movie` byte stream.
    pub fn encode(
        (width, height): (u32, u32),
        rate: (u32, u32),
        frames: &[&[u8]],
        sound: Option<(Coding, &[u8])>,
    ) -> Vec<u8> {
        let header = MAGIC.len() + 4 * 6 + 16 + frames.len() * 16;
        let mut out = Vec::with_capacity(
            header + frames.iter().map(|f| f.len()).sum::<usize>() + sound.map_or(0, |s| s.1.len()),
        );
        out.extend_from_slice(MAGIC);
        for value in [width, height, rate.0, rate.1, frames.len() as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        let mut at = header as u64;
        out.extend_from_slice(&Coding::code(sound.map(|s| s.0)).to_le_bytes());
        let sound_len = sound.map_or(0, |s| s.1.len() as u64);
        for value in [at, sound_len] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        at += sound_len;
        for frame in frames {
            for value in [at, frame.len() as u64] {
                out.extend_from_slice(&value.to_le_bytes());
            }
            at += frame.len() as u64;
        }
        if let Some((_, sound)) = sound {
            out.extend_from_slice(sound);
        }
        for frame in frames {
            out.extend_from_slice(frame);
        }
        out
    }

    pub fn decode(bytes: Vec<u8>) -> Result<Movie<Vec<u8>>, String> {
        Self::from_bytes(bytes)
    }
}

impl Movie<memmap2::Mmap> {
    /// Memory-maps an `OHMOVIE1` file on disk so frames and audio page in on demand.
    pub fn open(path: &std::path::Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // SAFETY: the movie file is read-only for the lifetime of playback.
        let map =
            unsafe { memmap2::Mmap::map(&file) }.map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_bytes(map)
    }
}

impl<B: AsRef<[u8]>> Movie<B> {
    /// Parses an `OHMOVIE1` movie from any contiguous byte backing.
    pub fn from_bytes(backing: B) -> Result<Self, String> {
        let bytes = backing.as_ref();
        let mut at = MAGIC.len();
        if bytes.get(..at) != Some(&MAGIC[..]) {
            return Err("not a movie".into());
        }
        let u32_at = |at: &mut usize| -> Result<u32, String> {
            let word = bytes.get(*at..*at + 4).ok_or("cut short")?;
            *at += 4;
            Ok(u32::from_le_bytes(word.try_into().expect("four bytes")))
        };
        let [width, height, num, den, count] = [(); 5].map(|_| u32_at(&mut at));
        let (width, height, rate, count) = (width?, height?, (num?, den?), count?);
        let coding = Coding::from_code(u32_at(&mut at)?)?;
        let range = |at: &mut usize| -> Result<Range<usize>, String> {
            let pair = bytes.get(*at..*at + 16).ok_or("cut short")?;
            *at += 16;
            let start = u64::from_le_bytes(pair[..8].try_into().expect("eight bytes")) as usize;
            let len = u64::from_le_bytes(pair[8..].try_into().expect("eight bytes")) as usize;
            let end = start.checked_add(len).filter(|end| *end <= bytes.len());
            end.map(|end| start..end)
                .ok_or_else(|| "a part past the end".into())
        };
        let sound_range = range(&mut at)?;
        let frames = (0..count)
            .map(|_| range(&mut at))
            .collect::<Result<Vec<_>, _>>()?;
        if rate.0 == 0 || rate.1 == 0 {
            return Err("no frame rate".into());
        }
        Ok(Movie {
            width,
            height,
            rate,
            frames,
            sound: coding.map(|coding| (coding, sound_range)),
            bytes: backing,
        })
    }

    pub fn frames(&self) -> usize {
        self.frames.len()
    }

    /// Frame `n`'s JPEG bytes.
    pub fn frame(&self, n: usize) -> Option<&[u8]> {
        self.frames
            .get(n)
            .map(|range| &self.bytes.as_ref()[range.clone()])
    }

    /// The frame index shown `seconds` in (clamped to the last frame).
    pub fn frame_at(&self, seconds: f64) -> usize {
        let n = (seconds.max(0.0) * f64::from(self.rate.0) / f64::from(self.rate.1)) as usize;
        n.min(self.frames.len().saturating_sub(1))
    }

    /// Total duration of the video frames in seconds.
    pub fn seconds(&self) -> f64 {
        self.frames.len() as f64 * f64::from(self.rate.1) / f64::from(self.rate.0)
    }

    pub fn sound(&self) -> Option<(Coding, &[u8])> {
        self.sound
            .as_ref()
            .map(|(coding, range)| (*coding, &self.bytes.as_ref()[range.clone()]))
    }
}

/// Decodes a JPEG frame into `(width, height, rgba_pixels)`.
pub fn picture(jpeg: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dst = Vec::new();
    let (w, h) = picture_into(jpeg, &mut dst)?;
    Ok((w, h, dst))
}

/// Decodes a JPEG frame into a caller-owned reusable RGBA buffer, avoiding a
/// fresh ~8 MB allocation per frame at 1080p.
pub fn picture_into(jpeg: &[u8], dst: &mut Vec<u8>) -> Result<(u32, u32), String> {
    use image::ImageDecoder as _;
    thread_local! {
        static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg))
        .map_err(|error| error.to_string())?;
    let (w, h) = decoder.dimensions();
    let color = decoder.color_type();
    let total = decoder.total_bytes() as usize;
    let rgba_len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "JPEG dimensions overflow".to_string())?;
    match color {
        image::ColorType::Rgb8 | image::ColorType::L8 | image::ColorType::Rgba8 => {
            SCRATCH.with(|cell| -> Result<(), String> {
                let mut scratch = cell.borrow_mut();
                scratch.resize(total, 0);
                decoder
                    .read_image(&mut scratch)
                    .map_err(|error| error.to_string())?;
                dst.resize(rgba_len, 255);
                match color {
                    image::ColorType::Rgb8 => {
                        for (src, px) in scratch.chunks_exact(3).zip(dst.chunks_exact_mut(4)) {
                            px[0] = src[0];
                            px[1] = src[1];
                            px[2] = src[2];
                            px[3] = 255;
                        }
                    }
                    image::ColorType::L8 => {
                        for (&g, px) in scratch.iter().zip(dst.chunks_exact_mut(4)) {
                            px[0] = g;
                            px[1] = g;
                            px[2] = g;
                            px[3] = 255;
                        }
                    }
                    image::ColorType::Rgba8 => {
                        dst.copy_from_slice(&scratch);
                    }
                    _ => unreachable!(),
                }
                Ok(())
            })?;
            Ok((w, h))
        }
        _ => {
            let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
                .map_err(|error| error.to_string())?
                .to_rgba8();
            let raw = image.as_raw();
            dst.clear();
            dst.extend_from_slice(raw);
            Ok((image.width(), image.height()))
        }
    }
}

/// Streams decoded RGBA frames directly from `ffmpeg` on a background thread
/// through a bounded 3-frame pre-allocated ring buffer, keeping movie playback
/// memory under ~30 MB at 1080p regardless of movie length with zero per-frame
/// RGBA `Vec` allocations.
pub struct StreamingMovie {
    pub width: u32,
    pub height: u32,
    pub rate: (u32, u32),
    filled_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    free_tx: std::sync::mpsc::SyncSender<Vec<u8>>,
    current: Option<Vec<u8>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl StreamingMovie {
    /// Starts streaming `input` (e.g. a `.bik` cutscene) through `ffmpeg`.
    pub fn start(input: &std::path::Path) -> Result<Self, String> {
        const RING_SLOTS: usize = 3;
        let (width, height, rate) = ffmpeg::probe_video(input)?;
        let frame_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "video frame dimensions overflow".to_string())?;
        let mut child = std::process::Command::new(ffmpeg::program("ffmpeg"))
            .args(["-v", "error", "-i"])
            .arg(input)
            .args([
                "-map", "0:v:0", "-an", "-f", "rawvideo", "-pix_fmt", "rgba", "-",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to spawn ffmpeg: {e}"))?;
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("ffmpeg stdout unavailable".into());
        };
        let (filled_tx, filled_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(RING_SLOTS);
        let (free_tx, free_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(RING_SLOTS);
        for _ in 0..RING_SLOTS {
            let _ = free_tx.send(vec![0u8; frame_bytes]);
        }
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = std::sync::Arc::clone(&stop);
        let worker = std::thread::Builder::new()
            .name("movie-stream".into())
            .spawn(move || {
                use std::io::Read;
                while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
                    let Ok(mut buf) = free_rx.recv() else {
                        break;
                    };
                    if buf.len() != frame_bytes {
                        buf.resize(frame_bytes, 0);
                    }
                    if stdout.read_exact(&mut buf).is_err() {
                        break;
                    }
                    if filled_tx.send(buf).is_err() {
                        break;
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            })
            .map_err(|e| format!("failed to start movie stream thread: {e}"))?;
        Ok(Self {
            width,
            height,
            rate,
            filled_rx,
            free_tx,
            current: None,
            stop,
            worker: Some(worker),
        })
    }

    /// Returns the next decoded RGBA frame if ready, recycling the previous
    /// frame's buffer back to the decode thread without allocating.
    pub fn try_next_frame(&mut self) -> Option<&[u8]> {
        let next = self.filled_rx.try_recv().ok()?;
        if let Some(prev) = self.current.replace(next) {
            let _ = self.free_tx.try_send(prev);
        }
        self.current.as_deref()
    }

    /// Blocks until the next decoded RGBA frame arrives, or returns `None` at
    /// end-of-stream.
    pub fn next_frame(&mut self) -> Option<&[u8]> {
        let next = self.filled_rx.recv().ok()?;
        if let Some(prev) = self.current.replace(next) {
            let _ = self.free_tx.try_send(prev);
        }
        self.current.as_deref()
    }
}

impl Drop for StreamingMovie {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(prev) = self.current.take() {
            let _ = self.free_tx.try_send(prev);
        }
        while self.filled_rx.try_recv().is_ok() {}
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Splits a concatenated JPEG stream (`ffmpeg`'s `image2pipe`) into individual
/// JPEG slices, from SOI (`FF D8`) to EOI (`FF D9`).
pub fn split_jpegs(stream: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut frames = Vec::new();
    let mut at = 0;
    let byte = |at: usize| {
        stream
            .get(at)
            .copied()
            .ok_or_else(|| format!("a JPEG cut short at byte {at}"))
    };
    while at < stream.len() {
        if byte(at)? != 0xff || byte(at + 1)? != 0xd8 {
            return Err(format!("no JPEG starts at byte {at}"));
        }
        let start = at;
        at += 2;
        loop {
            if byte(at)? != 0xff {
                return Err(format!("no marker at byte {at}"));
            }
            match byte(at + 1)? {
                // Fill before a marker.
                0xff => at += 1,
                0xd9 => {
                    at += 2;
                    break;
                }
                0x01 | 0xd0..=0xd7 => at += 2,
                marker => {
                    let len = usize::from(u16::from_be_bytes([byte(at + 2)?, byte(at + 3)?]));
                    at += 2 + len;
                    if marker == 0xda {
                        loop {
                            let next = stream[at.min(stream.len())..]
                                .iter()
                                .position(|b| *b == 0xff)
                                .map(|offset| at + offset)
                                .ok_or("a JPEG's scan runs off the end")?;
                            match byte(next + 1)? {
                                0x00 | 0xd0..=0xd7 => at = next + 2,
                                _ => {
                                    at = next;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        frames.push(&stream[start..at]);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_round_trip() {
        let f0 = [0xff, 0xd8, 0xff, 0xd9];
        let f1 = [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x02, 0xff, 0xd9];
        let bytes = Movie::encode(
            (1280, 720),
            (30, 1),
            &[&f0, &f1],
            Some((Coding::Mp3, b"audio")),
        );
        let movie = Movie::decode(bytes).unwrap();
        assert_eq!((movie.width, movie.height), (1280, 720));
        assert_eq!(movie.rate, (30, 1));
        assert_eq!(movie.frames(), 2);
        assert_eq!(movie.frame(0), Some(&f0[..]));
        assert_eq!(movie.frame(1), Some(&f1[..]));
        assert_eq!(movie.sound(), Some((Coding::Mp3, &b"audio"[..])));
        assert_eq!(movie.frame_at(0.0), 0);
        assert_eq!(movie.frame_at(10.0), 1);
    }

    #[test]
    fn open_mmap_round_trip() {
        let f0 = [0xff, 0xd8, 0xff, 0xd9];
        let f1 = [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x02, 0xff, 0xd9];
        let bytes = Movie::encode(
            (1280, 720),
            (30, 1),
            &[&f0, &f1],
            Some((Coding::Flac, b"sound")),
        );
        let path =
            std::env::temp_dir().join(format!("movie_mmap_test_{}.ohmovie", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let movie = Movie::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!((movie.width, movie.height), (1280, 720));
        assert_eq!(movie.rate, (30, 1));
        assert_eq!(movie.frames(), 2);
        assert_eq!(movie.frame(0), Some(&f0[..]));
        assert_eq!(movie.frame(1), Some(&f1[..]));
        assert_eq!(movie.sound(), Some((Coding::Flac, &b"sound"[..])));
    }

    #[test]
    fn split_jpegs_handles_multiple_frames_and_stuffed_scan_bytes() {
        let mut stream = Vec::new();
        // Frame 1: SOI, SOS (len 2), scan with stuffed FF 00, EOI
        let frame1 = [
            0xff, 0xd8, 0xff, 0xda, 0x00, 0x02, 0x12, 0xff, 0x00, 0x34, 0xff, 0xd9,
        ];
        let frame2 = [0xff, 0xd8, 0xff, 0xd9];
        stream.extend_from_slice(&frame1);
        stream.extend_from_slice(&frame2);

        let split = split_jpegs(&stream).unwrap();
        assert_eq!(split.len(), 2);
        assert_eq!(split[0], &frame1[..]);
        assert_eq!(split[1], &frame2[..]);
    }
}
