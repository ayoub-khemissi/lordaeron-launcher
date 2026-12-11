//! Fixes of the 3.3.5a game itself (Wow.exe 12340), written into Wow.exe before it starts as the 4 GB bit is
//! (launcher_core::memory): a few bytes at known places, each checked against what Blizzard's file has there first. A
//! Wow.exe that has something else at any of them (another build, someone else's patch) is left as it is.
//!
//! The mirror images' looks (Ayoub, 11/12/2026: ERROR #132 in CCharacterComponent::UpdateBaseTexture when the game
//! closes, 34 reports of #wow-errors since 12/11). A unit drawn as a character (a mage's Mirror Images, Rimeheart's heroes)
//! gets its look from the server's answer, and CGUnit_C::OnReceiveMirrorImageDataFromServer (0x730290) makes it a new
//! character component without freeing the one it has: the client asks again when the unit's display changes while it
//! waits for an answer (CGUnit_C::UpdateDisplayInfo clears the request's flag), so the first answer and the second both
//! land. Each lost component keeps its 512x512 skin texture with a callback on itself; when the game closes it frees its
//! memory, then destroys the 3D device, which calls the callback back: the error window. The server answers a second
//! request for the same look within a round trip with no look (HandleMirrorImageDataRequest, 19/11), which leaves out the
//! second answers that come later, while a new model loads. The fix is the client's: before it makes the new component,
//! it frees the old one with its own CGUnit_C function (0x714bd0, as the dressing-up of a unit does), which does nothing
//! when there is none.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// One change: where in the file, Blizzard's bytes there, ours.
struct Change {
    at: u64,
    blizzard: &'static [u8],
    ours: &'static [u8],
}

/// Free the unit's character component, then make the new one: at 0x730281, in the int3 padding before
/// OnReceiveMirrorImageDataFromServer, and its two calls of CCharacterComponent::AllocComponent (0x4f0980) sent there.
const MIRROR_IMAGE_COMPONENT: [Change; 3] = [
    // mov ecx, esi (the unit); call 0x714bd0 (frees [unit+0xb4c] when set); jmp 0x4f0980 (AllocComponent, no arguments)
    Change {
        at: 0x32f681,
        blizzard: &[0xcc; 12],
        ours: &[0x8b, 0xce, 0xe8, 0x48, 0x49, 0xfe, 0xff, 0xe9, 0xf3, 0x06, 0xdc, 0xff],
    },
    // 0x730329, a look without a race (a creature's model): call 0x4f0980 -> call 0x730281
    Change { at: 0x32f729, blizzard: &[0xe8, 0x52, 0x06, 0xdc, 0xff], ours: &[0xe8, 0x53, 0xff, 0xff, 0xff] },
    // 0x7304ca, a character's look: call 0x4f0980 -> call 0x730281
    Change { at: 0x32f8ca, blizzard: &[0xe8, 0xb1, 0x04, 0xdc, 0xff], ours: &[0xe8, 0xb2, 0xfd, 0xff, 0xff] },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// it had it already
    Already,
    /// the launcher wrote it
    Set,
}

/// What the file has at the changes' places: all Blizzard's, all ours, or something else (None).
fn state(file: &mut File, changes: &[Change]) -> io::Result<Option<bool>> {
    let (mut blizzard, mut ours) = (true, true);
    for change in changes {
        let mut found = vec![0u8; change.ours.len()];
        file.seek(SeekFrom::Start(change.at))?;
        if Read::read_exact(file, &mut found).is_err() {
            return Ok(None);
        }
        blizzard &= found == change.blizzard;
        ours &= found == change.ours;
    }
    Ok(if ours { Some(true) } else if blizzard { Some(false) } else { None })
}

/// Whether the game has the fixes (None: not Blizzard's Wow.exe 12340, or not readable).
pub fn fixed(exe: &Path) -> Option<bool> {
    state(&mut File::open(exe).ok()?, &MIRROR_IMAGE_COMPONENT).ok().flatten()
}

/// Writes the fixes into Wow.exe when it has Blizzard's bytes. Fails when it cannot be written (a protected folder, the
/// game running) or is not that Wow.exe: it then starts as it is.
pub fn fix(exe: &Path) -> io::Result<Done> {
    let changes = &MIRROR_IMAGE_COMPONENT;
    match state(&mut File::open(exe)?, changes)? {
        Some(true) => return Ok(Done::Already),
        Some(false) => {}
        None => return Err(io::Error::new(io::ErrorKind::InvalidData, "not the 3.3.5a Wow.exe (12340)")),
    }
    let mut file = File::options().write(true).open(exe)?;
    for change in changes {
        file.seek(SeekFrom::Start(change.at))?;
        file.write_all(change.ours)?;
    }
    file.sync_all()?;
    Ok(Done::Set)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file as long as Wow.exe's code, with Blizzard's bytes (or ours) at the changes' places.
    fn program(ours: bool) -> Vec<u8> {
        let mut b: Vec<u8> = (0..0x330000u32).map(|i| (i * 7 % 251) as u8).collect();
        for change in &MIRROR_IMAGE_COMPONENT {
            let bytes = if ours { change.ours } else { change.blizzard };
            b[change.at as usize..change.at as usize + bytes.len()].copy_from_slice(bytes);
        }
        b
    }

    #[test]
    fn the_changes_are_written_once_and_nothing_else_changes() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Wow.exe");
        std::fs::write(&exe, program(false)).unwrap();
        assert_eq!(fixed(&exe), Some(false));
        assert_eq!(fix(&exe).unwrap(), Done::Set);
        assert_eq!(std::fs::read(&exe).unwrap(), program(true));
        assert_eq!(fixed(&exe), Some(true));
        assert_eq!(fix(&exe).unwrap(), Done::Already);
        assert_eq!(std::fs::read(&exe).unwrap(), program(true));
    }

    #[test]
    fn other_files_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Wow.exe");
        // another build (something else at one place), half written, too short
        let mut other = program(false);
        other[0x32f729] = 0x90;
        let mut half = program(false);
        half[0x32f8ca..0x32f8cf].copy_from_slice(MIRROR_IMAGE_COMPONENT[2].ours);
        for bytes in [other, half, b"MZ".to_vec()] {
            std::fs::write(&exe, &bytes).unwrap();
            assert_eq!(fixed(&exe), None);
            assert_eq!(fix(&exe).unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(std::fs::read(&exe).unwrap(), bytes);
        }
        assert!(fix(&dir.path().join("none.exe")).is_err());
    }

    /// The real Wow.exe when one is at hand (LORDAERON_WOW_EXE): Blizzard's bytes or ours at every place.
    #[test]
    fn the_real_game_has_them() {
        if let Ok(path) = std::env::var("LORDAERON_WOW_EXE") {
            assert!(fixed(Path::new(&path)).is_some());
        }
    }
}
