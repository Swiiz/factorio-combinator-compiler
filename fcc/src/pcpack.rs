//! PC-signal packing as maximum bipartite matching (Kuhn's algorithm).
//!
//! Left = variable slots (p/q halves), right = bundle PC signals; an edge
//! exists iff the bundle never touches the variable. A maximum matching packs
//! the maximum number of halves onto PC signals, which is provably optimal.

/// Returns the matching as (left index, right index) pairs.
pub fn maximum_matching(
    n_left: usize,
    n_right: usize,
    edges: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let mut adj: Vec<Vec<usize>> = vec![vec![]; n_left];
    for (l, r) in edges {
        if *l >= n_left || *r >= n_right {
            continue;
        }
        adj[*l].push(*r);
    }
    let mut match_r: Vec<Option<usize>> = vec![None; n_right];
    let mut match_l: Vec<Option<usize>> = vec![None; n_left];
    for u in 0..n_left {
        let mut seen = vec![false; n_right];
        try_kuhn(u, &adj, &mut match_r, &mut seen, &mut match_l);
    }
    let mut out = vec![];
    for (r, l) in match_r.iter().enumerate() {
        if let Some(l) = l {
            out.push((*l, r));
        }
    }
    out.sort();
    out
}

fn try_kuhn(
    u: usize,
    adj: &[Vec<usize>],
    match_r: &mut [Option<usize>],
    seen: &mut [bool],
    match_l: &mut [Option<usize>],
) -> bool {
    for &v in &adj[u] {
        if seen[v] {
            continue;
        }
        seen[v] = true;
        if match_r[v].is_none() || try_kuhn(match_r[v].unwrap(), adj, match_r, seen, match_l) {
            match_r[v] = Some(u);
            match_l[u] = Some(v);
            return true;
        }
    }
    false
}
