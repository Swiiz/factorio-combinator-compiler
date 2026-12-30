//! Checks on the exported blueprint and regressions for in-game failures.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use base64::Engine;
use fcc::ir::Lang;
use fcc::pipeline::{compile_source, CompileOpts, Compiled};
use fcc::sim;
use serde_json::Value;

fn build(src: &str, single: bool) -> Compiled {
    let opts = CompileOpts {
        lang: Lang::C,
        single,
        ..Default::default()
    };
    compile_source(src, &opts).expect("compile")
}

fn decode(c: &Compiled) -> Value {
    let s = c.blueprint.encode();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&s[1..])
        .unwrap();
    let mut json = String::new();
    flate2::read::ZlibDecoder::new(&raw[..])
        .read_to_string(&mut json)
        .unwrap();
    serde_json::from_str::<Value>(&json).unwrap()["blueprint"].clone()
}

/// Only the expected entities, on the tile grid, without overlaps, and every
/// wire within the game's reach of 9 tiles.
fn check_layout(c: &Compiled) {
    let bp = decode(c);
    let mut at = HashMap::new();
    let mut tiles = HashSet::new();
    for e in bp["entities"].as_array().unwrap() {
        let name = e["name"].as_str().unwrap();
        assert!(
            !["arithmetic-combinator", "selector-combinator"].contains(&name),
            "{name} must not be emitted"
        );
        let x = e["position"]["x"].as_f64().unwrap();
        let y = e["position"]["y"].as_f64().unwrap();
        let height = if name == "decider-combinator" { 2 } else { 1 };
        let top = y - height as f64 / 2.0;
        assert_eq!((x - 0.5).fract(), 0.0, "{name} is off the grid at x={x}");
        assert_eq!(top.fract(), 0.0, "{name} is off the grid at y={y}");
        for dy in 0..height {
            let tile = ((x - 0.5) as i64, top as i64 + dy);
            assert!(tiles.insert(tile), "{name} overlaps at {tile:?}");
        }
        at.insert(e["entity_number"].as_u64().unwrap(), (x, y));
    }
    let constants = bp["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"] == "constant-combinator")
        .count();
    assert_eq!(constants, 1);
    for w in bp["wires"].as_array().unwrap() {
        let a = at[&w[0].as_u64().unwrap()];
        let b = at[&w[2].as_u64().unwrap()];
        let d = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        assert!(d <= 9.0, "wire of length {d}");
    }
}

fn settle(c: &Compiled, input: i64) -> sim::Wire {
    let pins: HashMap<String, i64> = c
        .machine
        .ports
        .ins
        .iter()
        .map(|(name, _)| (name.clone(), input))
        .collect();
    let mut st = sim::Wire::fresh(&c.machine);
    for _ in 0..3000 {
        sim::step(&c.machine, &mut st, &pins);
    }
    st
}

#[test]
fn examples_have_a_placeable_layout() {
    for name in ["counter", "tank_pump", "rom_display", "tiny_plot", "pong"] {
        let src = std::fs::read_to_string(format!("../examples/{name}.c")).unwrap();
        for single in [true, false] {
            check_layout(&build(&src, single));
        }
    }
}

#[test]
fn doom_examples_are_one_picture_decider_per_frame() {
    for (name, frames) in [("doom_small", 1), ("doom", 12)] {
        let src = std::fs::read_to_string(format!("../examples/{name}.c")).unwrap();
        let c = build(&src, true);
        assert_eq!(c.machine.combs.iter().filter(|x| x.rom).count(), frames);
        assert_eq!(c.machine.combs.len(), frames + 1);
        check_layout(&c);
    }
}

#[test]
fn inputs_are_a_disabled_constant_section() {
    let c = build(
        &std::fs::read_to_string("../examples/tank_pump.c").unwrap(),
        true,
    );
    let bp = decode(&c);
    let entities = bp["entities"].as_array().unwrap();
    let constant = entities
        .iter()
        .find(|e| e["name"] == "constant-combinator")
        .unwrap();
    let sections = constant["control_behavior"]["sections"]["sections"]
        .as_array()
        .unwrap();
    let inputs = sections.last().unwrap();
    assert_eq!(inputs["active"], false);
    assert_eq!(inputs["filters"].as_array().unwrap().len(), 1);
    assert_eq!(inputs["filters"][0]["name"], "signal-T");
    assert!(sections[..sections.len() - 1]
        .iter()
        .all(|s| s.get("active").is_none()));
}

/// Reading an input into a variable used to be removed as unreachable code.
#[test]
fn an_input_can_be_compared_with_a_variable() {
    let programs = [
        "int main(){ int x,i; for(i=0;i<9;i++) x++; if(lim > x) big=1; }",
        "int main(){ int y; y=read(lim); if(y > 9) big=1; }",
    ];
    for body in programs {
        let src = format!("#in lim signal-L\n#out big signal-B\nint big;\n{body}\n");
        for single in [true, false] {
            let c = build(&src, single);
            for (input, want) in [(0, 0), (9, 0), (10, 1), (40, 1)] {
                let st = settle(&c, input);
                assert_eq!(
                    sim::state_var(&c.machine, &st, "big"),
                    want,
                    "lim={input} single={single}: {body}"
                );
            }
        }
    }
}

/// `#out var signal` without a device puts the value on that signal.
#[test]
fn a_plain_output_is_on_its_signal_even_when_it_goes_down() {
    let src = "#out a signal-A\nint a;\nint main(){ int i; a=7; for(i=0;i<3;i++) a--; }\n";
    for single in [true, false] {
        let c = build(src, single);
        assert_eq!(c.machine.px["a"].name, "signal-A");
        assert_eq!(settle(&c, 0).m.get("v:signal-A"), Some(&4));
    }
}

#[test]
fn rgb_pixels_can_be_redrawn_and_cleared() {
    let src = "#screen s 3 1 rgb 1000\nint main(){ plot(s,0,0,7); plot(s,1,0,5); \
               plot(s,0,0,2); plot(s,1,0,0); plot(s,2,0,3); }\n";
    for single in [true, false] {
        let c = build(src, single);
        let st = settle(&c, 0);
        let lamp = |x: usize| {
            let key = c.machine.px[&format!("s_{x}_0")].key();
            st.m.get(&key).copied().unwrap_or(0)
        };
        assert_eq!([lamp(0), lamp(1), lamp(2)], [2000, 0, 3000]);
    }
}
