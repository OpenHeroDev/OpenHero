//! Starts the game's sounds without reading their tables again.
//!
//! An Ogg Vorbis file begins with the tables that its sound was packed with.
//! Bevy's own decoder reads them twice each time a sound starts, on the main
//! thread. On a Steam Deck that takes 6 ms or more, and a fight starts several
//! sounds a second. Many of the game's sounds have the same tables, so each
//! set of them is read once here and kept.

use bevy::audio::{AudioSource, ChannelCount, Sample, SampleRate, Source};
use lewton::audio::{PreviousWindowRight, read_audio_packet_generic};
use lewton::header::{IdentHeader, SetupHeader, read_header_ident, read_header_setup};
use lewton::samples::{InterleavedSamples, Samples};
use ogg::PacketReader;
use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// How many sets of tables are kept before the ones that no sound uses go.
const MOST_TABLES: usize = 64;

/// What a sound is decoded with.
struct Tables {
    ident: IdentHeader,
    setup: SetupHeader,
}

/// The tables read so far, by the bytes that they were read from.
static TABLES: LazyLock<Mutex<HashMap<Vec<u8>, Arc<Tables>>>> = LazyLock::new(Mutex::default);

impl Tables {
    /// Reads the start of a file, up to its first block of sound.
    fn read<T: Read + Seek>(file: &mut PacketReader<T>) -> Option<Arc<Self>> {
        let ident = file.read_packet().ok()??.data;
        let _comments = file.read_packet().ok()??;
        let setup = file.read_packet().ok()??.data;
        file.delete_unread_packets();
        // The channels, the sample rate and the block sizes. The bit rates
        // between them differ from file to file and decode nothing.
        let key = [ident.get(11..16)?, ident.get(28..29)?, &setup].concat();
        let kept = || TABLES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tables) = kept().get(&key) {
            return Some(tables.clone());
        }
        // Other sounds can start while these are read.
        let ident = read_header_ident(&ident).ok()?;
        let blocks = (ident.blocksize_0, ident.blocksize_1);
        let setup = read_header_setup(&setup, ident.audio_channels, blocks).ok()?;
        let tables = Arc::new(Self { ident, setup });
        let mut kept = kept();
        if kept.len() >= MOST_TABLES {
            kept.retain(|_, tables| Arc::strong_count(tables) > 1);
        }
        kept.insert(key, tables.clone());
        Some(tables)
    }
}

/// Reads the tables of a sound file on the worker that made the file, so that
/// the first time it plays is as quick as the next.
pub fn with_tables_read(ogg: Vec<u8>) -> Vec<u8> {
    Tables::read(&mut PacketReader::new(Cursor::new(&ogg)));
    ogg
}

/// Decodes an Ogg Vorbis file while it plays. A file that cannot be read is
/// silent.
pub struct VorbisDecoder {
    file: PacketReader<Cursor<AudioSource>>,
    tables: Option<Arc<Tables>>,
    /// The end of the last block, which the next one is mixed with.
    last: PreviousWindowRight,
    /// How long the sound is up to here, in samples of one channel. The file
    /// says it once for each page.
    length: Option<u64>,
    block: Vec<Sample>,
    next: usize,
}

impl VorbisDecoder {
    pub fn new(source: &AudioSource) -> Self {
        let mut file = PacketReader::new(Cursor::new(source.clone()));
        let mut decoder = Self {
            tables: Tables::read(&mut file),
            file,
            last: PreviousWindowRight::new(),
            length: None,
            block: Vec::new(),
            next: 0,
        };
        // The first block only leads into the second and has no samples.
        for _ in 0..2 {
            let block = decoder.read_block().unwrap_or_default();
            decoder.block.extend(block);
        }
        decoder
    }

    /// The next block of sound, or `None` at the end.
    fn read_block(&mut self) -> Option<Vec<Sample>> {
        let tables = self.tables.as_deref()?;
        let packet = self.file.read_packet().ok()??;
        let (ident, setup) = (&tables.ident, &tables.setup);
        let mut block: InterleavedSamples<Sample> =
            read_audio_packet_generic(ident, setup, &packet.data, &mut self.last).ok()?;
        // The last block is longer than the sound. Its page says where the
        // sound ends.
        if let (Some(length), true) = (self.length, packet.last_in_stream()) {
            block.truncate(packet.absgp_page().saturating_sub(length) as usize);
        }
        if packet.last_in_page() {
            self.length = Some(packet.absgp_page());
        } else if let Some(length) = &mut self.length {
            *length += block.num_samples() as u64;
        }
        Some(block.samples)
    }
}

