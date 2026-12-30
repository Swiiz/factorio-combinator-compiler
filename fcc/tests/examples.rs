//! Every program in the top-level `examples/` directory (the ones the online
//! IDE lists) must compile with both backends, and the backends must agree.
//! Adding an example needs no change here.

use fcc::ir::Lang;
use fcc::pipeline::{compile_source, CompileOpts, Compiled};
use fcc::sim;
use std::collections::HashMap;
use std::path::PathBuf;

/// Too large for the debug-build test run; `cargo test -- --ignored` covers them.
const LARGE: [&str; 2] = ["doom.c", "doom_small.c"];

fn examples(large: bool) -> Vec<(String, String, Lang)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples");
    let mut found = vec![];
    for entry in std::fs::read_dir(&dir).expect("examples directory") {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let lang = match path.extension().and_then(|e| e.to_str()) {
            Some("c") => Lang::C,
            Some("asm") => Lang::Asm,
            _ => continue,
        };
        if LARGE.contains(&name.as_str()) == large {
            found.push((name, std::fs::read_to_string(&path).unwrap(), lang));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn build(name: &str, src: &str, lang: Lang, single: bool, lanes: u32) -> Compiled {
    let opts = CompileOpts {
        lang,
        single,
        lanes,
        ..Default::default()
    };
    compile_source(src, &opts)
        .unwrap_or_else(|e| panic!("{name} (single={single}, lanes={lanes}): {e}"))
}

/// The variables of a program that halts with all inputs at zero.
fn final_state(c: &Compiled) -> Option<Vec<(String, i64)>> {
    let pins: HashMap<String, i64> = c
        .machine
        .ports
        .ins
        .iter()
        .map(|(k, _)| (k.clone(), 0))
        .collect();
    let run = sim::fast_run(&c.machine, pins, 200_000);
    run.halted.then(|| {
        let value =
            |v: &str| run.p.get(v).copied().unwrap_or(0) - run.q.get(v).copied().unwrap_or(0);
        c.machine
            .ports
            .outs
            .iter()
            .map(|o| (o.v.clone(), value(&o.v)))
            .collect()
    })
}

#[test]
fn every_example_compiles_and_backends_agree() {
    for (name, src, lang) in examples(false) {
        let single = build(&name, &src, lang, true, 1);
        assert!(
            !single.stats.contains_key("single.fallback"),
            "{name}: fell back to the multi-combinator backend"
        );
        for lanes in [1, 4] {
            let multi = build(&name, &src, lang, false, lanes);
            assert_eq!(
                final_state(&single),
                final_state(&multi),
                "{name}: final outputs differ at {lanes} lanes"
            );
        }
    }
}

#[test]
#[ignore = "takes minutes"]
fn large_examples_compile_with_the_default_backend() {
    for (name, src, lang) in examples(true) {
        let c = build(&name, &src, lang, true, 1);
        assert!(
            !c.stats.contains_key("single.fallback"),
            "{name}: fell back"
        );
    }
}
