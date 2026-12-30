//! Signal-flow and layout analysis of the compiled `Machine`.
//!
//! Produces the structured data the IDE uses to render signal-flow diagrams,
//! variable-to-signal mappings, bundle layouts, and PC-signal usage.

use crate::ir::{Comb, Machine, Net};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

/// Analysis of a compiled machine.
#[derive(Clone, Debug, Serialize, Default)]
pub struct MachineAnalysis {
    /// Variables and their assigned signals (p/q halves).
    pub variables: BTreeMap<String, VariableInfo>,
    /// Bundles and their ops/arms.
    pub bundles: Vec<BundleInfo>,
    /// PC signals and which bundles they address.
    pub pc_signals: Vec<PcSignalInfo>,
    /// ROM decoders and their guards.
    pub rom_decoders: Vec<RomDecoderInfo>,
    /// Total combinator count (excluding ROM decoders).
    pub decider_count: usize,
    /// Total signal count.
    pub signal_count: usize,
    /// Variables that are inputs (read from pins).
    pub input_variables: HashSet<String>,
    /// Variables that are outputs (written to devices/wires).
    pub output_variables: HashSet<String>,
}

/// One variable's signal assignment and usage.
#[derive(Clone, Debug, Serialize, Default)]
pub struct VariableInfo {
    /// Variable name.
    pub name: String,
    /// P-signal (positive half).
    pub p_signal: Option<SignalRef>,
    /// Q-signal (negative half, None for single-combinator variables).
    pub q_signal: Option<SignalRef>,
    /// Whether this variable is single-pair (only P).
    pub single: bool,
    /// Whether the variable is an input port.
    pub is_input: bool,
    /// Whether the variable is an output.
    pub is_output: bool,
}

/// Reference to a signal used in the machine.
#[derive(Clone, Debug, Serialize)]
pub struct SignalRef {
    /// Signal type (virtual, item, fluid, recipe, entity, …).
    pub ty: String,
    /// Signal name.
    pub name: String,
    /// Signal quality.
    pub quality: String,
    /// Network: "red", "green", or "rom".
    pub net: String,
}

/// One bundle's ops and arms.
#[derive(Clone, Debug, Serialize)]
pub struct BundleInfo {
    /// Bundle index.
    pub index: usize,
    /// Entry instruction index.
    pub entry: usize,
    /// Number of operations.
    pub op_count: usize,
    /// Number of branch arms.
    pub arm_count: usize,
    /// Whether the bundle is sealed.
    pub sealed: bool,
    /// Variables written by this bundle.
    pub writes: Vec<String>,
}

/// One PC signal.
#[derive(Clone, Debug, Serialize)]
pub struct PcSignalInfo {
    /// Bundle index this PC signal addresses.
    pub bundle: usize,
    /// Signal reference.
    pub signal: SignalRef,
    /// Select id (the constant value the PC holds when active).
    pub select_id: i64,
}

/// One ROM decoder.
#[derive(Clone, Debug, Serialize)]
pub struct RomDecoderInfo {
    /// Decoder index.
    pub index: usize,
    /// Number of guard conditions.
    pub guard_count: usize,
    /// Number of output rows.
    pub row_count: usize,
    /// Signals written by this decoder.
    pub outputs: Vec<String>,
}

/// Analyze a `Machine` into structured IDE-facing data.
pub fn analyze(machine: &Machine) -> MachineAnalysis {
    let mut analysis = MachineAnalysis::default();

    // Variable -> signal mapping.
    let mut variables: BTreeMap<String, VariableInfo> = BTreeMap::new();
    for v in &machine.order {
        let p = machine.px.get(v).map(|s| signal_ref(s, Net::Red));
        let q = machine.qx.get(v).map(|s| signal_ref(s, Net::Green));
        let single = machine.single.contains(v);
        variables.insert(
            v.clone(),
            VariableInfo {
                name: v.clone(),
                p_signal: p,
                q_signal: q,
                single,
                is_input: false,
                is_output: false,
            },
        );
    }

    // Mark inputs/outputs from ports.
    for (name, _sig) in &machine.ports.ins {
        if let Some(info) = variables.get_mut(name) {
            info.is_input = true;
        }
        analysis.input_variables.insert(name.clone());
    }
    for out in &machine.ports.outs {
        if let Some(info) = variables.get_mut(&out.v) {
            info.is_output = true;
        }
        analysis.output_variables.insert(out.v.clone());
    }

    analysis.variables = variables;
    analysis.signal_count = machine.dict.len();

    // Bundles.
    let mut bundles: Vec<BundleInfo> = vec![];
    for (i, bu) in machine.bundles.iter().enumerate() {
        let writes: Vec<String> = bu
            .ops
            .iter()
            .map(|o| o.x.clone())
            .collect::<HashSet<String>>()
            .into_iter()
            .collect();
        bundles.push(BundleInfo {
            index: i,
            entry: bu.e,
            op_count: bu.ops.len(),
            arm_count: bu.arms.len(),
            sealed: bu.sealed,
            writes,
        });
    }
    analysis.bundles = bundles;

    // PC signals.
    let mut pc_signals: Vec<PcSignalInfo> = vec![];
    for (k, sig) in machine.p.iter().enumerate() {
        pc_signals.push(PcSignalInfo {
            bundle: k,
            signal: signal_ref(sig, Net::Red),
            select_id: 2 * k as i64 + 2,
        });
    }
    analysis.pc_signals = pc_signals;

    // ROM decoders.
    let mut rom_decoders: Vec<RomDecoderInfo> = vec![];
    for (i, c) in machine.combs.iter().enumerate() {
        if c.rom {
            let outputs: Vec<String> = c.rows.iter().map(|r| r.sig.name.clone()).collect();
            rom_decoders.push(RomDecoderInfo {
                index: i,
                guard_count: c.conds.len(),
                row_count: c.rows.len(),
                outputs,
            });
        }
    }
    analysis.rom_decoders = rom_decoders;

    analysis.decider_count = machine.combs.len() - machine.combs.iter().filter(|c| c.rom).count();
    analysis
}

/// Build a `SignalRef` from a `Signal` and network.
fn signal_ref(sig: &crate::ir::Signal, net: Net) -> SignalRef {
    SignalRef {
        ty: sig.ty.as_str().to_string(),
        name: sig.name.clone(),
        quality: sig.quality.clone(),
        net: match net {
            Net::Red => "red".into(),
            Net::Green => "green".into(),
            Net::Rom => "rom".into(),
        },
    }
}

/// Extract condition literals from a comb for signal-flow edges.
pub fn comb_condition_signals(comb: &Comb) -> Vec<String> {
    comb.conds
        .iter()
        .filter_map(|c| match &c.left {
            crate::ir::Operand::Sig(s, _) => Some(s.name.clone()),
            _ => None,
        })
        .collect()
}
