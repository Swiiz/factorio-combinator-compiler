//! The pass manager: pluggable, ordered, idempotent passes communicating only
//! through `Program` and `PassCtx`.

use crate::codegen::Mode;
use crate::ir::{Op, Program};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
// `std::time::Instant` panics on wasm32-unknown-unknown (no clock in std), so
// the wasm build uses the `web-time` shim, which reads `performance.now()`.
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

/// Where a step of the compilation plan stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// not reached yet
    Pending,
    /// currently running
    Running,
    /// finished
    Done,
    /// gated off for this run (`--no-<pass>` or an opt-in pass)
    Skipped,
}

impl Phase {
    /// A one-character marker for the bar.
    pub fn mark(&self) -> char {
        match self {
            Phase::Pending => '.',
            Phase::Running => '>',
            Phase::Done => '+',
            Phase::Skipped => '-',
        }
    }
}

/// A single concrete measurement taken during one pass run.
#[derive(Clone, Debug, Serialize)]
pub struct VerboseMetric {
    pub label: String,
    pub value: String,
    /// when true, the number is a "highlight" showcasing the depth/amount of
    /// work the system did (rendered with a `★` marker in the report).
    pub highlight: bool,
}

/// One verbose step: what a pass concretely did, with real numbers.
#[derive(Clone, Debug)]
pub struct VerboseEvent {
    pub pass: String,
    pub step: usize,
    /// human-readable description of what happened
    pub detail: String,
    /// key measurements for this step
    pub metrics: Vec<VerboseMetric>,
    /// wall-clock time the pass took, in milliseconds
    pub elapsed_ms: u128,
}

/// A progress reporter for the loading bar.
///
/// It reports over a *plan*: the ordered list of compilation steps, each with a
/// title and an `x / n` item count. When no plan is installed the reporter
/// falls back to the legacy `(fraction, label)` pair.
#[derive(Clone)]
pub struct Progress {
    // Debug is implemented manually so the derive on CompileOpts still works.
    inner: std::sync::Arc<std::sync::Mutex<ProgressState>>,
}

impl std::fmt::Debug for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Progress").finish()
    }
}

/// A progress callback invoked on every update: `(fraction, label)`.
pub type ProgressCb = Box<dyn Fn(f64, &str) + Send + Sync>;

struct ProgressState {
    frac: f64,
    label: String,
    enabled: bool,
    steps: Vec<Step>,
    cur: usize,
    /// Optional callback invoked on every progress update: (fraction, label).
    cb: Option<ProgressCb>,
}

/// One step of the compilation plan, as shown on the loading bar.
#[derive(Clone, Debug)]
pub struct Step {
    pub title: String,
    /// items processed so far in the current run of the step
    pub done: usize,
    /// items the step processes in total
    pub total: usize,
    pub phase: Phase,
    /// how many times the step ran (the tier-0 fixpoint re-runs passes)
    pub runs: u32,
    /// accumulated wall-clock time of finished runs, in milliseconds
    pub elapsed_ms: u128,
    start: Option<Instant>,
    flushed: bool,
}

impl Step {
    fn new(title: &str) -> Step {
        Step {
            title: title.to_string(),
            done: 0,
            total: 1,
            phase: Phase::Pending,
            runs: 0,
            elapsed_ms: 0,
            start: None,
            flushed: false,
        }
    }

    /// Wall time for this step: accumulated finished runs plus, when the step
    /// is currently open, the time since it began.
    fn elapsed(&self) -> u128 {
        let mut e = self.elapsed_ms;
        if let Some(start) = self.start {
            e = e.saturating_add(start.elapsed().as_millis());
        }
        e
    }
    /// The `x / n` column of the bar.
    pub fn items(&self) -> String {
        let base = match self.phase {
            Phase::Skipped => "skipped".to_string(),
            _ => {
                let mut s = format!("{} / {}", self.done, self.total);
                let e = self.elapsed();
                if e > 0 {
                    s.push_str(&format!("  {}ms", e));
                }
                s
            }
        };
        if self.runs > 1 {
            format!("{} (x{})", base, self.runs)
        } else {
            base
        }
    }
    /// How far this step is, as a 0..1 fraction.
    pub fn fraction(&self) -> f64 {
        match self.phase {
            Phase::Done | Phase::Skipped => 1.0,
            _ if self.total > 0 => (self.done.min(self.total) as f64) / (self.total as f64),
            _ => 0.0,
        }
    }
}

