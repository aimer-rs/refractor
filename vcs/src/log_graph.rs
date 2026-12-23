//! Multi-lane commit graph layout (lane assignment, branch/merge edges, and color indices) for
//! the Git Log panel.

use super::log::LogCommit;

/// One curved or straight edge connecting a commit row to a parent lane below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub from_lane: usize,
    pub to_lane: usize,
    pub color_idx: usize,
}

/// Visual graph data for a single row in the commit log table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    /// Column index of this commit's dot.
    pub lane: usize,
    /// Palette color index for this commit's dot and primary line.
    pub color_idx: usize,
    /// Whether this commit is `HEAD` (drawn as a ringed node).
    pub is_head: bool,
    /// Active lanes passing straight through this row without touching the commit dot:
    /// `(lane, color_idx)`.
    pub pass_through: Vec<(usize, usize)>,
    /// Incoming edges from the previous row into this commit's `lane` (when a lane merges into
    /// this commit from above): `(from_lane, color_idx)`.
    pub edges_in: Vec<(usize, usize)>,
    /// Outgoing edges from this commit's `lane` (or continuing lanes) toward the next row below.
    pub edges_out: Vec<GraphEdge>,
    /// Total lane count active on this row (used to compute graph column width).
    pub lane_count: usize,
}

#[derive(Clone)]
struct ActiveLane {
    expected_oid: String,
    color_idx: usize,
}

/// Assigns lanes and edges to commits one at a time, newest first, so that a history read in pages is laid out in one piece:
/// a row never changes once it is made, and the next page goes on from the lanes the last one left open.
#[derive(Default)]
pub struct GraphLayout {
    active: Vec<Option<ActiveLane>>,
    next_color: usize,
}

impl GraphLayout {
    /// The row of `commit`. `visible_parents` are those of its parents that have a row further down, in the order the commit
    /// names them. One that has none (a filter hides it) must be left out, or its lane would stay open to the end.
    pub fn push(&mut self, commit: &LogCommit, visible_parents: &[&str]) -> GraphRow {
        let Self { active, next_color } = self;
        // Find all active lanes expecting this commit.
        let matching_lanes: Vec<usize> = active
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| {
                slot.as_ref()
                    .is_some_and(|l| l.expected_oid == commit.id)
                    .then_some(idx)
            })
            .collect();

        let (lane, color_idx, mut edges_in) = if let Some(&first) = matching_lanes.first() {
            let color = active[first]
                .as_ref()
                .expect("matched lane is occupied")
                .color_idx;
            let mut incoming = Vec::new();
            for &m in &matching_lanes {
                let c = active[m]
                    .as_ref()
                    .expect("matched lane is occupied")
                    .color_idx;
                incoming.push((m, c));
                if m != first {
                    active[m] = None;
                }
            }
            (first, color, incoming)
        } else {
            // New branch tip: pick first free slot or append a new lane.
            let slot = active
                .iter()
                .position(Option::is_none)
                .unwrap_or_else(|| {
                    active.push(None);
                    active.len() - 1
                });
            let color = *next_color;
            *next_color = next_color.wrapping_add(1);
            (slot, color, Vec::new())
        };

        // Ensure incoming vertical segment exists only for lanes that actually came from above.
        if matching_lanes.is_empty() {
            edges_in.clear();
        }

        // Record pass-through lanes (every other active lane that did not terminate here).
        let mut pass_through = Vec::new();
        for (idx, slot) in active.iter().enumerate() {
            if idx != lane
                && let Some(l) = slot
            {
                pass_through.push((idx, l.color_idx));
            }
        }

