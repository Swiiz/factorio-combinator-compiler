//! Structured breakdown of verbose pass events.
//!
//! Turns `fcc::pass::VerboseEvent` data into per-pass timelines, highlight
//! metrics, and totals for the IDE's performance / pass-analysis view.

use crate::pass::{VerboseEvent, VerboseMetric};
use serde::Serialize;
use std::collections::BTreeMap;

/// One pass's aggregated timeline data.
#[derive(Clone, Debug, Serialize, Default)]
pub struct PassTimeline {
    /// Pass name.
    pub name: String,
    /// Number of times the pass ran.
    pub run_count: usize,
    /// Total wall time across all runs (ms).
    pub total_ms: u128,
    /// Best (fastest) run (ms).
    pub best_ms: u128,
    /// Worst (slowest) run (ms).
    pub worst_ms: u128,
    /// Whether any run flagged a highlight metric.
    pub has_highlights: bool,
    /// All highlight metrics across runs, in order.
    pub highlights: Vec<HighlightMetric>,
    /// Per-run events.
    pub runs: Vec<PassRun>,
}

/// One run of a pass.
#[derive(Clone, Debug, Serialize)]
pub struct PassRun {
    /// Run index within this pass (1-based).
    pub run: usize,
    /// Step index in the plan.
    pub step: usize,
    /// Elapsed time (ms).
    pub elapsed_ms: u128,
    /// Detail string.
    pub detail: String,
    /// Metrics recorded this run.
    pub metrics: Vec<VerboseMetric>,
}

/// One highlight metric.
#[derive(Clone, Debug, Serialize)]
pub struct HighlightMetric {
    /// Run index (1-based).
    pub run: usize,
    /// Step index.
    pub step: usize,
    /// Metric label.
    pub label: String,
    /// Metric value.
    pub value: String,
}

/// Overall pass-timeline summary.
#[derive(Clone, Debug, Serialize, Default)]
pub struct PassTimelineReport {
    /// Total compile time (ms).
    pub total_ms: u128,
    /// Number of distinct passes that ran.
    pub pass_count: usize,
    /// Per-pass timelines, in order of first appearance.
    pub passes: Vec<PassTimeline>,
    /// Slowest pass.
    pub slowest_pass: Option<String>,
    /// Pass with the most highlight metrics.
    pub most_highlighted_pass: Option<String>,
}

/// Analyze verbose events into a structured report.
pub fn analyze(events: &[VerboseEvent]) -> PassTimelineReport {
    let mut report = PassTimelineReport::default();
    let mut by_pass: BTreeMap<String, Vec<&VerboseEvent>> = BTreeMap::new();

    for ev in events {
        report.total_ms = report.total_ms.saturating_add(ev.elapsed_ms);
        by_pass.entry(ev.pass.clone()).or_default().push(ev);
    }

    report.pass_count = by_pass.len();

    let mut passes: Vec<PassTimeline> = vec![];
    let mut slowest_pass: Option<String> = None;
    let mut slowest_ms: u128 = 0;
    let mut most_highlighted: Option<String> = None;
    let mut most_highlights: usize = 0;

    for (name, evs) in by_pass {
        let mut timeline = PassTimeline {
            name: name.clone(),
            run_count: evs.len(),
            ..Default::default()
        };
        for (i, ev) in evs.iter().enumerate() {
            let run = i + 1;
            timeline.total_ms = timeline.total_ms.saturating_add(ev.elapsed_ms);
            if ev.elapsed_ms > timeline.worst_ms {
                timeline.worst_ms = ev.elapsed_ms;
            }
            if timeline.best_ms == 0 || ev.elapsed_ms < timeline.best_ms {
                timeline.best_ms = ev.elapsed_ms;
            }
            for m in &ev.metrics {
                if m.highlight {
                    timeline.has_highlights = true;
                    timeline.highlights.push(HighlightMetric {
                        run,
                        step: ev.step,
                        label: m.label.clone(),
                        value: m.value.clone(),
                    });
                }
            }
            timeline.runs.push(PassRun {
                run,
                step: ev.step,
                elapsed_ms: ev.elapsed_ms,
                detail: ev.detail.clone(),
                metrics: ev.metrics.clone(),
            });
        }
        if timeline.total_ms > slowest_ms {
            slowest_ms = timeline.total_ms;
            slowest_pass = Some(name.clone());
        }
        if timeline.highlights.len() > most_highlights {
            most_highlights = timeline.highlights.len();
            most_highlighted = Some(name.clone());
        }
        passes.push(timeline);
    }

    // Order passes by first appearance in the event stream, not alphabetically.
    let mut seen: HashSet<String> = HashSet::new();
    let ordered: Vec<PassTimeline> = events
        .iter()
        .filter_map(|ev| {
            if seen.insert(ev.pass.clone()) {
                passes.iter().find(|p| p.name == ev.pass).cloned()
            } else {
                None
            }
        })
        .collect();

    report.passes = ordered;
    report.slowest_pass = slowest_pass;
    report.most_highlighted_pass = most_highlighted;
    report
}

use std::collections::HashSet;
