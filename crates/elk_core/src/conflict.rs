//! Conflict marker parsing (docs/plan/05 冲突解决视图): split worktree content
//! into ours / base / theirs blocks. Pure functions, unit-tested below.

use crate::model::ConflictBlock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Outside,
    Ours,
    Base,
    Theirs,
}

/// Parse `<<<<<<< / ||||||| / ======= / >>>>>>>` blocks from file content.
///
/// Diff3-style (`|||||||`) base sections are captured when present. Text
/// outside markers is ignored. An unterminated final block is returned
/// best-effort so the UI can still show something.
pub fn parse_conflict_markers(text: &str) -> Vec<ConflictBlock> {
    let mut blocks = Vec::new();
    let mut state = State::Outside;
    let mut current: Option<ConflictBlock> = None;

    for line in text.lines() {
        match state {
            State::Outside => {
                if let Some(label) = line.strip_prefix("<<<<<<<") {
                    current = Some(ConflictBlock {
                        ours_label: label.trim().to_string(),
                        theirs_label: String::new(),
                        ours: Vec::new(),
                        base: Vec::new(),
                        theirs: Vec::new(),
                    });
                    state = State::Ours;
                }
            }
            State::Ours => {
                if line.starts_with("|||||||") {
                    state = State::Base;
                } else if line.starts_with("=======") {
                    state = State::Theirs;
                } else if let Some(block) = current.as_mut() {
                    block.ours.push(line.to_string());
                }
            }
            State::Base => {
                if line.starts_with("=======") {
                    state = State::Theirs;
                } else if let Some(block) = current.as_mut() {
                    block.base.push(line.to_string());
                }
            }
            State::Theirs => {
                if let Some(label) = line.strip_prefix(">>>>>>>") {
                    if let Some(mut block) = current.take() {
                        block.theirs_label = label.trim().to_string();
                        blocks.push(block);
                    }
                    state = State::Outside;
                } else if let Some(block) = current.as_mut() {
                    block.theirs.push(line.to_string());
                }
            }
        }
    }
    // Best effort: surface an unterminated block.
    if let Some(block) = current {
        blocks.push(block);
    }
    blocks
}

/// Rebuild content from parsed blocks, choosing per block.
/// `choose(true)` = ours, `choose(false)` = theirs (called per block index).
pub fn rebuild_content(
    original: &str,
    blocks: &[ConflictBlock],
    choose: &dyn Fn(usize, &ConflictBlock) -> Vec<String>,
) -> String {
    // Rebuild by walking the original and replacing marker spans. Since the
    // parser drops surrounding text, callers normally rebuild from blocks only;
    // this helper keeps non-conflict text in place.
    let mut out = String::new();
    let mut state = State::Outside;
    let mut block_ix = 0usize;
    let mut chosen: Vec<String> = Vec::new();
    for line in original.lines() {
        match state {
            State::Outside => {
                if line.starts_with("<<<<<<<") {
                    state = State::Ours;
                } else {
                    out.push_str(line);
                    out.push('\n');
                }
            }
            State::Ours => {
                if line.starts_with("|||||||") {
                    state = State::Base;
                } else if line.starts_with("=======") {
                    state = State::Theirs;
                }
            }
            State::Base => {
                if line.starts_with("=======") {
                    state = State::Theirs;
                }
            }
            State::Theirs => {
                if line.starts_with(">>>>>>>") {
                    if let Some(block) = blocks.get(block_ix) {
                        chosen = choose(block_ix, block);
                    }
                    for l in &chosen {
                        out.push_str(l);
                        out.push('\n');
                    }
                    block_ix += 1;
                    state = State::Outside;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_way_block() {
        let text = "before\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> branch\nafter\n";
        let blocks = parse_conflict_markers(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].ours_label, "HEAD");
        assert_eq!(blocks[0].theirs_label, "branch");
        assert_eq!(blocks[0].ours, vec!["mine"]);
        assert_eq!(blocks[0].theirs, vec!["theirs"]);
        assert!(blocks[0].base.is_empty());
    }

    #[test]
    fn parses_diff3_block() {
        let text = "<<<<<<< HEAD\na\nb\n||||||| base\na\n=======\na\nc\n>>>>>>> side\n";
        let blocks = parse_conflict_markers(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].ours, vec!["a", "b"]);
        assert_eq!(blocks[0].base, vec!["a"]);
        assert_eq!(blocks[0].theirs, vec!["a", "c"]);
    }

    #[test]
    fn parses_multiple_blocks() {
        let text = concat!(
            "<<<<<<< HEAD\n1\n=======\n2\n>>>>>>> b\n",
            "middle\n",
            "<<<<<<< HEAD\n3\n=======\n4\n>>>>>>> b\n",
        );
        let blocks = parse_conflict_markers(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].ours, vec!["1"]);
        assert_eq!(blocks[1].theirs, vec!["4"]);
    }

    #[test]
    fn unterminated_block_is_best_effort() {
        let text = "<<<<<<< HEAD\nx\n=======\ny\n";
        let blocks = parse_conflict_markers(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].ours, vec!["x"]);
        assert_eq!(blocks[0].theirs, vec!["y"]);
    }

    #[test]
    fn rebuild_replaces_blocks_with_ours_or_theirs() {
        let text = "keep\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> b\nkeep2\n";
        let blocks = parse_conflict_markers(text);
        let ours = rebuild_content(text, &blocks, &|_, b| b.ours.clone());
        assert_eq!(ours, "keep\nmine\nkeep2\n");
        let theirs = rebuild_content(text, &blocks, &|_, b| b.theirs.clone());
        assert_eq!(theirs, "keep\ntheirs\nkeep2\n");
    }
}