        let mut edges_out = Vec::new();
        if visible_parents.is_empty() {
            active[lane] = None;
        } else {
            // First parent continues in `lane` with `color_idx` unless another active lane
            // already tracks it, in which case we route into that lane and free `lane`.
            let first_parent = visible_parents[0];
            if let Some(existing) = active
                .iter()
                .enumerate()
                .find_map(|(idx, slot)| {
                    (idx != lane
                        && slot
                            .as_ref()
                            .is_some_and(|l| l.expected_oid == first_parent))
                    .then_some(idx)
                })
            {
                edges_out.push(GraphEdge {
                    from_lane: lane,
                    to_lane: existing,
                    color_idx,
                });
                active[lane] = None;
            } else {
                active[lane] = Some(ActiveLane {
                    expected_oid: first_parent.to_owned(),
                    color_idx,
                });
                edges_out.push(GraphEdge {
                    from_lane: lane,
                    to_lane: lane,
                    color_idx,
                });
            }

            // Additional parents (merge commit): connect to existing lane or allocate a new lane.
            for parent_oid in visible_parents.iter().skip(1) {
                if let Some((existing, existing_color)) =
                    active
                        .iter()
                        .enumerate()
                        .find_map(|(idx, slot)| {
                            slot.as_ref().and_then(|l| {
                                (l.expected_oid == *parent_oid).then_some((idx, l.color_idx))
                            })
                        })
                {
                    edges_out.push(GraphEdge {
                        from_lane: lane,
                        to_lane: existing,
                        color_idx: existing_color,
                    });
                } else {
                    let p_lane = active
                        .iter()
                        .position(Option::is_none)
                        .unwrap_or_else(|| {
                            active.push(None);
                            active.len() - 1
                        });
                    let p_color = *next_color;
                    *next_color = next_color.wrapping_add(1);
                    active[p_lane] = Some(ActiveLane {
                        expected_oid: (*parent_oid).to_owned(),
                        color_idx: p_color,
                    });
                    edges_out.push(GraphEdge {
                        from_lane: lane,
                        to_lane: p_lane,
                        color_idx: p_color,
                    });
                }
            }
        }

        // Trim trailing empty lanes so the graph compacts gracefully.
        while active.last().is_some_and(Option::is_none) {
            active.pop();
        }

        let max_used = active
            .len()
            .max(lane + 1)
            .max(
                edges_out
                    .iter()
                    .map(|e| e.from_lane.max(e.to_lane) + 1)
                    .max()
                    .unwrap_or(0),
            )
            .max(
                edges_in
                    .iter()
                    .map(|&(l, _)| l + 1)
                    .max()
                    .unwrap_or(0),
            );

        GraphRow {
            lane,
            color_idx,
            is_head: commit.is_head,
            pass_through,
            edges_in,
            edges_out,
            lane_count: max_used,
        }
    }
}

/// The rows of `commits`, newest first, as the whole of what is shown.
#[cfg(any(test, feature = "test-util"))]
pub fn compute_graph_layout(commits: &[LogCommit]) -> Vec<GraphRow> {
    let visible: std::collections::HashSet<&str> = commits.iter().map(|c| c.id.as_str()).collect();
    let mut layout = GraphLayout::default();
    commits
        .iter()
        .map(|commit| {
            let parents: Vec<&str> = commit
                .parents
                .iter()
                .map(String::as_str)
                .filter(|parent| visible.contains(parent))
                .collect();
            layout.push(commit, &parents)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &[&str], is_head: bool) -> LogCommit {
        LogCommit {
            id: id.to_owned(),
            short_id: id[..id.len().min(8)].to_owned(),
            parents: parents
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            subject: id.to_owned(),
            body: String::new(),
            author_name: "Dev".to_owned(),
            author_email: "dev@example.com".to_owned(),
            time_seconds: 0,
            refs: Vec::new(),
            is_head,
        }
    }

    #[test]
    fn linear_history_stays_in_lane_zero() {
        let commits = vec![
            commit("c3", &["c2"], true),
            commit("c2", &["c1"], false),
            commit("c1", &[], false),
        ];
        let rows = compute_graph_layout(&commits);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.lane == 0));
        assert!(rows[0].is_head);
        assert_eq!(rows[0].edges_out.len(), 1);
        assert_eq!(rows[2].edges_out.len(), 0);
    }

    #[test]
    fn merge_commit_branches_into_second_lane_and_rejoins() {
        let commits = vec![
            commit("merge", &["main1", "feat1"], true),
            commit("feat1", &["base"], false),
            commit("main1", &["base"], false),
            commit("base", &[], false),
        ];
        let rows = compute_graph_layout(&commits);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[0].edges_out.len(), 2);
        assert_eq!(rows[0].edges_out[1].to_lane, 1);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[2].lane, 0);
        // `main1` routes directly into lane 1 where `base` is already tracked, then `base` lands in lane 1.
        assert_eq!(rows[2].edges_out.len(), 1);
        assert_eq!(rows[2].edges_out[0].to_lane, 1);
        assert_eq!(rows[3].lane, 1);
    }

    #[test]
    fn filtered_disconnected_commits_do_not_accumulate_dangling_lanes() {
        // Simulates a search filter where each matching commit's parent was filtered out.
        let commits = vec![
            commit("c10", &["c9"], false),
            commit("c7", &["c6"], false),
            commit("c3", &["c2"], false),
        ];
        let rows = compute_graph_layout(&commits);
        assert!(
            rows.iter()
                .all(|r| r.lane == 0 && r.lane_count == 1)
        );
        assert!(
            rows.iter()
                .all(|r| r.pass_through.is_empty() && r.edges_out.is_empty())
        );
    }
}
