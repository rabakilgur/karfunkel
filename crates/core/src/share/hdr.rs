//! Hides HDR10+ and Dolby Vision from TVs that show such a video in grey. They play it as HDR10 then, which is in the same file.
//!
//! Only single bytes change, and not where anything is. Devices skip what they don't know.

use std::io::{self, Read, Seek, SeekFrom};

/// How many bytes of an entry are needed to know it, and how many of them come before the one that changes, both at most.
const LONGEST: u64 = 13;
const BEFORE: u64 = 4;

/// If `bytes` begin with an entry to hide, which of them changes, and what it becomes.
///
/// shortcut: Dolby Vision in transport streams and in AV1 stays, add it once somebody has such a file that turns grey.
fn hidden(bytes: &[u8]) -> Option<(usize, u8)> {
    match bytes {
        // HDR10+ in HEVC and AV1: the country, the company and the kind of data. No company has the new number.
        [0xB5, 0, 0x3C, 0, 1, 4, ..] => Some((2, 0xFF)),
        // Dolby Vision for one frame of HEVC, behind its length. The new type has no meaning. The last byte differs if there is no other picture than the one for Dolby Vision, which has to stay.
        [0, 0, _, _, 0x7C, 1, 0x19, 8, 9, 8, ..] => Some((4, 0x7A)),
        // Its profiles 7 and 8 in the head of a Matroska file and of an MP4 file. Profile 5 has no other picture.
        [0x41, 0xE7, 0x84, b'd', b'v', b'c' | b'v', b'C', 0x41, 0xED, _, 1, 0, 0x0E..=0x11, ..] => Some((3, b'x')),
        [0, 0, 0, 0x20, b'd', b'v', b'c' | b'v', b'C', 1, 0, 0x0E..=0x11, ..] => Some((4, b'x')),
        _ => None,
    }
}

/// A file that has nothing better than HDR10.
pub struct OnlyHdr10<T>(pub T);

impl<T: Read + Seek> Read for OnlyHdr10<T> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let position = self.0.stream_position()?;
        // An entry can begin before these bytes and end after them.
        let before = position.min(BEFORE);
        let length = before + buffer.len() as u64 + LONGEST;
        self.0.seek(SeekFrom::Start(position - before))?;
        let mut bytes = Vec::with_capacity(length as usize);
        self.0.by_ref().take(length).read_to_end(&mut bytes)?;
        for first in 0..bytes.len() {
            if let Some((at, byte)) = hidden(&bytes[first..]) {
                bytes[first + at] = byte;
            }
        }
        let wanted = bytes.get(before as usize..).unwrap_or_default();
        let read = wanted.len().min(buffer.len());
        buffer[..read].copy_from_slice(&wanted[..read]);
        self.0.seek(SeekFrom::Start(position + read as u64))?;
        Ok(read)
    }
}

impl<T: Seek> Seek for OnlyHdr10<T> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn only_what_has_hdr10_as_well_is_hidden() {
        let entries: [(&[u8], &[u8]); 6] = [
            (b"\xB5\0\x3C\0\x01\x04", b"\xB5\0\xFF\0\x01\x04"),
            (b"\0\0\0\xE1\x7C\x01\x19\x08\x09\x08", b"\0\0\0\xE1\x7A\x01\x19\x08\x09\x08"),
            (b"\x41\xE7\x84dvvC\x41\xED\x98\x01\0\x10", b"\x41\xE7\x84xvvC\x41\xED\x98\x01\0\x10"),
            (b"\0\0\0\x20dvcC\x01\0\x0E", b"\0\0\0\x20xvcC\x01\0\x0E"),
            // Profile 5 of Dolby Vision, in a frame and in the head.
            (b"\0\0\0\xE1\x7C\x01\x19\x08\x09\0", b"\0\0\0\xE1\x7C\x01\x19\x08\x09\0"),
            (b"\x41\xE7\x84dvcC\x41\xED\x98\x01\0\x0A", b"\x41\xE7\x84dvcC\x41\xED\x98\x01\0\x0A"),
        ];
        let join = |entries: Vec<&[u8]>| [entries.concat(), entries.join(&b"other"[..])].concat();
        let file = join(entries.map(|(entry, _)| entry).to_vec());
        let expected = join(entries.map(|(_, hidden)| hidden).to_vec());
        // Wherever a part begins and ends.
        for size in 1..file.len() + 2 {
            let mut reader = OnlyHdr10(Cursor::new(&file));
            let (mut whole, mut part) = (Vec::new(), vec![0; size]);
            while let read @ 1.. = reader.read(&mut part).unwrap() {
                whole.extend_from_slice(&part[..read]);
            }
            assert!(whole == expected, "in parts of {size}: {whole:X?}");
        }
    }
}
