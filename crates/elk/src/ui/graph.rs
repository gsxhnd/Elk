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

/// A lane, waiting for the commit it is to draw next.
#[derive(Clone, Copy)]
struct Slot<'a> {
    oid: &'a str,
    color: u8,
}

/// One row of the graph: a commit and the lanes around it.
pub struct Row<'a> {
    pub commit: &'a CommitEntry,
    /// The lanes entering the row from above.
    before: Vec<Option<Slot<'a>>>,
    /// The lane the commit's own node is on.
    node: usize,
    /// The color of the node's lane.
    color: u8,
    /// The lanes leaving the row below.
    after: Vec<Option<Slot<'a>>>,
    /// Whether the commit has more than one parent.
    pub merge: bool,
}

/// Lays the commits out on lanes, in the order they are given.
pub fn layout<'a>(commits: &'a [CommitEntry]) -> Vec<Row<'a>> {
    let mut lanes: Vec<Option<Slot<'a>>> = Vec::new();
    let mut next_color = 0_u8;
    let mut rows = Vec::with_capacity(commits.len());

    for commit in commits {
        let before = lanes.clone();
        let waiting: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.is_some_and(|slot| slot.oid == commit.oid))
            .map(|(lane, _)| lane)
            .collect();

        // The first lane waiting for the commit carries it; without one it
        // opens a lane of its own.
        let node = match waiting.first() {
            Some(&lane) => lane,
            None => {
                let lane = free_lane(&mut lanes);
                lanes[lane] = Some(Slot {
                    oid: &commit.oid,
                    color: next_color,
                });
                next_color = next_color.wrapping_add(1);
                lane
            }
        };
        let color = lanes[node].map_or(0, |slot| slot.color);
        // The other lanes waiting for it end here, in this commit.
        for &lane in waiting.iter().skip(1) {
            lanes[lane] = None;
        }

        let mut first = true;
        for parent in &commit.parents {
            if first {
                lanes[node] = Some(Slot { oid: parent, color });
                first = false;
            } else if !lanes
                .iter()
                .any(|slot| slot.is_some_and(|slot| slot.oid == parent))
            {
                let lane = free_lane(&mut lanes);
                lanes[lane] = Some(Slot {
                    oid: parent,
                    color: next_color,
                });
                next_color = next_color.wrapping_add(1);
            }
        }
        if first {
            // A root commit: its lane ends here.
            lanes[node] = None;
        }

        rows.push(Row {
            commit,
            before,
            node,
            color,
            after: lanes.clone(),
            merge: commit.parents.len() > 1,
        });
    }
    rows
}

/// The number of lanes the rows need.
pub fn lanes(rows: &[Row<'_>]) -> usize {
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

/// Draws the lanes and the node of one row.
pub fn draw(ui: &mut Ui<'_>, row: &Row<'_>, lanes: usize, height: f32) {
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
            let before = row.before.get(lane).copied().flatten();
            let after = row.after.get(lane).copied().flatten();
            let lane_x = x(lane);
            match (before, after) {
                // A lane passing the row.
                (Some(slot), Some(_)) => {
                    p.line((lane_x, 0.0), (lane_x, height), 2.0, color(slot.color))
                }
                // A lane that ends in this commit.
                (Some(slot), None) => {
                    let to = if lane == row.node { lane_x } else { node_x };
                    p.line((lane_x, 0.0), (to, mid), 2.0, color(slot.color));
                }
                // A lane that starts at this commit.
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

/// The first free lane, or a new one at the end.
fn free_lane(lanes: &mut Vec<Option<Slot<'_>>>) -> usize {
    match lanes.iter().position(|slot| slot.is_none()) {
        Some(lane) => lane,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}
