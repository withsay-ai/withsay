//! Integer layout (design §9.1). Rows are taken from `node.row` (assigned by the builder); the
//! layout only turns (stage, row) into pixels and routes orthogonal edges in the gutters.
use std::collections::{BTreeMap, BTreeSet};
use withsay_lineage::{Doc, Stage};

pub const NODE_W: i32 = 200;
pub const NODE_H: i32 = 48;
pub const ROW_H: i32 = 64;
pub const COL_PITCH: i32 = 244;
pub const LEFT: i32 = 24;
pub const TOP: i32 = 32;
pub const PAGE_W: i32 = 1244;
/// An edge that would cross more rows than this is drawn as two numbered stubs.
pub const LONG_EDGE: u32 = 12;
const STUB: i32 = 14;

/// A node box in integer pixels.
pub struct NodeBox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Column 0..5 (stage order).
    pub col: u8,
    /// The row actually used (1-based).
    pub row: u32,
}

/// Which end of a long edge a stub is.
pub struct Stub {
    pub n: u32,
    pub at_source: bool,
}

/// An orthogonal edge path in integer pixels. A long edge yields two paths with the same `edge`.
pub struct EdgePath {
    /// Index into `doc.edges`.
    pub edge: usize,
    pub points: Vec<(i32, i32)>,
    pub stub: Option<Stub>,
}

pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub nodes: Vec<NodeBox>,
    pub edges: Vec<EdgePath>,
}

pub fn column(s: Stage) -> u8 {
    match s {
        Stage::Origin => 0,
        Stage::Found => 1,
        Stage::Action => 2,
        Stage::Output => 3,
        Stage::Now => 4,
    }
}

fn route(a: &NodeBox, b: &NodeBox, lane: i32) -> Vec<(i32, i32)> {
    let (ya, yb) = (a.y + NODE_H / 2, b.y + NODE_H / 2);
    if a.col < b.col {
        let (x0, x3) = (a.x + NODE_W, b.x);
        let t = x3 - 8 - 5 * lane;
        if ya == yb {
            vec![(x0, ya), (x3, yb)]
        } else {
            vec![(x0, ya), (t, ya), (t, yb), (x3, yb)]
        }
    } else if a.col > b.col {
        let (x0, x3) = (a.x, b.x + NODE_W);
        let t = x3 + 8 + 5 * lane;
        if ya == yb {
            vec![(x0, ya), (x3, yb)]
        } else {
            vec![(x0, ya), (t, ya), (t, yb), (x3, yb)]
        }
    } else {
        let x0 = a.x + NODE_W;
        let t = x0 + 6 + 4 * lane;
        vec![(x0, ya), (t, ya), (t, yb), (x0, yb)]
    }
}

/// Row/column boxes and edge paths in integer pixels.
pub fn layout(doc: &Doc) -> Layout {
    let mut taken: BTreeSet<(u8, u32)> = BTreeSet::new();
    let mut nodes = Vec::with_capacity(doc.nodes.len());
    let mut by_id: BTreeMap<&str, usize> = BTreeMap::new();
    let mut max_row = 0u32;
    for (i, n) in doc.nodes.iter().enumerate() {
        let col = column(n.stage);
        let mut row = n.row.max(1);
        while !taken.insert((col, row)) {
            row += 1;
        }
        max_row = max_row.max(row);
        by_id.insert(n.id.as_str(), i);
        nodes.push(NodeBox {
            x: LEFT + i32::from(col) * COL_PITCH,
            y: TOP + (row as i32 - 1) * ROW_H + (ROW_H - NODE_H) / 2,
            w: NODE_W,
            h: NODE_H,
            col,
            row,
        });
    }
    let mut edges = Vec::new();
    let mut stub_n = 0;
    for (i, e) in doc.edges.iter().enumerate() {
        let (Some(&fa), Some(&fb)) = (by_id.get(e.from.as_str()), by_id.get(e.to.as_str())) else {
            continue;
        };
        let (a, b) = (&nodes[fa], &nodes[fb]);
        let lane = (i % 4) as i32;
        let pts = route(a, b, lane);
        if a.row.abs_diff(b.row) > LONG_EDGE {
            stub_n += 1;
            let first = pts[0];
            let last = *pts.last().expect("route has points");
            let s_out = if a.col > b.col { -1 } else { 1 };
            let t_in = if a.col < b.col { -1 } else { 1 };
            let t_x = last.0;
            edges.push(EdgePath {
                edge: i,
                points: vec![first, (first.0 + s_out * STUB, first.1)],
                stub: Some(Stub {
                    n: stub_n,
                    at_source: true,
                }),
            });
            edges.push(EdgePath {
                edge: i,
                points: vec![(t_x + t_in * STUB, last.1), (t_x, last.1)],
                stub: Some(Stub {
                    n: stub_n,
                    at_source: false,
                }),
            });
        } else {
            edges.push(EdgePath {
                edge: i,
                points: pts,
                stub: None,
            });
        }
    }
    Layout {
        width: PAGE_W,
        height: TOP + max_row as i32 * ROW_H + 16,
        nodes,
        edges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_column_edges_stay_in_the_right_gutter() {
        let a = NodeBox {
            x: 24,
            y: 40,
            w: 200,
            h: 48,
            col: 0,
            row: 1,
        };
        let b = NodeBox {
            x: 24,
            y: 168,
            w: 200,
            h: 48,
            col: 0,
            row: 3,
        };
        let p = route(&a, &b, 1);
        assert_eq!(p.first().unwrap().0, 224);
        assert_eq!(p.last().unwrap().0, 224);
        assert!(p.iter().all(|q| q.0 >= 224));
    }
}
