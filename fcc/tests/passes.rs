//! Unit tests for every pass: input IR, expected output IR, property check.

use fcc::asm;
use fcc::codegen::Mode;
use fcc::ir::{Lang, Op, Program};
use fcc::pass::{Pass, PassCtx};
use fcc::passes;
use fcc::pipeline::CompileOpts;
use fcc::sat::{solve, Cnf, SatResult};

fn ctx() -> PassCtx {
    let mut c = PassCtx::new();
    c.lanes = 1;
    c.mode = Mode::Fast;
    c
}

fn parse_asm(s: &str) -> Program {
    asm::parse(s).expect("parse")
}

#[test]
fn parse_resolves_labels_and_prologue() {
    let p = parse_asm(".var x = 2\njz x, end\ninc y\nend: halt");
    assert_eq!(p.ins.len(), 5);
    assert!(matches!(p.ins[0], Op::Inc(ref v) if v == "x"));
    assert!(matches!(p.ins[1], Op::Inc(ref v) if v == "x"));
    match p.ins[2] {
        Op::Jz(ref v, t) => {
            assert_eq!(v, "x");
            assert_eq!(t, 4);
        }
        _ => panic!("expected jz"),
    }
}

#[test]
fn c_frontend_compiles_a_loop() {
    let src = "int main(){ int i; for(i=0;i<3;i++){} }";
    let asm_txt = fcc::cfront::tick::ccomp(src, fcc::STDLIB, 100000).expect("ccomp");
    let p = asm::parse(&asm_txt).expect("parse");
    assert!(p.ins.iter().any(|o| matches!(o, Op::Jz(..))));
    assert!(p.ins.iter().any(|o| matches!(o, Op::Dec(_))));
}

#[test]
fn const_prop_folds_a_known_branch() {
    let mut p = parse_asm(".var x = 0\njz x, end\ninc y\nend: halt");
    let mut c = ctx();
    passes::const_prop::ConstPropPass.run(&mut p, &mut c);
    let folded = p
        .ins
        .iter()
        .any(|o| matches!(o, Op::Jmp(_)) || matches!(o, Op::Jnz(..)));
    assert!(folded, "const_prop should fold the branch: {:?}", p.ins);
}

#[test]
fn const_regs_bakes_a_constant_register() {
    let mut p = parse_asm(".in p signal-P\n.var k = 4\njgtv k, big, p\ninc y\nbig: halt");
    let mut c = ctx();
    passes::const_regs::ConstRegsPass.run(&mut p, &mut c);
    assert_eq!(p.cregs.get("k").copied(), Some(4));
    assert!(!p.ins.iter().any(|o| matches!(o, Op::Inc(v) if v == "k")));
}

#[test]
fn const_regs_refuses_a_modified_register() {
    let mut p = parse_asm(".in p signal-P\n.var k = 4\njgtv k, big, p\ninc k\nbig: halt");
    let mut c = ctx();
    passes::const_regs::ConstRegsPass.run(&mut p, &mut c);
    assert!(
        p.cregs.is_empty(),
        "a register written later must not be a creg"
    );
}

#[test]
fn dce_removes_dead_and_unreachable_work() {
    let mut p = parse_asm("jmp a\ninc dead\na: inc live\nhalt");
    let mut c = ctx();
    c.out_live.insert("live".into());
    passes::dce::DcePass.run(&mut p, &mut c);
    assert!(!p.ins.iter().any(|o| matches!(o, Op::Inc(v) if v == "dead")));
    assert!(p.ins.iter().any(|o| matches!(o, Op::Inc(v) if v == "live")));
}

#[test]
fn peephole_fuses_increment_runs_when_lanes_allow() {
    let mut p = parse_asm("inc t\ninc t\ninc t\nhalt");
    let mut c = ctx();
    c.lanes = 2;
    passes::peephole::PeepholePass.run(&mut p, &mut c);
    assert_eq!(p.ins.len(), 2);
    match p.ins[0] {
        Op::Add(ref v, k) => {
            assert_eq!(v, "t");
            assert_eq!(k, 3);
        }
        _ => panic!("expected add t 3, got {:?}", p.ins),
    }
}

#[test]
fn peephole_keeps_runs_unfused_with_one_lane() {
    let mut p = parse_asm("inc t\ninc t\ninc t\nhalt");
    let mut c = ctx();
    c.lanes = 1;
    passes::peephole::PeepholePass.run(&mut p, &mut c);
    assert_eq!(p.ins.len(), 4, "one lane must not fuse: {:?}", p.ins);
}

#[test]
fn peephole_cancels_inc_dec_pairs() {
    let mut p = parse_asm("inc x\ndec x\nhalt");
    let mut c = ctx();
    passes::peephole::PeepholePass.run(&mut p, &mut c);
    assert_eq!(p.ins.len(), 1);
    assert!(matches!(p.ins[0], Op::Halt));
}

#[test]
fn peephole_threads_jmp_to_next() {
    let mut p = parse_asm("jmp n\nn: halt");
    let mut c = ctx();
    passes::peephole::PeepholePass.run(&mut p, &mut c);
    assert_eq!(p.ins.len(), 1);
    assert!(matches!(p.ins[0], Op::Halt));
}

