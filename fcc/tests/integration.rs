//! Integration tests: three example programs compile, simulate and match the
//! reference semantics over 1000 ticks.

use fcc::codegen::Mode;
use fcc::ir::Lang;
use fcc::pipeline::{compile_source, CompileOpts};
use fcc::sim;
use std::collections::HashMap;

fn opts(lang: Lang) -> CompileOpts {
    CompileOpts {
        lang,
        lanes: 1,
        mode: Mode::Fast,
        single: false,
        ..Default::default()
    }
}

fn pins0(c: &fcc::pipeline::Compiled) -> HashMap<String, i64> {
    c.machine
        .ports
        .ins
        .iter()
        .map(|(k, _)| (k.clone(), 0))
        .collect()
}

/// The compiled machine's fast interpreter must agree with the exact
/// combinator network (offset by the one bootstrap tick the network needs),
/// and both must agree with the naive one-instruction-per-step interpreter.
fn checked_machine(source: &str, lang: Lang, ticks: u64) -> fcc::pipeline::Compiled {
    let c = compile_source(source, &opts(lang)).expect("compile");
    let pins = pins0(&c);
    // (a) fast interpreter vs the exact network
    let mut fr = sim::fr_init(&c.machine, pins.clone(), ticks);
    let mut st = sim::Wire::fresh(&c.machine);
    for t in 0..ticks {
        sim::step(&c.machine, &mut st, &pins);
        sim::fr_slice(&mut fr, &c.machine, t + 1);
        if t + 1 >= ticks {
            break;
        }
    }
    sim::step(&c.machine, &mut st, &pins);
    for v in &c.machine.order {
        let a = fr.var(v);
        let b = sim::state_var(&c.machine, &st, v);
        assert_eq!(
            a, b,
            "network/fast interpreter disagree on {} after {} ticks",
            v, ticks
        );
    }
    // (b) the naive interpreter reaches the same fixed point
    let naive = sim::interpret(&c.program, &pins, 100000);
    let fast = sim::fast_run(&c.machine, pins.clone(), 100000);
    if naive.halted {
        assert!(fast.halted, "compiled machine must halt when the IR halts");
        for v in &c.machine.order {
            assert_eq!(
                naive.p.get(v).copied().unwrap_or(0) - naive.q.get(v).copied().unwrap_or(0),
                fast.p.get(v).copied().unwrap_or(0) - fast.q.get(v).copied().unwrap_or(0),
                "naive vs compiled machine disagree on {}",
                v
            );
        }
    }
    c
}

#[test]
fn counter_matches_reference_semantics() {
    let src = std::fs::read_to_string("../examples/counter.c").unwrap();
    let c = checked_machine(&src, Lang::C, 1000);
    let run = sim::fast_run(&c.machine, pins0(&c), 1_000_000);
    assert!(run.halted, "the counter program halts");
    let val = |v: &str| run.p.get(v).copied().unwrap_or(0) - run.q.get(v).copied().unwrap_or(0);
    assert_eq!(val("count"), 10);
    assert_eq!(val("done"), 1);
    assert_eq!(val("i"), 10);
    // the reference compiler's shape (deciders, bundles, signals)
    assert_eq!(c.machine.combs.len(), 2);
    assert_eq!(c.machine.bundles.len(), 24);
    // outputs sit on their own named signals, so they share none with the PC
    assert_eq!(c.machine.dict.len(), 27);
}

#[test]
fn tick_block_circuit_ticks_one_rule_per_tick() {
    let src = std::fs::read_to_string("../examples/tick_counter.c").unwrap();
    let c = checked_machine(&src, Lang::C, 1000);
    let pins = pins0(&c);
    let mut fr = sim::fr_init(&c.machine, pins, 1000);
    // one tick = one synchronous rule execution: (b0,b1) cycles with period 4
    let mut seen = vec![];
    for _ in 0..8 {
        let step = fr.c + 1;
        sim::fr_slice(&mut fr, &c.machine, step);
        seen.push((fr.var("b0"), fr.var("b1")));
    }
    assert_eq!(
        seen,
        vec![
            (1, 0),
            (0, 1),
            (1, 1),
            (0, 0),
            (1, 0),
            (0, 1),
            (1, 1),
            (0, 0)
        ]
    );
    let min = sim::minimize(&c.machine, pins0(&c), 20000);
    assert_eq!(min.period, Some(4));
    assert_eq!(c.machine.combs.len(), 2);
    assert_eq!(c.machine.bundles.len(), 1);
    assert_eq!(c.machine.dict.len(), 6);
}

#[test]
fn rom_display_drives_the_picture_net() {
    let src = std::fs::read_to_string("../examples/rom_display.c").unwrap();
    let c = checked_machine(&src, Lang::C, 1000);
    let pins = pins0(&c);
    let mut st = sim::Wire::fresh(&c.machine);
    for _ in 0..1000 {
        sim::step(&c.machine, &mut st, &pins);
    }
    // the ROM decider's constant output rows are the picture
    let rom = |v: &str| {
        let px = c.machine.px[v].key();
        st.s.get(&px).copied().unwrap_or(0)
    };
    let expected = [
        ("scr_0_0", 16711680),
        ("scr_1_0", 65280),
        ("scr_2_0", 255),
        ("scr_3_0", 16776960),
        ("scr_4_0", 16711935),
        ("scr_5_0", 65535),
        ("scr_6_0", 16777215),
        ("scr_7_0", 8396816),
    ];
    for (k, v) in expected {
        assert_eq!(rom(k), v, "pixel {} after 1000 ticks", k);
    }
    assert_eq!(rom("scr_0_1"), 0);
    assert_eq!(sim::state_var(&c.machine, &st, "v"), 1);
    assert_eq!(c.machine.combs.len(), 3);
    assert_eq!(c.machine.bundles.len(), 2);
    assert_eq!(c.machine.dict.len(), 67);
}

#[test]
fn blueprint_encodes_and_decodes() {
    let src = std::fs::read_to_string("../examples/counter.c").unwrap();
    let c = compile_source(&src, &opts(Lang::C)).expect("compile");
    let s = c.blueprint.encode();
    assert!(s.starts_with('0'));
    assert_eq!(c.blueprint.json["blueprint"]["item"], "blueprint");
    // zlib(json) round-trips
    let raw = base64_decode(&s[1..]);
    let json = inflate(&raw);
    assert!(json.contains("decider-combinator"));
    assert!(json.contains("constant-combinator"));
    let n = c.blueprint.entity_count();
    assert!(n >= 3);
}

fn base64_decode(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

fn inflate(data: &[u8]) -> String {
    use std::io::Read;
    let mut d = flate2::read::ZlibDecoder::new(data);
    let mut s = String::new();
    d.read_to_string(&mut s).unwrap();
    s
}
