//! Wasm bindings for `fcc`.
//!
//! Exposes the compiler pipeline to JavaScript so a browser-based IDE can
//! compile C/assembly source into Factorio 2.1 combinator blueprints without
//! installing anything. Progress is reported back to JS through a callback,
//! which the IDE uses to animate a loading bar.
//!
//! Data crosses the wasm/JS boundary via `serde_wasm_bindgen` (JSON-like
//! serialization). Analysis tooling lives behind `fcc`'s `visuals` feature.

use fcc::codegen::Mode;
use fcc::ir::Lang;
use fcc::pass::Progress;
use fcc::pass::ProgressCb;
use fcc::pipeline::{compile_source, CompileOpts};
use fcc::visuals::{self, BlueprintAnalysis, MachineAnalysis, PassTimelineReport};
use js_sys::Function;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

// ----------------------------------------------------------------- options --

/// Compiler options exposed to JavaScript. Mirrors `fcc::pipeline::CompileOpts`
/// but uses only serde-friendly types.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompileOptions {
    pub lang: String,
    pub lanes: u32,
    pub mode: String,
    pub pack: bool,
    pub qualities: bool,
    pub matching: bool,
    pub budget: usize,
    pub single: bool,
    pub verbose: bool,
    pub rom_runtime: bool,
}

impl Default for CompileOptions {
    fn default() -> Self {
        CompileOptions {
            lang: "c".into(),
            lanes: 1,
            mode: "fast".into(),
            pack: true,
            qualities: false,
            matching: true,
            budget: 0,
            single: true,
            verbose: false,
            rom_runtime: true,
        }
    }
}

fn parse_lang(s: &str) -> Lang {
    match s {
        "asm" | "assembly" | "a" => Lang::Asm,
        _ => Lang::C,
    }
}

fn parse_mode(s: &str) -> Mode {
    match s {
        "safe" | "s" => Mode::Safe,
        _ => Mode::Fast,
    }
}

impl From<CompileOptions> for CompileOpts {
    fn from(o: CompileOptions) -> Self {
        CompileOpts {
            lang: parse_lang(&o.lang),
            lanes: o.lanes.max(1),
            mode: parse_mode(&o.mode),
            pack: o.pack,
            qualities: o.qualities,
            matching: o.matching,
            budget: o.budget,
            single: o.single,
            verbose: o.verbose,
            progress: None,
            disabled: std::collections::HashSet::new(),
            fold_cap: 100000,
            rom_runtime: o.rom_runtime,
        }
    }
}

// ------------------------------------------------------------- results -----

/// Compilation result, including IDE analysis data.
#[derive(Clone, Debug, Serialize)]
pub struct CompileResult {
    pub ok: bool,
    pub error: String,
    pub asm: String,
    pub blueprint: String,
    pub stats: BTreeMap<String, String>,
    pub combinators: u32,
    pub bundles: u32,
    pub signals: u32,
    pub verbose_events: Vec<WasmVerboseEvent>,
    /// Blueprint structural analysis (visuals feature).
    pub blueprint_analysis: Option<BlueprintAnalysis>,
    /// Machine signal-flow analysis (visuals feature).
    pub machine_analysis: Option<MachineAnalysis>,
    /// Pass timeline / performance analysis (visuals feature).
    pub pass_timeline: Option<PassTimelineReport>,
}

// Re-export verbose event types so JS can construct/inspect them if needed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WasmVerboseMetric {
    pub label: String,
    pub value: String,
    pub highlight: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WasmVerboseEvent {
    pub pass: String,
    pub step: u32,
    pub detail: String,
    pub elapsed_ms: u64,
    pub metrics: Vec<WasmVerboseMetric>,
}

// --------------------------------------------------------------- version ----

/// The compiler version.
#[wasm_bindgen]
pub fn fcc_version() -> String {
    fcc::VERSION.to_string()
}

/// The standard library source (stdlib.c).
#[wasm_bindgen]
pub fn fcc_stdlib() -> String {
    fcc::STDLIB.to_string()
}

// ------------------------------------------------------------ compilation --

/// Compile source code into a blueprint.
///
/// `opts` is a JS object (deserialized via serde_wasm_bindgen).
/// `progress_cb` is invoked on every progress update as `(fraction, label)`.
/// Returns a JS object (the serialized `CompileResult`).
#[wasm_bindgen]
pub fn compile_wasm(
    source: &str,
    opts: JsValue,
    progress_cb: Option<Function>,
) -> Result<JsValue, JsValue> {
    let co: CompileOptions =
        serde_wasm_bindgen::from_value(opts).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut ropts: CompileOpts = co.into();

    if let Some(cb) = progress_cb {
        let f: ProgressCb = Box::new(move |frac: f64, label: &str| {
            let _ = cb.call2(
                &JsValue::NULL,
                &JsValue::from_f64(frac),
                &JsValue::from_str(label),
            );
        });
        let prog = Progress::new();
        prog.with_callback(f);
        ropts.progress = Some(prog);
    }

    let result = compile_source(source, &ropts);

    let res = match result {
        Ok(c) => {
            let machine = &c.machine;

            let stats_obj: BTreeMap<String, String> = c.stats.clone();

            let verbose_events: Vec<WasmVerboseEvent> = c
                .verbose_events
                .iter()
                .map(|ev| WasmVerboseEvent {
                    pass: ev.pass.clone(),
                    step: ev.step as u32,
                    detail: ev.detail.clone(),
                    elapsed_ms: ev.elapsed_ms as u64,
                    metrics: ev
                        .metrics
                        .iter()
                        .map(|m| WasmVerboseMetric {
                            label: m.label.clone(),
                            value: m.value.clone(),
                            highlight: m.highlight,
                        })
                        .collect(),
                })
                .collect();

            // IDE analysis data (visuals feature).
            let blueprint_json: serde_json::Value =
                serde_json::from_str(&c.blueprint.json.to_string()).unwrap_or_default();
            let blueprint_analysis = Some(visuals::blueprint::analyze(&blueprint_json));
            let machine_analysis = Some(visuals::machine::analyze(machine));
            let pass_timeline = if !c.verbose_events.is_empty() {
                Some(visuals::pass_timeline::analyze(&c.verbose_events))
            } else {
                None
            };

            CompileResult {
                ok: true,
                error: String::new(),
                asm: c.asm,
                blueprint: c.blueprint.encode(),
                stats: stats_obj,
                combinators: machine.combs.len() as u32,
                bundles: machine.bundles.len() as u32,
                signals: machine.dict.len() as u32,
                verbose_events,
                blueprint_analysis,
                machine_analysis,
                pass_timeline,
            }
        }
        Err(e) => CompileResult {
            ok: false,
            error: e,
            asm: String::new(),
            blueprint: String::new(),
            stats: BTreeMap::new(),
            combinators: 0,
            bundles: 0,
            signals: 0,
            verbose_events: vec![],
            blueprint_analysis: None,
            machine_analysis: None,
            pass_timeline: None,
        },
    };

    serde_wasm_bindgen::to_value(&res).map_err(|e| JsValue::from_str(&e.to_string()))
}