#[test]
fn peephole_merges_adds_of_the_same_variable() {
    let mut p = parse_asm("inc u\ninc t\ninc t\nhalt");
    let mut c = ctx();
    c.lanes = 2;
    passes::peephole::PeepholePass.run(&mut p, &mut c);
    // the net effect on t is +2, whether or not the run was fused
    let adds: i64 = p
        .ins
        .iter()
        .filter(|o| matches!(o, Op::Inc(v) if v == "t") || matches!(o, Op::Add(v, _) if v == "t"))
        .map(|o| match o {
            Op::Add(_, k) => *k,
            Op::Inc(_) => 1,
            _ => 0,
        })
        .sum();
    assert_eq!(adds, 2, "{:?}", p.ins);
    // and u is untouched
    assert!(p.ins.iter().any(|o| matches!(o, Op::Inc(v) if v == "u")));
}

#[test]
fn jump_thread_follows_jump_chains() {
    let mut p = parse_asm("jmp a\na: jmp b\nb: halt");
    let mut c = ctx();
    passes::jump_thread::JumpThreadPass.run(&mut p, &mut c);
    let jmps = p.ins.iter().filter(|o| matches!(o, Op::Jmp(_))).count();
    assert!(jmps <= 1, "expected a collapsed chain, got {:?}", p.ins);
}

#[test]
fn jump_thread_inverts_conditional_over_jump() {
    let mut p = parse_asm("jz x, n\njmp far\nn: halt\nfar: halt");
    let mut c = ctx();
    passes::jump_thread::JumpThreadPass.run(&mut p, &mut c);
    assert!(
        p.ins.iter().any(|o| matches!(o, Op::Jnz(..))),
        "the conditional should invert: {:?}",
        p.ins
    );
}

#[test]
fn bundle_cuts_a_loop_into_a_self_arming_bundle() {
    let mut p = parse_asm("top: jz t, out\ndec t\njmp top\nout: halt");
    let mut c = ctx();
    passes::bundle::BundlePass.run(&mut p, &mut c);
    assert_eq!(p.bundles.len(), 1);
    assert_eq!(p.bundles[0].e, 0);
    assert!(
        p.bundles[0].arms.iter().any(|a| a.t == 0),
        "the backward jump re-enters bundle 0 as a self-arm"
    );
    assert!(p.bundles[0].arms.iter().any(|a| a.t < 0), "halt arm");
}

#[test]
fn bundle_collects_parallel_ops() {
    // ops on distinct variables land in the same bundle (one tick); the lane
    // index is per-variable, so they may share a lane slot
    let mut p = parse_asm("inc a\ninc b\nhalt");
    let mut c = ctx();
    c.lanes = 2;
    passes::bundle::BundlePass.run(&mut p, &mut c);
    assert_eq!(p.bundles.len(), 1);
    assert_eq!(p.bundles[0].ops.len(), 2);
    // the fast interpreter applies both ops in the single tick
    let vars: Vec<&str> = p.bundles[0].ops.iter().map(|o| o.x.as_str()).collect();
    assert!(vars.contains(&"a") && vars.contains(&"b"));
}

#[test]
fn bundle_fuses_a_run_of_the_same_variable() {
    // the reference fuses a repeated increment run into one stepped op on a
    // dedicated lane; the machine then adds 3 to t in a single tick. The
    // sealed bundle cuts, so the halt that follows is its own bundle.
    let mut p = parse_asm("inc t\ninc t\ninc t\nhalt");
    let mut c = ctx();
    c.lanes = 2;
    passes::bundle::BundlePass.run(&mut p, &mut c);
    assert_eq!(p.bundles.len(), 2);
    let total: i64 = p.bundles[0]
        .ops
        .iter()
        .map(|o| match o.k {
            fcc::ir::BOpKind::P { step, .. } => step,
            _ => 0,
        })
        .sum();
    assert_eq!(
        total, 3,
        "the machine adds 3 to t in one tick: {:?}",
        p.bundles[0].ops
    );
    assert_eq!(p.bundles[0].arms[0].t, 1);
    assert_eq!(p.bundles[1].arms[0].t, -1, "the second bundle halts");
}

#[test]
fn bdd_rebuild_never_grows_the_table() {
    let onset: Vec<u64> = vec![0b000, 0b001, 0b010, 0b011, 0b100];
    let (cubes, _size) = fcc::bdd::compress(&onset, 3);
    assert!(cubes.len() <= onset.len());
    for m in &onset {
        assert!(cubes.iter().any(|c| c.covers(*m)), "{} must be rebuilt", m);
    }
}

#[test]
fn lane_select_keeps_the_requested_count_when_it_fits() {
    let src = std::fs::read_to_string("../examples/counter.c").unwrap();
    let c = fcc::pipeline::compile_source(
        &src,
        &CompileOpts {
            lang: Lang::C,
            lanes: 1,
            budget: 0,
            single: false,
            ..Default::default()
        },
    )
    .expect("compile");
    assert_eq!(c.machine.bundles.len(), 24);
}

