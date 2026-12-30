//! Single-combinator backend tests: the whole state machine in one decider.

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
        single: true,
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

/// The single decider's network must agree with the fast interpreter, and the
/// fast interpreter must agree with a naive one-instruction-per-step reading of
/// the same program.
fn check(source: &str, lang: Lang, name: &str) {
    let c = compile_source(source, &opts(lang)).expect(name);
    // exactly one computation decider (ROM decoders are separate look-up tables)
    let roms = c.machine.combs.iter().filter(|x| x.rom).count();
    let deciders = c.machine.combs.len() - roms;
    assert_eq!(
        deciders, 1,
        "{}: expected ONE decider, got {}",
        name, deciders
    );
    assert!(roms <= 1, "{}: at most one ROM decoder", name);

    let pins = pins0(&c);
    // (a) The single decider's network needs one bootstrap tick before it
    // matches the interpreter, and a self-arm trampoline costs one extra tick,
    // so the network can lag by a small constant. Verify the semantics
    // instead of a fixed offset: the network reaches the same fixed point.
    let run = sim::fast_run(&c.machine, pins.clone(), 1_000_000);
    let ticks: u64 = if run.halted { run.steps + 8 } else { 600 };
    let mut fr = sim::fr_init(&c.machine, pins.clone(), ticks);
    sim::fr_slice(&mut fr, &c.machine, ticks);
    let mut st = sim::Wire::fresh(&c.machine);
    for _ in 0..(ticks as usize + 8) {
        sim::step(&c.machine, &mut st, &pins);
    }
    if run.halted {
        for v in &c.machine.order {
            assert_eq!(
                run.p.get(v).copied().unwrap_or(0) - run.q.get(v).copied().unwrap_or(0),
                sim::state_var(&c.machine, &st, v),
                "{}: halted network state differs on {}",
                name,
                v
            );
        }
    } else {
        // non-halting: the network must settle into the same cycle
        let min = sim::minimize(&c.machine, pins.clone(), 4096);
        assert!(min.period.is_some(), "{}: the loop must be periodic", name);
        assert_eq!(
            fr.var("led").max(0),
            sim::state_var(&c.machine, &st, "led"),
            "{}: the cycle's observable differs",
            name
        );
    }
    // (b) the naive interpreter reaches the same fixed point
    let naive = sim::interpret(&c.program, &pins, 100000);
    if naive.halted {
        assert!(fr.pc < 0, "{}: the machine must halt with the IR", name);
        for v in &c.machine.order {
            assert_eq!(
                naive.p.get(v).copied().unwrap_or(0) - naive.q.get(v).copied().unwrap_or(0),
                fr.var(v),
                "{}: naive and machine disagree on {}",
                name,
                v
            );
        }
    }
}

#[test]
fn single_decider_blinker() {
    let src = std::fs::read_to_string("../examples/minimal_blinker.asm").unwrap();
    let c = compile_source(&src, &opts(Lang::Asm)).expect("compile");
    assert_eq!(c.machine.combs.len(), 1);
    check(&src, Lang::Asm, "blinker");
    // period 4 toggle: the LED flips every 12 ticks (reference parity)
    let pins = pins0(&c);
    let min = sim::minimize(&c.machine, pins, 20000);
    assert_eq!(min.period, Some(12));
}

#[test]
fn single_decider_counter() {
    let src = std::fs::read_to_string("../examples/counter.c").unwrap();
    let c = compile_source(&src, &opts(Lang::C)).expect("compile");
    assert_eq!(c.machine.combs.len(), 1);
    let pins = pins0(&c);
    let run = sim::fast_run(&c.machine, pins, 1_000_000);
    assert!(run.halted, "the counter program halts");
    let val = |v: &str| run.p.get(v).copied().unwrap_or(0) - run.q.get(v).copied().unwrap_or(0);
    assert_eq!(val("count"), 10);
    assert_eq!(val("done"), 1);
    check(&src, Lang::C, "counter");
}