impl Default for Progress {
    fn default() -> Self {
        Self::new()
    }
}

impl Progress {
    pub fn new() -> Progress {
        Progress {
            inner: std::sync::Arc::new(std::sync::Mutex::new(ProgressState {
                frac: 0.0,
                label: String::new(),
                enabled: true,
                steps: vec![],
                cur: 0,
                cb: None,
            })),
        }
    }
    pub fn disabled() -> Progress {
        Progress {
            inner: std::sync::Arc::new(std::sync::Mutex::new(ProgressState {
                frac: 0.0,
                label: String::new(),
                enabled: false,
                steps: vec![],
                cur: 0,
                cb: None,
            })),
        }
    }
    /// Attach a callback invoked on every progress update: `(fraction, label)`.
    pub fn with_callback(&self, cb: ProgressCb) {
        if let Ok(mut s) = self.inner.lock() {
            s.cb = Some(cb);
        }
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, ProgressState> {
        // a poisoned lock must not take the compiler down with it
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Install the plan: one title per step, in execution order.
    pub fn plan(&self, titles: &[String]) {
        let mut s = self.lock();
        if !s.enabled {
            return;
        }
        s.steps = titles.iter().map(|t| Step::new(t)).collect();
        s.cur = 0;
    }
    /// Begin step `i`; `total` is the number of items it will process.
    pub fn stage(&self, i: usize, title: &str, total: usize) {
        let mut s = self.lock();
        if !s.enabled {
            return;
        }
        if i >= s.steps.len() {
            return;
        }
        let frac = s.frac;
        let cb_opt = s.cb.take();
        {
            let st = &mut s.steps[i];
            if st.title.is_empty() {
                st.title = title.to_string();
            }
            st.total = total.max(1);
            st.done = 0;
            st.phase = Phase::Running;
            st.runs += 1;
            // a re-opened step (a second fixpoint round) prints again
            st.flushed = false;
            st.start = Some(Instant::now());
        }
        s.cur = i;
        let title_out = s.steps[i].title.clone();
        drop(s);
        if let Some(cb) = &cb_opt {
            cb(frac, &title_out);
        }
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.cb = cb_opt;
    }
    /// Report items processed within the current step.
    pub fn items(&self, done: usize, total: usize) {
        let mut s = self.lock();
        if !s.enabled {
            return;
        }
        let i = s.cur;
        if i >= s.steps.len() {
            return;
        }
        let st = &mut s.steps[i];
        if total > 0 {
            st.total = total;
        }
        let percent = |d: usize| d.saturating_mul(100) / st.total.max(1);
        let moved = percent(done) != percent(st.done);
        st.done = done;
        if st.phase == Phase::Pending {
            st.phase = Phase::Running;
        }
        if !moved {
            return;
        }
        // tell listeners how far this pass is, so long passes never look stalled
        let label = format!("{}: {}/{}", st.title, done, st.total);
        let (cb, frac) = (s.cb.take(), s.frac);
        drop(s);
        if let Some(cb) = &cb {
            cb(frac, &label);
        }
        self.lock().cb = cb;
    }
    /// Mark the current step finished, accumulating its wall time.
    pub fn finish(&self) {
        let mut s = self.lock();
        let i = s.cur;
        if i < s.steps.len() {
            let st = &mut s.steps[i];
            st.done = st.total;
            st.phase = Phase::Done;
            if let Some(start) = st.start.take() {
                st.elapsed_ms = st.elapsed_ms.saturating_add(start.elapsed().as_millis());
            }
        }
    }
    /// Mark the current step skipped.
    pub fn skip(&self) {
        let i = self.lock().cur;
        self.skip_at(i);
    }
    /// Mark step `i` skipped.
    pub fn skip_at(&self, i: usize) {
        let mut s = self.lock();
        if i < s.steps.len() {
            let st = &mut s.steps[i];
            st.phase = Phase::Skipped;
            st.start = None;
        }
    }
    /// Legacy: a bare `(fraction, label)` pair.
    pub fn report(&self, f: f64, label: &str) {
        let (cb_opt, frac, lbl) = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !s.enabled {
                return;
            }
            if f < s.frac {
                return;
            }
            s.frac = f;
            if !label.is_empty() {
                s.label = label.to_string();
            }
            (s.cb.take(), s.frac, s.label.clone())
        };
        if let Some(cb) = &cb_opt {
            cb(frac, &lbl);
        }
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.cb = cb_opt;
    }
    pub fn fraction(&self) -> f64 {
        let s = self.lock();
        if s.steps.is_empty() {
            return s.frac;
        }
        let acc: f64 = s.steps.iter().map(|st| st.fraction()).sum();
        (acc / s.steps.len() as f64).min(1.0)
    }
    pub fn label(&self) -> String {
        self.lock().label.clone()
    }
    /// The plan, for tests and reporters.
    pub fn steps(&self) -> Vec<Step> {
        self.lock().steps.clone()
    }
    /// The display width of a rendered line.
    pub fn width(&self) -> usize {
        let s = self.lock();
        let title = s
            .steps
            .iter()
            .map(|t| t.title.chars().count())
            .max()
            .unwrap_or(0);
        80.max(title + 24)
    }
    /// The one-line live bar (drawn in place).
    pub fn render(&self) -> String {
        let s = self.lock();
        let f = if s.steps.is_empty() {
            s.frac
        } else {
            s.steps.iter().map(|st| st.fraction()).sum::<f64>() / (s.steps.len() as f64)
        };
        let width = 24usize;
        let filled = (f * width as f64).round() as usize;
        let bar: String = std::iter::once('[')
            .chain((0..width).map(|i| if i < filled { '#' } else { ' ' }))
            .chain(std::iter::once(']'))
            .collect();
        let head = format!("{} {:>3}%", bar, (f * 100.0).round() as i64);
        if s.steps.is_empty() {
            return format!("{} {}", head, s.label);
        }
        let i = s.cur.min(s.steps.len() - 1);
        let st = &s.steps[i];
        format!(
            "{} [{}/{}] {}  {}",
            head,
            i + 1,
            s.steps.len(),
            st.title,
            st.items()
        )
    }
    /// One line per step: the full plan table.
    pub fn render_plan(&self) -> String {
        let s = self.lock();
        let w = s
            .steps
            .iter()
            .map(|t| t.title.chars().count())
            .max()
            .unwrap_or(0);
        s.steps
            .iter()
            .enumerate()
            .map(|(i, st)| {
                format!(
                    " {} {:>2}/{}  {:<w$}  {}",
                    st.phase.mark(),
                    i + 1,
                    s.steps.len(),
                    st.title,
                    st.items(),
                    w = w
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    /// Flush the step lines that finished since the last call.
    pub fn flush<W: std::io::Write>(&self, w: &mut W) -> std::io::Result<()> {
        let mut s = self.lock();
        if !s.enabled {
            return Ok(());
        }
        let wd = 80.max(
            s.steps
                .iter()
                .map(|t| t.title.chars().count())
                .max()
                .unwrap_or(0)
                + 24,
        );
        for i in 0..s.steps.len() {
            let st = &s.steps[i];
            if st.flushed || (st.phase != Phase::Done && st.phase != Phase::Skipped) {
                continue;
            }
            let tw = s
                .steps
                .iter()
                .map(|t| t.title.chars().count())
                .max()
                .unwrap_or(0);
            let line = format!(
                " {} {:>2}/{}  {:<w$}  {}",
                st.phase.mark(),
                i + 1,
                s.steps.len(),
                st.title,
                st.items(),
                w = tw
            );
            writeln!(w, "\r{:<wd$}", line, wd = wd)?;
            s.steps[i].flushed = true;
        }
        Ok(())
    }
}

pub struct PassCtx {
    pub lanes: u32,
    pub mode: Mode,
    pub pack: bool,
    pub qualities: bool,
    pub matching: bool,
    pub disabled: HashSet<String>,
    pub fold_cap: i64,
    /// verbose pass log (pass name -> iterations/changes)
    pub log: Vec<(String, String)>,
    pub stats: BTreeMap<String, String>,
    /// output-live variables (set by const_prop, reused by later passes)
    pub out_live: HashSet<String>,
    /// source text for the parse pass
    pub source: Option<(String, crate::ir::Lang)>,
    /// maximum number of signals a build may use (0 = unlimited)
    pub budget: usize,
    /// single-combinator backend requested
    pub single: bool,
    /// optional progress reporter
    pub progress: Option<Progress>,
    /// cached stage labels for the progress bar (name -> label)
    pub stage_labels: BTreeMap<String, String>,
    /// index of the plan step the next pass should fill
    pub step: usize,
    /// item total of the running step (used when a pass reports no items)
    step_total: usize,
    /// whether the running step reported item progress of its own
    items_seen: bool,
    /// number of steps in the installed plan
    plan_len: usize,
    /// verbose mode: emit a concrete, numbers-rich description of each step
    pub verbose: bool,
    /// one event per pass run when verbose is on
    pub verbose_events: Vec<VerboseEvent>,
    /// compile ROM lookups into batched runtime decoders (optimized).
    /// When false, each ROM rule gets its own separate decoder comb.
    pub rom_runtime: bool,
}

impl Default for PassCtx {
    fn default() -> Self {
        Self::new()
    }
}

impl PassCtx {
    pub fn new() -> PassCtx {
        PassCtx {
            lanes: 1,
            mode: Mode::Fast,
            pack: true,
            qualities: false,
            matching: true,
            disabled: HashSet::new(),
            fold_cap: 100000,
            log: vec![],
            stats: BTreeMap::new(),
            out_live: HashSet::new(),
            source: None,
            budget: 0,
            single: false,
            progress: None,
            stage_labels: BTreeMap::new(),
            step: 0,
            step_total: 0,
            items_seen: false,
            plan_len: 0,
            verbose: false,
            verbose_events: vec![],
            rom_runtime: true,
        }
    }
    /// Report progress (no-op when no reporter is installed).
    pub fn report(&mut self, f: f64, label: &str) {
        if let Some(p) = &self.progress {
            p.report(f, label);
        }
    }
    /// Report without a label change (a bare fraction update).
    pub fn tick(&mut self, f: f64) {
        self.report(f, "");
    }
    /// Install the loading-bar plan: one title per step, in execution order.
    pub fn plan(&mut self, titles: &[String]) {
        self.plan_len = titles.len();
        if let Some(p) = &self.progress {
            p.plan(titles);
        }
    }
    /// Begin plan step `i`. `total` is the number of items it processes.
    pub fn stage(&mut self, i: usize, title: &str, total: usize) {
        self.step = i;
        self.step_total = total.max(1);
        self.items_seen = false;
        if let Some(p) = &self.progress {
            p.stage(i, title, self.step_total);
        }
    }
    /// Report `done` of `total` items in the running step.
    pub fn items(&mut self, done: usize, total: usize) {
        self.items_seen = true;
        if let Some(p) = &self.progress {
            p.items(done, total.max(1));
        }
    }
    /// Report the `i`-th of `n` items, throttled so the bar redraws a few
    /// dozen times per step instead of once per item.
    pub fn item(&mut self, i: usize, n: usize) {
        if n == 0 {
            return;
        }
        let stride = (n / 24).max(1);
        if !i.is_multiple_of(stride) && i + 1 != n {
            return;
        }
        self.items(i + 1, n);
    }
    /// Finish the running step. A pass that never reported items is closed out
    /// at its total, so the `x / n` column always lands on `n / n`.
    pub fn end_step(&mut self) {
        if !self.items_seen {
            let t = self.step_total;
            self.items(t, t);
        }
        if let Some(p) = &self.progress {
            p.finish();
        }
    }
    /// Mark the running step skipped (gated off, or a no-op here).
    pub fn skip_step(&mut self) {
        if let Some(p) = &self.progress {
            p.skip();
        }
    }
    /// Mark plan step `i` skipped (gated off, or a no-op here).
    pub fn skip_step_at(&mut self, i: usize) {
        if let Some(p) = &self.progress {
            p.skip_at(i);
        }
    }
    /// Flush the completed step lines to `w` (used by the CLI's bar).
    pub fn flush_steps<W: std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        if let Some(p) = &self.progress {
            p.flush(w)?;
        }
        Ok(())
    }
    /// The full plan table (used by the CLI after a successful compile).
    pub fn plan_table(&self) -> String {
        match &self.progress {
            Some(p) => p.render_plan(),
            None => String::new(),
        }
    }
    pub fn set_progress(&mut self, p: Progress) {
        self.progress = Some(p);
    }
    pub fn enabled(&self, name: &str) -> bool {
        !self.disabled.contains(name)
    }
    /// Emit a verbose event describing what a pass concretely did.
    pub fn verbose_event(
        &mut self,
        pass: &str,
        step: usize,
        detail: &str,
        metrics: impl IntoIterator<Item = VerboseMetric>,
        elapsed_ms: u128,
    ) {
        if !self.verbose {
            return;
        }
        self.verbose_events.push(VerboseEvent {
            pass: pass.to_string(),
            step,
            detail: detail.to_string(),
            metrics: metrics.into_iter().collect(),
            elapsed_ms,
        });
    }
}

pub trait Pass {
    fn name(&self) -> &'static str;
    /// Budget-aware gate: variants are opt-in or disabled via `--no-<pass>`.
    fn should_run(&self, ctx: &PassCtx) -> bool {
        ctx.enabled(self.name())
    }
    /// Tier 0 passes run repeatedly to a bounded fixpoint; tier 1+ run once,
    /// in order, after the asm IR has stabilised.
    fn tier(&self) -> u8 {
        0
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx);
}

/// A lightweight snapshot of the Program's shape, used to compute concrete
/// before/after deltas for the verbose report.
#[derive(Clone, Copy, Default, Debug)]
struct ProgSnap {
    ins: usize,
    bundles: usize,
    order: usize,
    cregs: usize,
    ports_ins: usize,
    ports_outs: usize,
    tick_blocks: usize,
    branches: usize,
    inc_dec: usize,
}

/// Snapshot the current shape of the program.
fn snap(p: &Program) -> ProgSnap {
    let mut tick_blocks = 0;
    let mut branches = 0;
    let mut inc_dec = 0;
    for op in &p.ins {
        match op {
            Op::Tick(_) => tick_blocks += 1,
            Op::Jmp(_)
            | Op::Jz(_, _)
            | Op::Jnz(_, _)
            | Op::JPin(_, _)
            | Op::JnPin(_, _)
            | Op::Jgtv { .. }
            | Op::Jltv { .. } => branches += 1,
            Op::Inc(_) | Op::Dec(_) => inc_dec += 1,
            _ => {}
        }
    }
    ProgSnap {
        ins: p.ins.len(),
        bundles: p.bundles.len(),
        order: p.order.len(),
        cregs: p.cregs.len(),
        ports_ins: p.ports.ins.len(),
        ports_outs: p.ports.outs.len(),
        tick_blocks,
        branches,
        inc_dec,
    }
}

/// Describe a delta between two snapshots as a short phrase.
fn delta(before: ProgSnap, after: ProgSnap) -> String {
    let mut parts = Vec::new();
    if after.ins != before.ins {
        parts.push(format!("instructions {} → {}", before.ins, after.ins));
    }
    if after.bundles != before.bundles {
        parts.push(format!("bundles {} → {}", before.bundles, after.bundles));
    }
    if after.order != before.order {
        parts.push(format!("tracked vars {} → {}", before.order, after.order));
    }
    if after.cregs != before.cregs {
        parts.push(format!("constant regs {} → {}", before.cregs, after.cregs));
    }
    if after.ports_ins != before.ports_ins {
        parts.push(format!(
            "input ports {} → {}",
            before.ports_ins, after.ports_ins
        ));
    }
    if after.ports_outs != before.ports_outs {
        parts.push(format!(
            "output ports {} → {}",
            before.ports_outs, after.ports_outs
        ));
    }
    if after.tick_blocks != before.tick_blocks {
        parts.push(format!(
            "tick blocks {} → {}",
            before.tick_blocks, after.tick_blocks
        ));
    }
    if after.branches != before.branches {
        parts.push(format!("branches {} → {}", before.branches, after.branches));
    }
    if after.inc_dec != before.inc_dec {
        parts.push(format!(
            "inc/dec ops {} → {}",
            before.inc_dec, after.inc_dec
        ));
    }
    if parts.is_empty() {
        "no structural change".to_string()
    } else {
        parts.join("; ")
    }
}

pub struct PassManager {
    pub passes: Vec<Box<dyn Pass>>,
}

/// The default fixed order (configurable via the CLI/pipeline options).
pub const DEFAULT_ORDER: &[&str] = &[
    "parse",
    "const_prop",
    "const_regs",
    "dce",
    "peephole_dp",
    "jump_thread",
    "bundle",
    "rom_compress",
    "lane_select",
    "mode_select",
    "wire_layout",
];

impl PassManager {
    pub fn new(passes: Vec<Box<dyn Pass>>) -> PassManager {
        PassManager { passes }
    }
    /// The ordered plan of titles the loading bar shows: the tier-0 passes
    /// first (they run to a fixpoint), then the tiers 1..6 in order.
    pub fn plan_titles(&self) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for p in &self.passes {
            if p.tier() == 0 {
                v.push(PassManager::label(p.name()).to_string());
            }
        }
        for p in &self.passes {
            if p.tier() >= 1 {
                v.push(PassManager::label(p.name()).to_string());
            }
        }
        v
    }
    /// Install the plan on the context's progress reporter.
    pub fn install_plan(&self, ctx: &mut PassCtx) {
        if ctx.progress.is_none() {
            return;
        }
        ctx.plan(&self.plan_titles());
    }
    /// The plan index of a pass (matching `plan_titles`), if it has one.
    ///
    /// `plan_titles` lays the tier-0 passes out first, then the late tiers, so
    /// a late pass's index is offset by the number of tier-0 passes.
    pub fn plan_index(&self, name: &str) -> Option<usize> {
        let t0 = self.passes.iter().filter(|p| p.tier() == 0).count();
        if let Some(i) = self
            .passes
            .iter()
            .filter(|p| p.tier() == 0)
            .position(|p| p.name() == name)
        {
            return Some(i);
        }
        self.passes
            .iter()
            .filter(|p| p.tier() >= 1)
            .position(|p| p.name() == name)
            .map(|i| t0 + i)
    }
    /// The number of items a step processes: the loading bar's `n`.
    ///
    /// Passes that report their own item counts via `ctx.items(...)` replace
    /// this default with whatever unit they actually consume.
    pub fn items_for(name: &str, p: &Program, ctx: &PassCtx) -> usize {
        let ins = p.ins.len();
        match name {
            "parse" => ctx
                .source
                .as_ref()
                .map(|(s, _)| s.lines().count())
                .unwrap_or(1)
                .max(1),
            // instruction-stream sweeps
            "const_prop" | "dce" | "peephole_dp" | "jump_thread" | "const_regs" | "bundle" => {
                ins.max(1)
            }
            // bundle / decider sweeps (set later, when they exist)
            "single" | "rom_compress" | "wire_layout" => p.bundles.len().max(1),
            // search probes: the lane binary search and the retain probe
            "lane_select" => ctx.lanes.max(1) as usize,
            "mode_select" => 64,
            _ => 1,
        }
    }
    /// The default stage label for a pass (used by the progress bar).
    pub fn label(name: &str) -> &'static str {
        match name {
            "parse" => "Parsing source",
            "const_prop" => "Constant propagation",
            "const_regs" => "Extracting constant registers",
            "dce" => "Eliminating dead code",
            "peephole_dp" => "Peephole rewriting (DP)",
            "jump_thread" => "Threading jumps",
            "bundle" => "Scheduling bundles",
            "single" => "Building the single-combinator machine",
            "rom_compress" => "Compressing the ROM",
            "lane_select" => "Selecting the lane count",
            "mode_select" => "Selecting the retain mode",
            "wire_layout" => "Laying out wires",
            _ => "Working",
        }
    }
    /// Tier 0: repeat until a bounded fixpoint. Every pass is idempotent and
    /// order-independent within the tier, so the pipeline converges.
    ///
    /// Passes occupy plan steps `0..t0.len()`; a second fixpoint round re-opens
    /// the same steps (the bar then shows `(x2)` for them).
    pub fn run_tier0(&self, p: &mut Program, ctx: &mut PassCtx, max_rounds: usize) {
        let t0: Vec<&Box<dyn Pass>> = self.passes.iter().filter(|p| p.tier() == 0).collect();
        let total: f64 = t0.len() as f64;
        let mut rounds = 0;
        loop {
            rounds += 1;
            let mut changed = false;
            let mut done = 0.0f64;
            for (k, pass) in t0.iter().enumerate() {
                let name = pass.name();
                if !pass.should_run(ctx) {
                    ctx.skip_step_at(k);
                    done += 1.0;
                    continue;
                }
                let label = PassManager::label(name);
                let frac = if total > 0.0 { done / total } else { 1.0 };
                ctx.report(frac, label);
                ctx.stage(k, label, PassManager::items_for(name, p, ctx));
                let snap_before = snap(p);
                let t_start = Instant::now();
                let before = p.fingerprint();
                pass.run(p, ctx);
                let elapsed = t_start.elapsed().as_millis();
                if p.fingerprint() != before {
                    changed = true;
                }
                let snap_after = snap(p);
                ctx.end_step();
                done += 1.0;
                if ctx.verbose {
                    let detail = format!(
                        "round {} of tier-0 fixpoint; {}",
                        rounds,
                        delta(snap_before, snap_after)
                    );
                    let mut metrics = Vec::new();
                    metrics.push(VerboseMetric {
                        label: "instructions".into(),
                        value: format!("{}", snap_after.ins),
                        highlight: false,
                    });
                    if snap_after.bundles > 0 {
                        let changed = snap_after.bundles != snap_before.bundles;
                        metrics.push(VerboseMetric {
                            label: "bundles".into(),
                            value: format!("{}", snap_after.bundles),
                            highlight: changed && snap_after.bundles > 1,
                        });
                    }
                    metrics.push(VerboseMetric {
                        label: "elapsed".into(),
                        value: format!("{} ms", elapsed),
                        highlight: false,
                    });
                    ctx.verbose_event(name, k, &detail, metrics, elapsed);
                }
            }
            if !changed || rounds >= max_rounds {
                break;
            }
        }
    }

    /// Tiers 1..n: one pass each, in order. Steps continue the tier-0 block.
    pub fn run_late_tiers(&self, p: &mut Program, ctx: &mut PassCtx) {
        let late: Vec<&Box<dyn Pass>> = self.passes.iter().filter(|p| p.tier() >= 1).collect();
        let base: usize = self.passes.iter().filter(|p| p.tier() == 0).count();
        let total: f64 = late.len().max(1) as f64;
        let mut done = 0.0f64;
        for (k, pass) in late.iter().enumerate() {
            let name = pass.name();
            if pass.should_run(ctx) {
                let label = PassManager::label(name);
                ctx.report(done / total, label);
                ctx.stage(base + k, label, PassManager::items_for(name, p, ctx));
                let snap_before = snap(p);
                let t_start = Instant::now();
                pass.run(p, ctx);
                let elapsed = t_start.elapsed().as_millis();
                let snap_after = snap(p);
                ctx.end_step();
                if ctx.verbose {
                    let mut metrics = Vec::new();
                    metrics.push(VerboseMetric {
                        label: "instructions".into(),
                        value: format!("{}", snap_after.ins),
                        highlight: false,
                    });
                    if snap_after.bundles > 0 {
                        let changed = snap_after.bundles != snap_before.bundles;
                        metrics.push(VerboseMetric {
                            label: "bundles".into(),
                            value: format!("{}", snap_after.bundles),
                            highlight: changed && snap_after.bundles > 1,
                        });
                    }
                    metrics.push(VerboseMetric {
                        label: "elapsed".into(),
                        value: format!("{} ms", elapsed),
                        highlight: false,
                    });
                    ctx.verbose_event(
                        name,
                        base + k,
                        &delta(snap_before, snap_after),
                        metrics,
                        elapsed,
                    );
                }
            } else {
                ctx.skip_step_at(base + k);
            }
            done += 1.0;
        }
        ctx.report(1.0, "Finishing");
    }

    /// Tiers 1..`max_tier`, for callers that run the higher tiers themselves.
    pub fn run_late_tiers_upto(&self, p: &mut Program, ctx: &mut PassCtx, max_tier: u8) {
        let late: Vec<&Box<dyn Pass>> = self
            .passes
            .iter()
            .filter(|p| p.tier() >= 1 && p.tier() <= max_tier)
            .collect();
        let base: usize = self.passes.iter().filter(|p| p.tier() == 0).count();
        let total: f64 = late.len().max(1) as f64;
        let mut done = 0.0f64;
        for (k, pass) in late.iter().enumerate() {
            let name = pass.name();
            if pass.should_run(ctx) {
                let label = PassManager::label(name);
                ctx.report(done / total, label);
                ctx.stage(base + k, label, PassManager::items_for(name, p, ctx));
                let snap_before = snap(p);
                let t_start = Instant::now();
                pass.run(p, ctx);
                let elapsed = t_start.elapsed().as_millis();
                let snap_after = snap(p);
                ctx.end_step();
                if ctx.verbose {
                    let mut metrics = Vec::new();
                    metrics.push(VerboseMetric {
                        label: "instructions".into(),
                        value: format!("{}", snap_after.ins),
                        highlight: false,
                    });
                    if snap_after.bundles > 0 {
                        let changed = snap_after.bundles != snap_before.bundles;
                        metrics.push(VerboseMetric {
                            label: "bundles".into(),
                            value: format!("{}", snap_after.bundles),
                            highlight: changed && snap_after.bundles > 1,
                        });
                    }
                    metrics.push(VerboseMetric {
                        label: "elapsed".into(),
                        value: format!("{} ms", elapsed),
                        highlight: false,
                    });
                    ctx.verbose_event(
                        name,
                        base + k,
                        &delta(snap_before, snap_after),
                        metrics,
                        elapsed,
                    );
                }
            } else {
                ctx.skip_step_at(base + k);
            }
            done += 1.0;
        }
        ctx.report(1.0, "Finishing");
    }
}