#[test]
fn a_binding_signal_budget_is_an_error() {
    let src = std::fs::read_to_string("../examples/rom_display.c").unwrap();
    let build = |budget| {
        fcc::pipeline::compile_source(
            &src,
            &CompileOpts {
                lang: Lang::C,
                budget,
                ..Default::default()
            },
        )
    };
    let error = build(40).map(|_| ()).expect_err("must not fit in 40");
    assert!(error.contains("signal budget exceeded"), "{error}");
    assert!(build(10_000).is_ok());
}

#[test]
fn mode_select_agrees_with_the_network() {
    let src = std::fs::read_to_string("../examples/counter.c").unwrap();
    let c = fcc::pipeline::compile_source(
        &src,
        &CompileOpts {
            lang: Lang::C,
            lanes: 1,
            single: false,
            ..Default::default()
        },
    )
    .expect("compile");
    use fcc::sim;
    use std::collections::HashMap;
    let pins: HashMap<String, i64> = c
        .machine
        .ports
        .ins
        .iter()
        .map(|(k, _)| (k.clone(), 0))
        .collect();
    let mut fr = sim::fr_init(&c.machine, pins.clone(), 300);
    sim::fr_slice(&mut fr, &c.machine, 300);
    let mut st = sim::Wire::fresh(&c.machine);
    for _ in 0..301 {
        sim::step(&c.machine, &mut st, &pins);
    }
    for v in &c.machine.order {
        assert_eq!(fr.var(v), sim::state_var(&c.machine, &st, v), "{}", v);
    }
}

#[test]
fn wire_layout_snake_order_joins_neighbours() {
    let v = passes::wire_layout::snake(3, 2);
    assert_eq!(v, vec![(0, 0), (1, 0), (2, 0), (2, 1), (1, 1), (0, 1)]);
    for w in v.windows(2) {
        let d = (w[0].0 as i64 - w[1].0 as i64).abs() + (w[0].1 as i64 - w[1].1 as i64).abs();
        assert_eq!(d, 1);
    }
}

#[test]
fn sat_equivalence_obligation_accepts_a_sound_rewrite() {
    // (A && x) || (A && !x) == A : the miter must be unsatisfiable
    let mut cnf = Cnf::new();
    let a = cnf.new_var();
    let x = cnf.new_var();
    let nx = cnf.not(x);
    let a1 = cnf.and(a, x);
    let a2 = cnf.and(a, nx);
    let left = cnf.or(a1, a2);
    let diff = cnf.xor(left, a);
    assert!(
        fcc::sat::miter_equivalent(&cnf, diff),
        "(A&&x)||(A&&!x) == A"
    );
}

#[test]
fn sat_rejects_an_unsound_rewrite() {
    let mut cnf = Cnf::new();
    let a = cnf.new_var();
    let b = cnf.new_var();
    let diff = cnf.xor(a, b);
    // a and b are independent, so the miter is satisfiable
    assert!(matches!(solve(&cnf, &[diff]), SatResult::Sat));
}

#[test]
fn sat_implies_checks_implication() {
    let mut cnf = Cnf::new();
    let a = cnf.new_var();
    let b = cnf.new_var();
    let ab = cnf.and(a, b);
    // (a && b) => a holds
    assert!(fcc::sat::implies(&cnf, ab, a));
    // a => (a && b) does not
    assert!(!fcc::sat::implies(&cnf, a, ab));
}

#[test]
fn bdd_compress_preserves_the_function() {
    // f(a,b,c) = 1 for 000,001,100,101  (c is irrelevant, b is fixed)
    let onset: Vec<u64> = vec![0b000, 0b001, 0b100, 0b101];
    let (cubes, _) = fcc::bdd::compress(&onset, 3);
    // every onset minterm is covered by some cube
    for m in &onset {
        assert!(
            cubes.iter().any(|c| c.covers(*m)),
            "{:08b} must be covered by some cube: {:?}",
            m,
            cubes
        );
    }
    // and no cube covers a zero minterm
    for m in 0u64..8 {
        if onset.contains(&m) {
            continue;
        }
        for c in &cubes {
            assert!(!c.covers(m), "cube covers the zero {:08b}: {:?}", m, c);
        }
    }
    // the BDD shares structure: fewer cubes than minterms
    assert!(cubes.len() < onset.len(), "the BDD must share: {:?}", cubes);
}

#[test]
fn miter_verifies_a_rewritten_program() {
    use fcc::miter;
    // a no-op is an equivalence-preserving rewrite
    let a = parse_asm("inc x\ninc x\ninc x\nhalt");
    let b = parse_asm("nop\ninc x\nnop\ninc x\ninc x\nhalt");
    let pins = std::collections::HashMap::new();
    assert!(miter::program_equiv(&a, &b, 3, &pins));
}

#[test]
fn miter_rejects_a_wrong_program() {
    use fcc::miter;
    // the second program writes x twice per step: the miter must see it
    let a = parse_asm(".out x signal-A\ninc x\nhalt");
    let b = parse_asm(".out x signal-A\ninc x\ninc x\nhalt");
    let pins = std::collections::HashMap::new();
    assert!(!miter::program_equiv(&a, &b, 2, &pins));
}
