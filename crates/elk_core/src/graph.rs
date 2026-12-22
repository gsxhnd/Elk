//! Commit-graph lane layout (docs/plan/03 "阶段 4：提交图谱").
//!
//! Pure functions only: given commits in graph order (newest first, parents
//! after children), decide which lane (column) each commit's node sits in and
//! which lanes are occupied at each row, so the view can draw branch lines.
//! Covered by snapshot-style tests below.

/// Minimal commit shape for layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphCommit {
    pub oid: String,
    /// Parent oids, first parent first.
    pub parents: Vec<String>,
}

/// Layout of one row (one commit) in the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowLayout {
    /// Lane (column) of this commit's node.
    pub lane: usize,
    /// Lanes occupied entering this row (drawn as vertical lines).
    pub active_before: Vec<usize>,
    /// Lanes occupied leaving this row.
    pub active_after: Vec<usize>,
    /// Lane each parent continues on: (parent oid, lane).
    pub parent_lanes: Vec<(String, usize)>,
}

/// Compute lane assignments for `commits` (newest first).
///
/// Algorithm: lanes hold the oid each column expects next. A commit node takes
/// the lowest lane already expecting it (or a fresh lane at the end); its first
/// parent continues in the same lane, other parents open new lanes unless a
/// lane already expects them.
pub fn layout(commits: &[GraphCommit]) -> Vec<RowLayout> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());

    for commit in commits {
        let occupied = |lanes: &[Option<String>]| -> Vec<usize> {
            lanes
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.is_some())
                .map(|(i, _)| i)
                .collect()
        };

        let active_before = occupied(&lanes);

        // Which lanes expect this commit?
        let mut matches: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.as_deref() == Some(commit.oid.as_str()))
            .map(|(i, _)| i)
            .collect();
        let lane = matches.first().copied().unwrap_or(lanes.len());
        if matches.is_empty() {
            lanes.push(None);
        }
        for m in &matches {
            lanes[*m] = None;
        }
        matches.clear();

        // Parents: first parent continues the lane; others join an expecting
        // lane or open a new one. When a parent is already expected on a
        // higher lane, the expectation moves down to the lower column so the
        // graph stays compact.
        let mut parent_lanes = Vec::with_capacity(commit.parents.len());
        for (i, parent) in commit.parents.iter().enumerate() {
            let existing = lanes
                .iter()
                .position(|slot| slot.as_deref() == Some(parent.as_str()));
            let pl = match (i, existing) {
                (0, Some(idx)) => {
                    let pl = idx.min(lane);
                    if pl == lane && idx != lane {
                        lanes[idx] = None;
                    }
                    lanes[pl] = Some(parent.clone());
                    pl
                }
                (_, Some(idx)) => idx,
                (0, None) => {
                    lanes[lane] = Some(parent.clone());
                    lane
                }
                (_, None) => {
                    lanes.push(Some(parent.clone()));
                    lanes.len() - 1
                }
            };
            parent_lanes.push((parent.clone(), pl));
        }

        // Trim trailing empty lanes so columns stay compact.
        while lanes.last().is_some_and(|slot| slot.is_none()) {
            lanes.pop();
        }

        rows.push(RowLayout {
            lane,
            active_before,
            active_after: occupied(&lanes),
            parent_lanes,
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(oid: &str, parents: &[&str]) -> GraphCommit {
        GraphCommit {
            oid: oid.to_string(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn lanes_of(rows: &[RowLayout]) -> Vec<usize> {
        rows.iter().map(|r| r.lane).collect()
    }

    #[test]
    fn linear_history_stays_in_one_lane() {
        let commits = vec![c("d", &["c"]), c("c", &["b"]), c("b", &["a"]), c("a", &[])];
        let rows = layout(&commits);
        assert_eq!(lanes_of(&rows), vec![0, 0, 0, 0]);
        for row in &rows {
            assert!(row.active_before.len() <= 1);
        }
    }

    #[test]
    fn simple_merge_reuses_lanes() {
        // d - c - b - a
        //      \\     /
        //        e --
        let commits = vec![
            c("d", &["c"]),
            c("c", &["b", "e"]),
            c("e", &["a"]),
            c("b", &["a"]),
            c("a", &[]),
        ];
        let rows = layout(&commits);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[1].lane, 0, "merge commit on main lane");
        assert_eq!(rows[1].parent_lanes, vec![("b".into(), 0), ("e".into(), 1)]);
        assert_eq!(rows[2].lane, 1, "side commit e on lane 1");
        assert_eq!(rows[3].lane, 0);
        assert_eq!(rows[4].lane, 0, "shared root a coalesces lanes");
        assert_eq!(rows[4].parent_lanes, Vec::<(String, usize)>::new());
    }

    #[test]
    fn parallel_branches_get_separate_lanes() {
        //   b   c      (two tips sharing root a)
        //    \\ /
        //     a
        let commits = vec![c("b", &["a"]), c("c", &["a"]), c("a", &[])];
        let rows = layout(&commits);
        assert_eq!(lanes_of(&rows), vec![0, 1, 0]);
        // Entering row c only lane 0 is live; c's node opens lane 1 and its
        // parent line immediately coalesces back into lane 0.
        assert_eq!(rows[1].active_before, vec![0]);
        assert_eq!(rows[1].active_after, vec![0]);
        assert_eq!(rows[1].parent_lanes, vec![("a".to_string(), 0)]);
    }

    #[test]
    fn lanes_are_reused_after_merge() {
        // f - e - d - a
        //      \\    /
        //        c - b... structure:
        // f(e), e(d, c), c(a), d(a? no d(b)), b(a), a()
        let commits = vec![
            c("f", &["e"]),
            c("e", &["d", "c"]),
            c("d", &["b"]),
            c("c", &["a"]),
            c("b", &["a"]),
            c("a", &[]),
        ];
        let rows = layout(&commits);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[1].lane, 0);
        assert_eq!(rows[2].lane, 0);
        assert_eq!(rows[3].lane, 1);
        assert_eq!(
            rows[4].lane, 0,
            "lane 1 freed after c, reused? no: b is on lane 0"
        );
        assert_eq!(rows[5].lane, 0);
    }

    #[test]
    fn snapshot_layout_oids() {
        // Stable snapshot of (oid, lane) pairs for the fixture below.
        let commits = vec![
            c("d", &["c"]),
            c("c", &["b", "e"]),
            c("e", &["a"]),
            c("b", &["a"]),
            c("a", &[]),
        ];
        let rows = layout(&commits);
        let pairs: Vec<(String, usize)> = commits
            .iter()
            .zip(rows.iter())
            .map(|(c, r)| (c.oid.clone(), r.lane))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("d".to_string(), 0),
                ("c".to_string(), 0),
                ("e".to_string(), 1),
                ("b".to_string(), 0),
                ("a".to_string(), 0),
            ]
        );
    }
}
