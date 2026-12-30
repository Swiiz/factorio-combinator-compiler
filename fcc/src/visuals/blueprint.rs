//! Structural analysis of a compiled Factorio blueprint JSON.
//!
//! The blueprint JSON (produced by `Blueprint::encode` / `build`) is an
//! untyped `serde_json::Value`. This module walks it and produces the
//! structured statistics the IDE uses for its blueprint-analysis view:
//! entity counts by type, signal usage, wire topology, combinator condition
//! summaries, and an estimated tile footprint.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

/// Result of analyzing a blueprint JSON document.
#[derive(Clone, Debug, Serialize, Default)]
pub struct BlueprintAnalysis {
    /// Total number of entities placed.
    pub entity_count: usize,
    /// Entities grouped by Factorio entity name.
    pub entities_by_type: BTreeMap<String, usize>,
    /// Total number of circuit wires.
    pub wire_count: usize,
    /// Distinct signal names referenced anywhere in the blueprint.
    pub signal_count: usize,
    /// Signals used, with how many entities reference each.
    pub signals: BTreeMap<String, SignalUsage>,
    /// Combinator summaries (decider / arithmetic).
    pub combinators: Vec<CombinatorSummary>,
    /// Estimated footprint width / height in tiles (rough, from positions).
    pub footprint: Option<(f64, f64)>,
    /// Whether the blueprint contains a ROM decoder network.
    pub has_rom_network: bool,
}

/// How a single signal is used in the blueprint.
#[derive(Clone, Debug, Serialize, Default)]
pub struct SignalUsage {
    /// Number of entities that reference this signal.
    pub references: usize,
    /// Entity types that reference it (e.g. "decider-combinator").
    pub entity_types: HashSet<String>,
    /// Whether it appears as a constant output somewhere.
    pub is_constant_output: bool,
}

/// One combinator's high-level summary.
#[derive(Clone, Debug, Serialize)]
pub struct CombinatorSummary {
    /// Entity number.
    pub entity_number: usize,
    /// Kind: "decider" or "arithmetic".
    pub kind: String,
    /// Number of input conditions.
    pub condition_count: usize,
    /// Number of output rows.
    pub output_count: usize,
    /// Whether it has else_outputs.
    pub has_else: bool,
    /// Whether it is a ROM decoder (output on the "S"/Rom network).
    pub is_rom: bool,
}

/// Analyze a blueprint JSON value produced by `fcc::blueprint::build`.
pub fn analyze(value: &Value) -> BlueprintAnalysis {
    let mut analysis = BlueprintAnalysis::default();

    let bp = value.get("blueprint");
    let entities = bp
        .and_then(|b| b.get("entities"))
        .and_then(|e| e.as_array());
    let wires = bp.and_then(|b| b.get("wires")).and_then(|w| w.as_array());

    let mut entities_by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut signals: BTreeMap<String, SignalUsage> = BTreeMap::new();
    let mut combinators: Vec<CombinatorSummary> = vec![];
    let mut xs: Vec<f64> = vec![];
    let mut ys: Vec<f64> = vec![];

    if let Some(ents) = entities {
        analysis.entity_count = ents.len();
        for ent in ents {
            let name = ent.get("name").and_then(|n| n.as_str()).unwrap_or("?");
            *entities_by_type.entry(name.to_string()).or_insert(0) += 1;

            if let Some(pos) = ent.get("position") {
                if let Some(x) = pos.get("x").and_then(|v| v.as_f64()) {
                    xs.push(x);
                }
                if let Some(y) = pos.get("y").and_then(|v| v.as_f64()) {
                    ys.push(y);
                }
            }

            // Decider / arithmetic combinators: extract conditions and outputs.
            if let Some(cb) = ent.get("control_behavior") {
                if name == "decider-combinator" {
                    let conds = cb
                        .get("decider_conditions")
                        .and_then(|d| d.get("conditions"))
                        .and_then(|c| c.as_array())
                        .map(|c| c.len())
                        .unwrap_or(0);
                    let outputs = cb
                        .get("decider_conditions")
                        .and_then(|d| d.get("outputs"))
                        .and_then(|o| o.as_array())
                        .map(|o| o.len())
                        .unwrap_or(0);
                    let else_out = cb
                        .get("decider_conditions")
                        .and_then(|d| d.get("else_outputs"))
                        .and_then(|o| o.as_array())
                        .map(|o| o.len())
                        .unwrap_or(0);
                    let is_rom = signals_network_rom(ent);
                    combinators.push(CombinatorSummary {
                        entity_number: ent
                            .get("entity_number")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0) as usize,
                        kind: "decider".into(),
                        condition_count: conds,
                        output_count: outputs,
                        has_else: else_out > 0,
                        is_rom,
                    });
                    if is_rom {
                        analysis.has_rom_network = true;
                    }
                } else if name == "arithmetic-combinator" {
                    combinators.push(CombinatorSummary {
                        entity_number: ent
                            .get("entity_number")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0) as usize,
                        kind: "arithmetic".into(),
                        condition_count: 1,
                        output_count: 1,
                        has_else: false,
                        is_rom: false,
                    });
                }
            }

            // Collect signal references from filters (constant combinators) and
            // conditions / outputs (deciders / arithmetic).
            collect_signals(ent, &mut signals);
        }
    }

    analysis.entities_by_type = entities_by_type;
    analysis.combinators = combinators;

    if let Some(w) = wires {
        analysis.wire_count = w.len();
    }

    analysis.signal_count = signals.len();
    analysis.signals = signals;

    if !xs.is_empty() && !ys.is_empty() {
        let min_x = xs.iter().cloned().fold(f64::INFINITY, f64::min);
        let max_x = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_y = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        let max_y = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        analysis.footprint = Some((max_x - min_x + 1.0, max_y - min_y + 1.0));
    }

    analysis
}

