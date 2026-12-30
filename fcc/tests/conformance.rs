//! Pass-manager conformance: reordering the passes yields identical machine
//! semantics, verified by SAT (a bounded-equivalence miter over the two
//! machines' transition relations).

use fcc::codegen::Mode;
use fcc::ir::Lang;
use fcc::miter;
use fcc::pipeline::{compile_source, compile_source_ordered, CompileOpts};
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

/// Two machines are equivalent over `ticks` steps from equal initial states
/// with an equal (all-zero) input schedule.
fn equiv(a: &fcc::ir::Machine, b: &fcc::ir::Machine, ticks: usize) -> bool {
    miter::miter_equiv(a, b, ticks, &HashMap::new()).equivalent
}

fn same_by_simulation(a: &fcc::ir::Machine, b: &fcc::ir::Machine, ticks: u64) -> bool {
    let pins: HashMap<String, i64> = a.ports.ins.iter().map(|(k, _)| (k.clone(), 0)).collect();
    let mut fa = sim::fr_init(a, pins.clone(), ticks);
    let mut fb = sim::fr_init(b, pins.clone(), ticks);
    for t in 0..ticks {
        sim::fr_slice(&mut fa, a, t + 1);
        sim::fr_slice(&mut fb, b, t + 1);
    }
    a.order.iter().all(|v| fa.var(v) == fb.var(v)) && fa.pc == fb.pc
}

#[test]
fn reordering_passes_preserves_semantics() {
    // a permutation of the default order that keeps the asm tier together
    let order: &[&str] = &[
        "parse",
        "dce",
        "const_prop",
        "jump_thread",
        "peephole_dp",
        "const_regs",
        "bundle",
        "rom_compress",
        "lane_select",
        "mode_select",
        "wire_layout",
    ];
    for (file, lang) in [
        ("../examples/counter.c", Lang::C),
        ("../examples/tick_counter.c", Lang::C),
        ("../examples/minimal_blinker.asm", Lang::Asm),
    ] {
        let src = std::fs::read_to_string(file).unwrap();
        let a = compile_source(&src, &opts(lang)).expect("default order");
        let b = compile_source_ordered(&src, &opts(lang), order).expect("permuted order");
        // shapes may differ (a reordered pipeline is a different optimisation
        // schedule) but the machine semantics must not
        assert!(
            same_by_simulation(&a.machine, &b.machine, 400),
            "{}: permutation changed the simulated behaviour",
            file
        );
        // SAT verification over the first 24 ticks (bounded miter)
        assert!(
            equiv(&a.machine, &b.machine, 24),
            "{}: SAT miter found a divergence between the default and permuted pipelines",
            file
        );
    }
}

#[test]
fn disabling_passes_keeps_semantics() {
    // disabling individual asm-tier passes must not change the semantics
    for pass in ["const_prop", "dce", "peephole_dp", "jump_thread"] {
        let src = std::fs::read_to_string("../examples/counter.c").unwrap();
        let a = compile_source(&src, &opts(Lang::C)).expect("default");
        let mut o = opts(Lang::C);
        o.disabled.insert(pass.to_string());
        let b = compile_source(&src, &o).expect("disabled pass");
        assert!(
            same_by_simulation(&a.machine, &b.machine, 400),
            "disabling {} changed the behaviour",
            pass
        );
    }
}
