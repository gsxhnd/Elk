//! The commit graph of the history page: which lane every commit sits on, and
//! how the lanes are drawn.
//!
//! The lanes are assigned in one pass over the commits, newest first: a lane
//! waits for the commit it is to draw next, a commit takes the lane that was
//! waiting for it, and its first parent goes on in that lane while the other
//! parents of a merge open lanes of their own.

use cpui::{Rect, Ui};
use elk_core::model::CommitEntry;

use crate::theme;

/// The height of a commit row, in logical pixels.
pub const ROW_H: f32 = 26.0;
/// The distance between two lanes.
const LANE_W: f32 = 14.0;
/// The space left of the first lane.
const PAD: f32 = 10.0;
/// The radius of a commit's node.
const NODE_R: f32 = 4.5;

/// A lane stored without borrowing the commit list, so the layout can be cached.
#[derive(Clone)]
pub struct OwnedSlot {
    pub color: u8,
}

/// Cached graph row: lanes only; the commit is looked up by index.
#[derive(Clone)]
pub struct OwnedRow {
    pub before: Vec<Option<OwnedSlot>>,
    pub node: usize,
    pub color: u8,
    pub after: Vec<Option<OwnedSlot>>,
    pub merge: bool,
}

/// Layout that can be stored between frames. Lane assignment comes from
/// [`elk_core::graph::layout`], so the UI and the core tests share one algorithm.
pub fn layout_owned(commits: &[CommitEntry]) -> Vec<OwnedRow> {
    let graph_commits: Vec<elk_core::graph::GraphCommit> = commits
        .iter()
        .map(|commit| elk_core::graph::GraphCommit {
            oid: commit.oid.clone(),
            parents: commit.parents.clone(),
        })
        .collect();
    let laid = elk_core::graph::layout(&graph_commits);
    laid.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let width = row
                .active_before
                .iter()
                .chain(row.active_after.iter())
                .copied()
                .max()
                .unwrap_or(row.lane)
                + 1;
            let slot = |lane: usize, active: &[usize]| {
                active
                    .contains(&lane)
                    .then_some(OwnedSlot { color: lane as u8 })
            };
            OwnedRow {
                before: (0..width)
                    .map(|lane| slot(lane, &row.active_before))
                    .collect(),
                node: row.lane,
                color: row.lane as u8,
                after: (0..width)
                    .map(|lane| slot(lane, &row.active_after))
                    .collect(),
                merge: commits[index].parents.len() > 1,
            }
        })
        .collect()
}

/// The number of lanes the cached rows need.
pub fn lanes_owned(rows: &[OwnedRow]) -> usize {
    rows.iter()
        .map(|row| row.before.len().max(row.after.len()))
        .max()
        .unwrap_or(1)
        .max(1)
}

/// The width of the graph of `lanes` lanes.
pub fn width(lanes: usize) -> f32 {
    PAD * 2.0 + lanes as f32 * LANE_W
}

/// Draws a cached graph row.
pub fn draw_owned(ui: &mut Ui<'_>, row: &OwnedRow, lanes: usize, height: f32) {
    ui.canvas(width(lanes), height).paint(|p| {
        let (palette, surface) = {
            let t = p.theme();
            (
                [
                    t.accent,
                    theme::info(t),
                    t.warning,
                    t.danger,
                    theme::gold_text(t),
                ],
                t.surface,
            )
        };
        let color = |index: u8| palette[usize::from(index) % palette.len()];
        let x = |lane: usize| PAD + lane as f32 * LANE_W + LANE_W / 2.0;
        let mid = height / 2.0;
        let node_x = x(row.node);

        for lane in 0..row.before.len().max(row.after.len()) {
            let before = row.before.get(lane).and_then(|slot| slot.as_ref());
            let after = row.after.get(lane).and_then(|slot| slot.as_ref());
            let lane_x = x(lane);
            match (before, after) {
                (Some(slot), Some(_)) => {
                    p.line((lane_x, 0.0), (lane_x, height), 2.0, color(slot.color))
                }
                (Some(slot), None) => {
                    let to = if lane == row.node { lane_x } else { node_x };
                    p.line((lane_x, 0.0), (to, mid), 2.0, color(slot.color));
                }
                (None, Some(slot)) => {
                    let from = if lane == row.node { lane_x } else { node_x };
                    p.line((from, mid), (lane_x, height), 2.0, color(slot.color));
                }
                (None, None) => {}
            }
        }

        let node = Rect::new(node_x - NODE_R, mid - NODE_R, NODE_R * 2.0, NODE_R * 2.0);
        if row.merge {
            p.rounded(node, NODE_R, surface);
            p.circle((node_x, mid), NODE_R - 1.0, 2.0, color(row.color));
        } else {
            p.rounded(node, NODE_R, color(row.color));
        }
    });
}