/// Whether an entity's signals reference the Rom output network.
fn signals_network_rom(ent: &Value) -> bool {
    // ROM decoders emit on network "S" (red+green == 3). Check conditions and
    // outputs for network == 3 (both red and green).
    let networks = |v: &Value| -> bool {
        v.get("first_signal_networks")
            .and_then(|n| n.as_u64())
            .map(|n| n == 3)
            .unwrap_or(false)
            || v.get("networks")
                .and_then(|n| n.as_u64())
                .map(|n| n == 3)
                .unwrap_or(false)
    };
    let cb = match ent.get("control_behavior") {
        Some(cb) => cb,
        None => return false,
    };
    let conds = match cb
        .get("decider_conditions")
        .and_then(|d| d.get("conditions"))
        .and_then(|c| c.as_array())
    {
        Some(c) => c,
        None => return false,
    };
    conds.iter().any(networks)
}

/// Recursively collect signal references from an entity value.
fn collect_signals(ent: &Value, signals: &mut BTreeMap<String, SignalUsage>) {
    fn add_signal(
        signals: &mut BTreeMap<String, SignalUsage>,
        sig: &Value,
        entity_type: &str,
        is_const_output: bool,
    ) {
        let stype = sig.get("type").and_then(|t| t.as_str()).unwrap_or("?");
        let name = sig.get("name").and_then(|n| n.as_str()).unwrap_or("?");
        let quality = sig
            .get("quality")
            .and_then(|q| q.as_str())
            .unwrap_or("normal");
        let key = format!("{}:{}@{}", stype, name, quality);
        let entry = signals.entry(key).or_default();
        entry.references += 1;
        entry.entity_types.insert(entity_type.to_string());
        if is_const_output {
            entry.is_constant_output = true;
        }
    }

    let entity_type = ent.get("name").and_then(|n| n.as_str()).unwrap_or("?");

    // Constant combinator filters.
    if let Some(sections) = ent
        .get("control_behavior")
        .and_then(|c| c.get("sections"))
        .and_then(|s| s.get("sections"))
        .and_then(|s| s.as_array())
    {
        for section in sections {
            if let Some(filters) = section.get("filters").and_then(|f| f.as_array()) {
                for f in filters {
                    if let Some(sig) = f.get("signal") {
                        let is_const = f.get("comparator").and_then(|c| c.as_str()) == Some("=");
                        add_signal(signals, sig, entity_type, is_const);
                    }
                }
            }
        }
    }

    // Decider conditions: first_signal and second_signal.
    if let Some(conds) = ent
        .get("control_behavior")
        .and_then(|c| c.get("decider_conditions"))
        .and_then(|d| d.get("conditions"))
        .and_then(|c| c.as_array())
    {
        for cond in conds {
            if let Some(sig) = cond.get("first_signal") {
                add_signal(signals, sig, entity_type, false);
            }
            if let Some(sig) = cond.get("second_signal") {
                add_signal(signals, sig, entity_type, false);
            }
        }
    }

    // Decider / arithmetic outputs.
    for out_key in ["outputs", "else_outputs"] {
        if let Some(outputs) = ent
            .get("control_behavior")
            .and_then(|c| c.get("decider_conditions"))
            .and_then(|d| d.get(out_key))
            .and_then(|o| o.as_array())
        {
            for out in outputs {
                if let Some(sig) = out.get("signal") {
                    add_signal(signals, sig, entity_type, false);
                }
            }
        }
    }

    // Lamp colors (red/green/blue signals).
    if let Some(cb) = ent.get("control_behavior") {
        for color in ["red_signal", "green_signal", "blue_signal"] {
            if let Some(sig) = cb.get(color) {
                add_signal(signals, sig, entity_type, false);
            }
        }
    }

    // Recurse into nested objects to catch anything missed.
    if let Value::Object(map) = ent {
        for v in map.values() {
            if v.is_object() {
                collect_signals(v, signals);
            }
        }
    }
}
