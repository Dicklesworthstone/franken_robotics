//! Lightweight persistent-homology reachability analyzer: exact union-find `H_0` and
//! mod-2 boundary-matrix rank reduction `H_1` over a 2D Vietoris-Rips complex (`RCB-07D`).

/// Exact Betti numbers `(beta_0, beta_1)` of a Vietoris-Rips 2-skeleton at radius `epsilon`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BettiSummary {
    pub vertices: usize,
    pub edges: usize,
    pub triangles: usize,
    /// Number of connected components `H_0`.
    pub beta_0: usize,
    /// Number of independent 1-dimensional loops/holes `H_1` (mod 2).
    pub beta_1: usize,
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        self.parent[rb] = ra;
        true
    }
}

/// Compute exact mod-2 rank of the `d_2` boundary matrix (columns = triangles, rows = edges).
fn gf2_column_rank(num_edges: usize, tri_columns: &[[usize; 3]]) -> usize {
    if num_edges == 0 || tri_columns.is_empty() {
        return 0;
    }
    let words = num_edges.div_ceil(64);
    let mut basis: Vec<Option<Vec<u64>>> = vec![None; num_edges];
    let mut rank = 0usize;

    for &[e0, e1, e2] in tri_columns {
        let mut col = vec![0u64; words];
        for e in [e0, e1, e2] {
            col[e / 64] ^= 1u64 << (e % 64);
        }
        while let Some(pivot) = highest_set_bit(&col) {
            if let Some(ref bcol) = basis[pivot] {
                for (w, &bw) in col.iter_mut().zip(bcol.iter()) {
                    *w ^= bw;
                }
            } else {
                basis[pivot] = Some(col);
                rank += 1;
                break;
            }
        }
    }
    rank
}

fn highest_set_bit(words: &[u64]) -> Option<usize> {
    for (wi, &w) in words.iter().enumerate().rev() {
        if w != 0 {
            let bit = 63 - (w.leading_zeros() as usize);
            return Some(wi * 64 + bit);
        }
    }
    None
}

/// Compute exact `beta_0` (connected components) and `beta_1` (1-cycles / reachable-space holes)
/// for the Vietoris-Rips 2-skeleton of `points` at filtration radius `radius`.
#[must_use]
pub fn compute_rips_h0_h1(points: &[[f64; 2]], radius: f64) -> BettiSummary {
    let n = points.len();
    if n == 0 {
        return BettiSummary {
            vertices: 0,
            edges: 0,
            triangles: 0,
            beta_0: 0,
            beta_1: 0,
        };
    }
    if !radius.is_finite() || radius < 0.0 {
        return BettiSummary {
            vertices: n,
            edges: 0,
            triangles: 0,
            beta_0: n,
            beta_1: 0,
        };
    }
    let mut adj = vec![vec![None::<usize>; n]; n];
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut uf = UnionFind::new(n);
    let mut components = n;
    let dist_limit = radius * (1.0 + 1e-12);

    for i in 0..n {
        if !points[i][0].is_finite() || !points[i][1].is_finite() {
            continue;
        }
        for j in (i + 1)..n {
            if !points[j][0].is_finite() || !points[j][1].is_finite() {
                continue;
            }
            let dx = points[i][0] - points[j][0];
            let dy = points[i][1] - points[j][1];
            let dist = dx.hypot(dy);
            if dist.is_finite() && dist <= dist_limit {
                let eid = edges.len();
                edges.push((i, j));
                adj[i][j] = Some(eid);
                adj[j][i] = Some(eid);
                if uf.union(i, j) {
                    components -= 1;
                }
            }
        }
    }

    // Enumerate all 2-simplices (triangles) and build mod-2 boundary columns
    let mut tri_cols: Vec<[usize; 3]> = Vec::new();
    for i in 0..n {
        for j in (i + 1)..n {
            let Some(e_ij) = adj[i][j] else {
                continue;
            };
            for k in (j + 1)..n {
                if let (Some(e_ik), Some(e_jk)) = (adj[i][k], adj[j][k]) {
                    tri_cols.push([e_ij, e_ik, e_jk]);
                }
            }
        }
    }

    // By rank-nullity on the chain complex C_2 -> C_1 -> C_0:
    // rank(d_1) = V - beta_0
    // dim(ker d_1) = E - (V - beta_0)
    // beta_1 = dim(ker d_1) - rank(d_2)
    let rank_d1 = n - components;
    let ker_d1 = edges.len().saturating_sub(rank_d1);
    let rank_d2 = gf2_column_rank(edges.len(), &tri_cols);
    let beta_1 = ker_d1.saturating_sub(rank_d2);

    BettiSummary {
        vertices: n,
        edges: edges.len(),
        triangles: tri_cols.len(),
        beta_0: components,
        beta_1,
    }
}
