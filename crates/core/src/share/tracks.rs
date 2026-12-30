//! Puts one sound track of a Matroska file first, because TVs play the first one and nobody can tell them to take another.
//!
//! Only the list of the tracks changes, and not its size. The rest of the file, and where everything in it is, stays as it is.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// The list is near the beginning, and the pictures that can come with it are not.
const HEAD: u64 = 1024 * 1024;

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK: u32 = 0xAE;
const KIND: u32 = 0x83;
const IS_DEFAULT: u32 = 0x88;
const CHECKSUM: u32 = 0xBF;
const VOID: u8 = 0xEC;

const SOUND: u8 = 2;

/// Other bytes for one place in a file.
#[derive(Debug, PartialEq)]
pub struct Patch {
    at: usize,
    bytes: Vec<u8>,
}

impl Patch {
    /// `stream` is the track's index within the file, as ffmpeg counts. `None` if this is no Matroska file or that is no sound track.
    pub fn new(path: &Path, stream: i64) -> Option<Self> {
        let mut head = Vec::new();
        File::open(path).ok()?.take(HEAD).read_to_end(&mut head).ok()?;
        reorder(&head, usize::try_from(stream).ok()?)
    }
}

struct Element {
    id: u32,
    start: usize,
    content: usize,
    end: usize,
}

fn element(bytes: &[u8], start: usize) -> Option<Element> {
    // The first bits say how long a number is. They belong to an id, but not to a size.
    let number = |at: usize| {
        let length = bytes.get(at)?.leading_zeros() as usize + 1;
        let value = bytes.get(at..at + length)?.iter().fold(0_u64, |value, byte| value << 8 | u64::from(*byte));
        (length <= 8).then_some((value, (1_u64 << (7 * length)) - 1, at + length))
    };
    let (id, _, at) = number(start)?;
    let (size, mask, content) = number(at)?;
    // With all bits set, the size is not known, and the element goes on to the end.
    let size = if size & mask == mask { usize::MAX } else { (size & mask) as usize };
    Some(Element { id: id.try_into().ok()?, start, content, end: content.saturating_add(size) })
}

fn elements(bytes: &[u8], start: usize, end: usize) -> impl Iterator<Item = Element> {
    let next = move |at| (at < end).then(|| element(bytes, at)).flatten();
    std::iter::successors(next(start), move |last| next(last.end))
}

fn reorder(head: &[u8], stream: usize) -> Option<Patch> {
    element(head, 0).filter(|first| first.id == EBML)?;
    let find = |id, start, end| elements(head, start, end).find(move |element| element.id == id);
    let segment = find(SEGMENT, 0, head.len())?;
    let list = find(TRACKS, segment.content, segment.end)?;
    let mut bytes = head.get(list.content..list.end)?.to_vec();
    let kind = |track: &Element| find(KIND, track.content, track.end).and_then(|kind| head.get(kind.content).copied());
    // ffmpeg does not count others than pictures, sound, subtitles and data.
    let tracks: Vec<_> = elements(head, list.content, list.end)
        .filter(|element| element.id == TRACK)
        .filter_map(|track| kind(&track).filter(|kind| [1, SOUND, 0x11, 0x21].contains(kind)).map(|kind| (track, kind)))
        .collect();
    let chosen = tracks.get(stream).filter(|(_, kind)| *kind == SOUND).map(|(track, _)| track)?;
    let sounds = || tracks.iter().filter(|(_, kind)| *kind == SOUND).map(|(track, _)| track);
    for track in sounds() {
        // Without this element, a track is a default one.
        if let Some(flag) = find(IS_DEFAULT, track.content, track.end).filter(|flag| flag.end == flag.content + 1) {
            bytes[flag.content - list.content] = u8::from(track.start == chosen.start);
        }
    }
    let first = sounds().next()?;
    bytes.get_mut(first.start - list.content..chosen.end - list.content)?.rotate_right(chosen.end - chosen.start);
    // It would be wrong now, and nobody needs it.
    if let Some(checksum) = find(CHECKSUM, list.content, list.end) {
        bytes[checksum.start - list.content] = VOID;
    }
    Some(Patch { at: list.content, bytes })
}

/// A file with other bytes at one place.
pub struct Patched<'a> {
    pub file: File,
    pub patch: Option<&'a Patch>,
}

impl Read for Patched<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(Patch { at, bytes }) = self.patch else { return self.file.read(buffer) };
        let position = self.file.stream_position()? as usize;
        let read = self.file.read(buffer)?;
        let (from, to) = (position.max(*at), (position + read).min(at + bytes.len()));
        if from < to {
            buffer[from - position..to - position].copy_from_slice(&bytes[from - at..to - at]);
        }
        Ok(read)
    }
}

impl Seek for Patched<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(id: &[u8], content: &[u8]) -> Vec<u8> {
        [id, &[0x80 | content.len() as u8], content].concat()
    }

    fn track(kind: u8, name: u8, is_default: Option<u8>) -> Vec<u8> {
        let flag = is_default.map(|flag| wrap(&[0x88], &[flag])).unwrap_or_default();
        wrap(&[0xAE], &[wrap(&[0xD7], &[name]), wrap(&[0x83], &[kind]), flag].concat())
    }

    fn file(tracks: &[Vec<u8>]) -> Vec<u8> {
        let list = wrap(&[0x16, 0x54, 0xAE, 0x6B], &tracks.concat());
        // The size of the segment is not known, as in a recording.
        [wrap(&[0x1A, 0x45, 0xDF, 0xA3], b"head"), vec![0x18, 0x53, 0x80, 0x67, 0xFF], wrap(&[0xEC], b"xy"), list]
            .concat()
    }

    #[test]
    fn only_the_chosen_track_moves() {
        let checksum = wrap(&[0xBF], b"1234");
        let head = file(&[
            checksum,
            track(1, 1, None),
            track(2, 2, None),
            track(2, 3, Some(1)),
            track(0x10, 4, None),
            track(2, 5, Some(0)),
            track(0x11, 6, Some(0)),
        ]);
        let changed = |stream| {
            let Patch { at, bytes } = reorder(&head, stream)?;
            let mut changed = head.clone();
            changed[at..at + bytes.len()].copy_from_slice(&bytes);
            Some(changed)
        };
        let expected = file(&[
            wrap(&[0xEC], b"1234"),
            track(1, 1, None),
            track(2, 5, Some(1)),
            track(2, 2, None),
            track(2, 3, Some(0)),
            track(0x10, 4, None),
            track(0x11, 6, Some(0)),
        ]);
        assert_eq!(changed(3), Some(expected));
        for no_sound in [0, 4, 5, 99] {
            assert_eq!(changed(no_sound), None);
        }
        // Whatever is cut off or broken must not end the server.
        for end in 0..head.len() {
            assert_eq!(reorder(&head[..end], 3), None);
            for byte in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut broken = head.clone();
                broken[end] = byte;
                reorder(&broken, 3);
            }
        }
    }
}