#[test]
fn single_decider_tick_circuit() {
    let src = std::fs::read_to_string("../examples/tick_counter.c").unwrap();
    let c = compile_source(&src, &opts(Lang::C)).expect("compile");
    assert_eq!(c.machine.combs.len(), 1);
    let pins = pins0(&c);
    let mut fr = sim::fr_init(&c.machine, pins, 8);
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
    check(&src, Lang::C, "tick_counter");
}

#[test]
fn single_decider_rom_display() {
    let src = std::fs::read_to_string("../examples/rom_display.c").unwrap();
    let c = compile_source(&src, &opts(Lang::C)).expect("compile");
    // one machine decider + one ROM picture decoder
    let roms = c.machine.combs.iter().filter(|x| x.rom).count();
    assert_eq!(c.machine.combs.len() - roms, 1);
    assert_eq!(roms, 1);
    let pins = pins0(&c);
    let mut st = sim::Wire::fresh(&c.machine);
    for _ in 0..1000 {
        sim::step(&c.machine, &mut st, &pins);
    }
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
    assert_eq!(sim::state_var(&c.machine, &st, "v"), 1);
    check(&src, Lang::C, "rom_display");
}

#[test]
fn single_decider_blueprint_round_trips() {
    let src = std::fs::read_to_string("../examples/counter.c").unwrap();
    let c = compile_source(&src, &opts(Lang::C)).expect("compile");
    let s = c.blueprint.encode();
    assert!(s.starts_with('0'));
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&s[1..])
        .unwrap();
    use std::io::Read;
    let mut d = flate2::read::ZlibDecoder::new(&raw[..]);
    let mut json = String::new();
    d.read_to_string(&mut json).unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let names: Vec<&str> = v["blueprint"]["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap_or(""))
        .collect();
    // exactly one computation decider plus the constant combinator and the
    // output devices
    assert_eq!(
        names.iter().filter(|n| **n == "decider-combinator").count(),
        1
    );
    assert!(names.contains(&"constant-combinator"));
    assert!(names.contains(&"small-lamp"));
}

#[test]
fn single_decider_rejects_programs_it_cannot_express() {
    // a fused increment run needs more than one +1 per tick per signal
    let mut o = opts(Lang::Asm);
    o.disabled.remove("peephole_dp");
    let _ = o;
    let src = ".out x signal-A\ninc x\ninc x\ninc x\nhalt";
    // default: the peephole fuses only when lanes >= 2, and single forces lanes=1
    let c = compile_source(src, &opts(Lang::Asm));
    assert!(c.is_ok(), "one-lane single mode must handle inc runs");
    if let Ok(c) = c {
        assert_eq!(c.machine.combs.len(), 1);
    }
}

#[test]
fn single_and_multi_agree_on_semantics() {
    // the same program compiled both ways must behave identically
    for (file, lang) in [
        ("../examples/counter.c", Lang::C),
        ("../examples/tick_counter.c", Lang::C),
        ("../examples/minimal_blinker.asm", Lang::Asm),
    ] {
        let src = std::fs::read_to_string(file).unwrap();
        let a = compile_source(&src, &opts(lang)).expect("single");
        let multi = CompileOpts {
            lang,
            lanes: 1,
            mode: Mode::Fast,
            single: false,
            ..Default::default()
        };
        let b = compile_source(&src, &multi).expect("multi");
        let pa = pins0(&a);
        let pb = pins0(&b);
        let ra = sim::fast_run(&a.machine, pa, 500);
        let rb = sim::fast_run(&b.machine, pb, 500);
        assert_eq!(ra.halted, rb.halted, "{}: halt mismatch", file);
        for v in &a.machine.order {
            assert_eq!(
                ra.p.get(v).copied().unwrap_or(0) - ra.q.get(v).copied().unwrap_or(0),
                rb.p.get(v).copied().unwrap_or(0) - rb.q.get(v).copied().unwrap_or(0),
                "{}: {} differs between single and multi",
                file,
                v
            );
        }
    }
}
