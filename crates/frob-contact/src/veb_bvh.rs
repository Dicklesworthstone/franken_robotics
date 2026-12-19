//! Cache-Oblivious Van Emde Boas (vEB) broadphase BVH with `<16`-body brute-force fallback (`RCB-07B`, `§7.2`).

/// 3D Axis-Aligned Bounding Box in meters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb3 {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb3 {
    #[must_use]
    pub const fn new(min: [f64; 3], max: [f64; 3]) -> Self {
        Self { min, max }
    }

    #[must_use]
    pub fn overlaps(self, other: Self) -> bool {
        self.min[0] <= other.max[0]
            && self.max[0] >= other.min[0]
            && self.min[1] <= other.max[1]
            && self.max[1] >= other.min[1]
            && self.min[2] <= other.max[2]
            && self.max[2] >= other.min[2]
    }

    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self {
            min: [
                self.min[0].min(other.min[0]),
                self.min[1].min(other.min[1]),
                self.min[2].min(other.min[2]),
            ],
            max: [
                self.max[0].max(other.max[0]),
                self.max[1].max(other.max[1]),
                self.max[2].max(other.max[2]),
            ],
        }
    }

    #[must_use]
    pub fn center(self, axis: usize) -> f64 {
        0.5 * self.min[axis] + 0.5 * self.max[axis]
    }
}

/// Threshold below which broadphase transparently uses brute-force pair testing (`§7.2`).
pub const VEB_BRUTE_FORCE_THRESHOLD: usize = 16;

