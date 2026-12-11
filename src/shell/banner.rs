//! Interactive shell presentation; never used by command or piped sessions.
use super::theme;
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    io::{self, Write},
};

const LOGO: &str = include_str!("../../assets/redteam-logo-ascii.txt");
const RED: &str = "38;2;255;0;0";
const MESSAGES: &[&str] = &[
    "Follow the data. Question the assumptions.",
    "Every intent has a story.",
    "Read the code. Trace the flow. Build the proof.",
    "One more breakpoint.",
    "Today's mystery is tomorrow's PoC.",
    "Static clues. Dynamic answers.",
    "Look past the UI. Follow the bytes.",
    "Small clues. Big findings.",
    "From manifest to memory.",
    "The interesting part is one call away.",
    "Think in inputs. Observe the outputs.",
    "A good question is the first exploit primitive.",
];

pub fn show(colored: bool) -> io::Result<()> {
    // Randomly seeded standard-library hashing is sufficient for a cosmetic greeting.
    let index = RandomState::new().hash_one(std::process::id()) as usize % MESSAGES.len();
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "{}\n\n{}\n",
        theme::paint(colored, RED, LOGO.trim_end()),
        theme::paint(colored, "2", MESSAGES[index])
    )?;
    out.flush()
}