impl Iterator for VorbisDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        while self.next >= self.block.len() {
            self.block = self.read_block()?;
            self.next = 0;
        }
        let sample = self.block[self.next];
        self.next += 1;
        Some(sample)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.block.len() - self.next, None)
    }
}

impl Source for VorbisDecoder {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.block.len())
    }

    fn channels(&self) -> ChannelCount {
        let channels = self.tables.as_ref().map(|t| t.ident.audio_channels);
        ChannelCount::new(channels.map_or(1, u16::from)).unwrap_or(ChannelCount::MIN)
    }

    fn sample_rate(&self) -> SampleRate {
        let rate = self.tables.as_ref().map(|t| t.ident.audio_sample_rate);
        SampleRate::new(rate.unwrap_or(48_000)).unwrap_or(SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::audio::Decodable;

    /// A short tone in two channels, on several pages.
    const TONE: &[u8] = include_bytes!("../testdata/tone.ogg");

    fn source(bytes: &[u8]) -> AudioSource {
        AudioSource {
            bytes: bytes.into(),
        }
    }

    #[test]
    fn a_file_sounds_the_same_as_with_bevys_decoder() {
        let tone = source(TONE);
        let (ours, bevys) = (VorbisDecoder::new(&tone), tone.decoder());
        assert_eq!(ours.channels(), bevys.channels());
        assert_eq!(ours.sample_rate(), bevys.sample_rate());
        assert_eq!(ours.current_span_len(), bevys.current_span_len());
        let (ours, bevys): (Vec<_>, Vec<_>) = (ours.collect(), bevys.collect());
        // 0.3 seconds at 22,050 Hz, in two channels.
        assert_eq!(ours.len(), 2 * 6_615);
        assert!(ours.iter().any(|sample| sample.abs() > 0.1));
        assert!(ours == bevys);
    }

    #[test]
    fn files_with_the_same_tables_share_them() {
        // The bit rates differ from file to file. They are in the first page,
        // whose checksum has to fit, so the file is packed again.
        let mut packets = Vec::new();
        let mut file = PacketReader::new(Cursor::new(TONE));
        while let Some(packet) = file.read_packet().unwrap() {
            packets.push(packet);
        }
        packets[0].data[20] ^= 1;
        let mut other = Vec::new();
        let mut writer = ogg::PacketWriter::new(&mut other);
        for packet in packets {
            let end = if packet.last_in_stream() {
                ogg::PacketWriteEndInfo::EndStream
            } else if packet.last_in_page() {
                ogg::PacketWriteEndInfo::EndPage
            } else {
                ogg::PacketWriteEndInfo::NormalPacket
            };
            let (serial, at) = (packet.stream_serial(), packet.absgp_page());
            writer
                .write_packet(packet.data.into_boxed_slice(), serial, end, at)
                .unwrap();
        }
        assert_ne!(other, TONE);
        let first = VorbisDecoder::new(&source(&with_tables_read(TONE.to_vec())));
        let second = VorbisDecoder::new(&source(&other));
        let tables = |decoder: &VorbisDecoder| Arc::as_ptr(decoder.tables.as_ref().unwrap());
        assert_eq!(tables(&first), tables(&second));
        assert!(first.eq(second));
    }

    #[test]
    fn a_broken_file_is_silent() {
        for broken in [&TONE[..0], &TONE[..60], &TONE[..200], b"no sound at all"] {
            let decoder = VorbisDecoder::new(&source(broken));
            assert_eq!(decoder.channels().get(), 1);
            assert_eq!(decoder.count(), 0);
        }
        // One that stops in the middle plays up to there.
        let played = VorbisDecoder::new(&source(&TONE[..TONE.len() - 200])).count();
        assert!(played > 1_000 && played < 2 * 6_615, "{played}");
    }
}