/// Exact $O(N^2)$ brute-force overlapping pair oracle (canonical sorted `(i, j)` with `i < j`).
#[must_use]
pub fn brute_force_pairs(boxes: &[Aabb3]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            if boxes[i].overlaps(boxes[j]) {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

#[derive(Debug, Clone)]
struct TempNode {
    bounds: Aabb3,
    body: Option<usize>,
    left: Option<Box<TempNode>>,
    right: Option<Box<TempNode>>,
}

impl TempNode {
    fn height(&self) -> usize {
        let lh = self.left.as_ref().map_or(0, |l| l.height());
        let rh = self.right.as_ref().map_or(0, |r| r.height());
        1 + lh.max(rh)
    }
}

/// Contiguous node laid out in recursive Van Emde Boas (vEB) order.
#[derive(Debug, Clone, Copy, PartialEq)]
struct VebNode {
    bounds: Aabb3,
    body: Option<usize>,
    left: Option<usize>,
    right: Option<usize>,
}

/// Cache-Oblivious Van Emde Boas broadphase BVH (`§7.2`, `RCB-07B`).
#[derive(Debug, Clone)]
pub struct VebBvh {
    nodes: Vec<VebNode>,
    root: Option<usize>,
    body_count: usize,
    raw_boxes: Vec<Aabb3>,
}

impl VebBvh {
    /// Build a vEB-ordered BVH over `boxes` (falls back cleanly to brute-force when `len < 16`).
    #[must_use]
    pub fn build(boxes: &[Aabb3]) -> Self {
        let raw_boxes = boxes.to_vec();
        if boxes.len() < VEB_BRUTE_FORCE_THRESHOLD {
            return Self {
                nodes: Vec::new(),
                root: None,
                body_count: boxes.len(),
                raw_boxes,
            };
        }
        let mut indices: Vec<usize> = (0..boxes.len()).collect();
        let tree = build_temp_tree(boxes, &mut indices);
        let mut nodes = Vec::with_capacity(boxes.len() * 2);
        let root = Some(layout_veb(&tree, &mut nodes));
        Self {
            nodes,
            root,
            body_count: boxes.len(),
            raw_boxes,
        }
    }

    /// True when the BVH is using the `<16`-body brute-force fallback path.
    #[must_use]
    pub const fn uses_brute_force_fallback(&self) -> bool {
        self.root.is_none()
    }

    /// Number of flat vEB-ordered nodes stored contiguously.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Compute all canonical overlapping pairs `(i, j)` (`i < j`), guaranteed identical to
    /// [`brute_force_pairs`].
    #[must_use]
    pub fn query_overlapping_pairs(&self) -> Vec<(usize, usize)> {
        let Some(root_idx) = self.root else {
            return brute_force_pairs(&self.raw_boxes);
        };
        let mut pairs = Vec::new();
        for (body_id, &query_box) in self.raw_boxes.iter().enumerate() {
            self.query_rec(root_idx, body_id, query_box, &mut pairs);
        }
        pairs.sort_unstable();
        pairs.dedup();
        pairs
    }

    fn query_rec(
        &self,
        node_idx: usize,
        body_id: usize,
        query_box: Aabb3,
        out: &mut Vec<(usize, usize)>,
    ) {
        let node = self.nodes[node_idx];
        if !node.bounds.overlaps(query_box) {
            return;
        }
        if let Some(other) = node.body {
            if other > body_id {
                out.push((body_id, other));
            }
            return;
        }
        if let Some(l) = node.left {
            self.query_rec(l, body_id, query_box, out);
        }
        if let Some(r) = node.right {
            self.query_rec(r, body_id, query_box, out);
        }
    }

    #[must_use]
    pub const fn body_count(&self) -> usize {
        self.body_count
    }
}

fn build_temp_tree(boxes: &[Aabb3], indices: &mut [usize]) -> Box<TempNode> {
    if indices.len() == 1 {
        let idx = indices[0];
        return Box::new(TempNode {
            bounds: boxes[idx],
            body: Some(idx),
            left: None,
            right: None,
        });
    }
    let mut bounds = boxes[indices[0]];
    for &i in &indices[1..] {
        bounds = bounds.union(boxes[i]);
    }
    let ext = [
        0.5 * bounds.max[0] - 0.5 * bounds.min[0],
        0.5 * bounds.max[1] - 0.5 * bounds.min[1],
        0.5 * bounds.max[2] - 0.5 * bounds.min[2],
    ];
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
        0
    } else if ext[1] >= ext[2] {
        1
    } else {
        2
    };
    indices.sort_by(|&a, &b| {
        boxes[a]
            .center(axis)
            .total_cmp(&boxes[b].center(axis))
            .then_with(|| a.cmp(&b))
    });
    let mid = indices.len() / 2;
    let (left_idx, right_idx) = indices.split_at_mut(mid);
    let left = build_temp_tree(boxes, left_idx);
    let right = build_temp_tree(boxes, right_idx);
    Box::new(TempNode {
        bounds,
        body: None,
        left: Some(left),
        right: Some(right),
    })
}

/// Recursively lay out a binary BVH tree in Van Emde Boas order: split height `h` at `h/2`,
/// lay out the top subtree contiguously first, then each bottom subtree contiguously.
fn layout_veb(node: &TempNode, out: &mut Vec<VebNode>) -> usize {
    let h = node.height();
    if h <= 2 {
        let idx = out.len();
        out.push(VebNode {
            bounds: node.bounds,
            body: node.body,
            left: None,
            right: None,
        });
        let left_idx = node.left.as_ref().map(|l| layout_veb(l, out));
        let right_idx = node.right.as_ref().map(|r| layout_veb(r, out));
        out[idx].left = left_idx;
        out[idx].right = right_idx;
        return idx;
    }
    let split_depth = h / 2;
    let mut frontier: Vec<(usize, bool, &TempNode)> = Vec::new();
    let root_idx = layout_top_subtree(node, split_depth, out, &mut frontier);
    for (parent_idx, is_left, child) in frontier {
        let child_idx = layout_veb(child, out);
        if is_left {
            out[parent_idx].left = Some(child_idx);
        } else {
            out[parent_idx].right = Some(child_idx);
        }
    }
    root_idx
}

fn layout_top_subtree<'a>(
    node: &'a TempNode,
    remaining_depth: usize,
    out: &mut Vec<VebNode>,
    frontier: &mut Vec<(usize, bool, &'a TempNode)>,
) -> usize {
    let idx = out.len();
    out.push(VebNode {
        bounds: node.bounds,
        body: node.body,
        left: None,
        right: None,
    });
    if remaining_depth <= 1 {
        if let Some(l) = node.left.as_deref() {
            frontier.push((idx, true, l));
        }
        if let Some(r) = node.right.as_deref() {
            frontier.push((idx, false, r));
        }
        return idx;
    }
    if let Some(l) = node.left.as_deref() {
        let l_idx = layout_top_subtree(l, remaining_depth - 1, out, frontier);
        out[idx].left = Some(l_idx);
    }
    if let Some(r) = node.right.as_deref() {
        let r_idx = layout_top_subtree(r, remaining_depth - 1, out, frontier);
        out[idx].right = Some(r_idx);
    }
    idx
}
