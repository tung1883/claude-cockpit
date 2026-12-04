//! Repositories come from anywhere: made-up pages and sources must never cause a panic. The input is
//! seeded, so a failing case can be run again.

use std::panic::{catch_unwind, AssertUnwindSafe};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "stateDiagram-v2", "sequenceDiagram", "flowchart", "\n", "\n", " ", "-->", "->>", "-->>", "-x", "-)", ":", "[*]", "{", "}", "state ", "as ",
    "participant ", "note ", "alt ", "else", "end", "%% code: ", "a.rs#f", "<!--", "-->", "umbr:model", "cockpit:model", "main=", "invariant=",
    "m.qnt", "../", "\"", "é", "漢", "\r", "\0", "a", "b",
];

#[test]
fn diagrams_and_model_comments_of_any_shape() {
    let failed: Vec<u64> = (1..=6000u64)
        .filter(|seed| {
            catch_unwind(AssertUnwindSafe(|| {
                let rng = &mut Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
                let mut text = ["stateDiagram-v2\n", "sequenceDiagram\n", ""][rng.below(3)].to_string();
                for _ in 0..rng.below(120) {
                    text.push_str(PIECES[rng.below(PIECES.len())]);
                }
                umbr_repomap::flows::read_diagram(&text);
                umbr_repomap::models::refs_in(&text);
            }))
            .is_err()
        })
        .collect();
    assert!(failed.is_empty(), "{} cases panicked, first {:?}", failed.len(), &failed[..failed.len().min(8)]);
}
