//! Reuse Cinema's local library and cue parser without the classic renderer.
use std::{io::Write, path::Path};

#[path = r"..\..\..\src"]
mod cinema {
    pub mod files;
    pub mod library;
    pub mod subtitles;
}
pub use cinema::{files, library, subtitles};

// The library needs only the shell's atomic save and the player's settings schema.
extern crate self as pulse_ui;

pub fn save(path: &Path, data: Vec<u8>) -> anyhow::Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    staged.write_all(&data)?;
    staged.as_file().sync_all()?;
    staged.persist(path)?;
    Ok(())
}

pub mod player {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Sound {
        pub volume: f64,
        pub muted: bool,
        pub rate: f64,
    }

    impl Default for Sound {
        fn default() -> Self {
            Self {
                volume: 0.7,
                muted: false,
                rate: 1.0,
            }
        }
    }
}
