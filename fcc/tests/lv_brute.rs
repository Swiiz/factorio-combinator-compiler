// Differential test: my fast `liveness` must equal a brute-force
// recomputation of the same fixpoint over string sets.
use fcc::ir::*;

fn brute(
    prog: &Program,
    out_live: &std::collections::HashSet<String>,
) -> (
    Vec<std::collections::HashSet<String>>,
    Vec<std::collections::HashSet<String>>,
) {
    let n = prog.ins.len();
    let mut li: Vec<std::collections::HashSet<String>> = vec![std::collections::HashSet::new(); n];
    let mut lo: Vec<std::collections::HashSet<String>> = vec![std::collections::HashSet::new(); n];
    let is_branch = |x: &Op| {
        matches!(
            x,
            Op::Jz(..)
                | Op::Jnz(..)
                | Op::JPin(..)
                | Op::JnPin(..)
                | Op::Jgtv { .. }
                | Op::Jltv { .. }
        )
    };
    loop {
        let mut changed = false;
        for i in (0..n).rev() {
            let x = &prog.ins[i];
            let t = match x {
                Op::Halt => None,
                Op::Jmp(t) => Some(*t),
                _ if is_branch(x) => match x {
                    Op::Jz(_, t)
                    | Op::Jnz(_, t)
                    | Op::JPin(_, t)
                    | Op::JnPin(_, t)
                    | Op::Jgtv { t, .. }
                    | Op::Jltv { t, .. } => Some(*t),
                    _ => unreachable!(),
                },
                _ => None,
            };
            let mut succs: Vec<usize> = vec![];
            if !matches!(x, Op::Halt | Op::Jmp(_)) && i + 1 < n {
                succs.push(i + 1);
            }
            if let Some(t) = t {
                if t < n && !succs.contains(&t) {
                    succs.push(t);
                }
            }
            let mut out = std::collections::HashSet::new();
            for j in succs {
                for v in &li[j] {
                    out.insert(v.clone());
                }
            }
            let mut inn = out.clone();
            let is_def = matches!(x, Op::Inc(_) | Op::Dec(_) | Op::Add(..));
            let is_use = is_def
                || matches!(
                    x,
                    Op::Jz(..) | Op::Jnz(..) | Op::Jgtv { .. } | Op::Jltv { .. }
                );
            let xv = match x {
                Op::Inc(v)
                | Op::Dec(v)
                | Op::Add(v, _)
                | Op::Jz(v, _)
                | Op::Jnz(v, _)
                | Op::Jgtv { x: v, .. }
                | Op::Jltv { x: v, .. } => Some(v.clone()),
                _ => None,
            };
            if let Some(v) = &xv {
                if is_def {
                    inn.remove(v);
                }
                if is_use && !out_live.contains(v) {
                    inn.insert(v.clone());
                }
            }
            if let Op::Tick(rules) = x {
                let mut tv = vec![];
                for r in rules {
                    tv.push(r.x.clone());
                    for l in &r.lits {
                        if let Some(x) = &l.x {
                            tv.push(x.clone());
                        }
                    }
                }
                for v in tv {
                    if !out_live.contains(&v) {
                        inn.insert(v);
                    }
                }
            }
            let neq = |a: &std::collections::HashSet<String>,
                       b: &std::collections::HashSet<String>| {
                a.len() != b.len() || a.iter().any(|v| !b.contains(v))
            };
            if neq(&inn, &li[i]) || neq(&out, &lo[i]) {
                changed = true;
            }
            li[i] = inn;
            lo[i] = out;
        }
        if !changed {
            break;
        }
    }
    (li, lo)
}

#[test]
fn liveness_matches_brute() {
    // deterministic pseudo-random programs
    let mut seed = 12345u64;
    let mut rnd = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for case in 0..200 {
        let n = 3 + rnd() % 25;
        let nv = 1 + rnd() % 6;
        let vars: Vec<String> = (0..nv).map(|i| format!("v{}", i)).collect();
        let mut ins = Vec::new();
        for _ in 0..n {
            let k = rnd() % 10;
            let v = vars[rnd() % nv].clone();
            let op = match k {
                0 => Op::Inc(v),
                1 => Op::Dec(v),
                2 => Op::Add(v, (rnd() % 5) as i64),
                3 => Op::Jz(v, rnd() % n),
                4 => Op::Jnz(v, rnd() % n),
                5 => Op::Jmp(rnd() % n),
                6 => Op::Nop,
                7 => Op::Halt,
                8 => Op::JPin(format!("s{}", rnd() % 3), rnd() % n),
                _ => Op::Jgtv {
                    x: v,
                    t: rnd() % n,
                    p: format!("s{}", rnd() % 3),
                },
            };
            ins.push(op);
        }
        let prog = Program {
            order: vars.clone(),
            ins,
            ports: Default::default(),
            cregs: Default::default(),
            init: Default::default(),
            src_name: format!("case{}", case),
            keep_vars: Default::default(),
            bundles: vec![],
            machine: None,
            lanes: 1,
            mode_fast: true,
            layout: None,
        };
        let out_live: std::collections::HashSet<String> =
            vars.iter().take(rnd() % nv + 1).cloned().collect();
        let (names, bins_in, bins_out) = fcc::opt::liveness_bits(&prog, &out_live);
        let (li, lo) = brute(&prog, &out_live);
        for i in 0..n {
            let mut mine = std::collections::HashSet::new();
            for k in bins_in[i].indices() {
                mine.insert(names[k].clone());
            }
            let mut theirs = std::collections::HashSet::new();
            for k in bins_out[i].indices() {
                theirs.insert(names[k].clone());
            }
            if mine != li[i] {
                let mut ctx = String::new();
                for j in 0..n {
                    ctx.push_str(&format!(
                        "\n  [{}] {:?} in={:?} out={:?}",
                        j, prog.ins[j], li[j], lo[j]
                    ));
                }
                panic!("case {} live_in[{}]{}", case, i, ctx);
            }
            assert_eq!(
                mine, li[i],
                "case {} live_in[{}] prog {:?}",
                case, i, prog.ins
            );
            assert_eq!(
                theirs, lo[i],
                "case {} live_out[{}] prog {:?}",
                case, i, prog.ins
            );
        }
    }
}
