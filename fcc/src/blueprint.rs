//! Blueprint output: Factorio 2.1 JSON entity format and the
//! `0<base64(zlib(json))>` blueprint string.

use crate::ir::*;
use crate::pass::PassCtx;
use serde_json::{json, Map, Value};

pub struct Blueprint {
    pub json: Value,
    pub label: String,
}

fn nt(p: i64) -> Value {
    match p {
        1 => json!({"red": true, "green": false}),
        2 => json!({"red": false, "green": true}),
        _ => json!({"red": true, "green": true}),
    }
}

fn sj(s: &Signal) -> Value {
    if s.name == "signal-each" {
        return json!({"type": "virtual", "name": "signal-each", "quality": "normal"});
    }
    json!({"type": s.ty.as_str(), "name": s.name, "quality": s.quality})
}

fn row_j(r: &Row) -> Value {
    if r.copy {
        let mut m = Map::new();
        m.insert("signal".into(), sj(&r.sig));
        m.insert("copy_count_from_input".into(), json!(true));
        if let Some(n) = r.net {
            m.insert("networks".into(), nt(net_port(n)));
        }
        Value::Object(m)
    } else {
        let mut m = Map::new();
        m.insert("signal".into(), sj(&r.sig));
        m.insert("copy_count_from_input".into(), json!(false));
        if r.k != 1 {
            m.insert("constant".into(), json!(r.k));
        }
        Value::Object(m)
    }
}

fn net_port(n: Net) -> i64 {
    match n {
        Net::Red => 1,
        Net::Green => 2,
        Net::Rom => 1,
    }
}

/// Build the entity list and wire list (the reference `bpBuild`).
pub fn build(m: &Machine, layout: &Layout, ctx: &PassCtx) -> Blueprint {
    let d: i64 = 0; // orientation
    let wide = d == 4 || d == 12;
    let sp: f64 = if wide { 2.0 } else { 1.0 };
    let mut ent: Vec<Value> = vec![];
    for (i, c) in m.combs.iter().enumerate() {
        let conditions: Vec<Value> = c
            .conds
            .iter()
            .map(|q| {
                let mut o = Map::new();
                match &q.left {
                    Operand::Sig(s, n) => {
                        o.insert("first_signal".into(), sj(s));
                        o.insert("first_signal_networks".into(), nt(net_port(*n)));
                    }
                    Operand::Const(k) => {
                        o.insert("first_signal".into(), sj(&Signal::each()));
                        o.insert("first_signal_networks".into(), nt(1));
                        o.insert("constant".into(), json!(k));
                    }
                }
                o.insert("comparator".into(), json!(q.op.as_str()));
                match &q.right {
                    Operand::Const(k) => {
                        o.insert("constant".into(), json!(k));
                    }
                    Operand::Sig(s, n) => {
                        o.insert("second_signal".into(), sj(s));
                        o.insert("second_signal_networks".into(), nt(net_port(*n)));
                    }
                }
                o.insert(
                    "compare_type".into(),
                    json!(if q.or { "or" } else { "and" }),
                );
                Value::Object(o)
            })
            .collect();
        let outputs: Vec<Value> = c.rows.iter().map(row_j).collect();
        let else_outputs: Vec<Value> = c.else_rows.iter().map(row_j).collect();
        let pos = layout.pos.get(i).cloned().unwrap_or((
            i as f64 * sp + if wide { 1.0 } else { 0.5 },
            if wide { 0.5 } else { 1.0 },
        ));
        ent.push(json!({
            "entity_number": i + 1,
            "name": "decider-combinator",
            "position": {"x": pos.0, "y": pos.1},
            "direction": d,
            "control_behavior": {"decider_conditions": {
                "conditions": conditions,
                "outputs": outputs,
                "else_outputs": else_outputs
            }}
        }));
    }
    // ---- the constant combinator
    let n_f = m.combs.len() + 1;
    ent.push(json!({
        "entity_number": n_f,
        "name": "constant-combinator",
        "position": {"x": 0.5, "y": -0.5},
        "direction": 0,
        "control_behavior": {"sections": {"sections": sections(m)}}
    }));
    // ---- output devices
    let mut en = n_f;
    let mut jx2 = 0usize;
    let yy = 2.5;
    // lamps and devices read the data wire; screen lamps also read ROM pictures
    let mut out_e: Vec<usize> = vec![];
    let mut screen_e: Vec<usize> = vec![];
    let cnd = |m: &Machine, v: &str| -> Value {
        if m.single.contains(v) {
            json!({"first_signal": sj(&m.px[v]), "comparator": ">", "constant": 0})
        } else {
            json!({"first_signal": sj(&m.px[v]), "comparator": ">",
                   "second_signal": sj(&m.qx[v])})
        }
    };
    for q in &m.outs {
        let Some(e) = q.ent.clone() else {
            continue;
        };
        en += 1;
        if e == "display-panel" {
            ent.push(json!({
                "entity_number": en,
                "name": e,
                "position": {"x": jx2 as f64 + 0.5, "y": yy},
                "always_show": true,
                "control_behavior": {"parameters": [{
                    "condition": cnd(m, &q.v),
                    "icon": {"type": parse_signal(&q.sig).ty.as_str(), "name": parse_signal(&q.sig).name},
                    "text": q.v
                }]}
            }));
        } else {
            ent.push(json!({
                "entity_number": en,
                "name": e,
                "position": {"x": jx2 as f64 + 0.5, "y": yy},
                "control_behavior": {"circuit_enabled": true, "circuit_condition": cnd(m, &q.v)}
            }));
        }
        jx2 += 1;
        out_e.push(en);
    }
    // display panels (#display)
    for (nm, nn) in &m.ports.disp {
        jx2 += 1;
        for i in (0..*nn).rev() {
            en += 1;
            let params: Vec<Value> = (0..10)
                .map(|k| {
                    let v = format!("{}_d{}_{}", nm, i, k);
                    json!({
                        "condition": cnd(m, &v),
                        "icon": {"type": "virtual", "name": format!("signal-{}", k)},
                        "text": k.to_string()
                    })
                })
                .collect();
            ent.push(json!({
                "entity_number": en,
                "name": "display-panel",
                "position": {"x": jx2 as f64 + 0.5, "y": yy},
                "always_show": true,
                "control_behavior": {"parameters": params}
            }));
            jx2 += 1;
            out_e.push(en);
        }
    }
    // screens, stacked below everything else
    let mut y0 = 4.0;
    for q in &m.ports.screens {
        for y in 0..q.h {
            for k in 0..q.w {
                let x = if y % 2 == 1 { q.w - 1 - k } else { k };
                let nm = format!("{}_{}_{}", q.name, x, y);
                en += 1;
                let position = json!({"x": x as f64 + 0.5, "y": y0 + y as f64 + 0.5});
                if q.md == ScreenMd::Lamp {
                    ent.push(json!({
                        "entity_number": en,
                        "name": "small-lamp",
                        "position": position,
                        "control_behavior": {"circuit_enabled": true, "circuit_condition": cnd(m, &nm)}
                    }));
                } else {
                    ent.push(json!({
                        "entity_number": en,
                        "name": "small-lamp",
                        "position": position,
                        "always_on": true,
                        "control_behavior": {
                            "circuit_enabled": false,
                            "use_colors": true,
                            "color_mode": 2,
                            "rgb_signal": sj(&m.px[&nm])
                        }
                    }));
                }
                screen_e.push(en);
            }
        }
        y0 += q.h as f64 + 1.0;
    }
    // ---- nets, as (entity, connector) points
    // 0 = data (red), 1 = control (green), 2 = ROM pictures (green into lamps)
    let mut nets: [Vec<(usize, i64)>; 3] = Default::default();
    nets[1].push((n_f, 2));
    nets[0].extend(out_e.iter().chain(&screen_e).map(|&i| (i, 1)));
    if m.rom_net {
        nets[2].extend(screen_e.iter().map(|&i| (i, 2)));
    }
    for (i, c) in m.combs.iter().enumerate() {
        if c.in_red {
            nets[0].push((i + 1, 1));
        }
        if c.in_green {
            nets[1].push((i + 1, 2));
        }
        match c.out {
            Net::Red => nets[0].push((i + 1, 3)),
            Net::Green => nets[1].push((i + 1, 4)),
            Net::Rom => nets[2].push((i + 1, 4)),
        }
    }
    let at: Vec<(f64, f64)> = ent
        .iter()
        .map(|e| {
            (
                e["position"]["x"].as_f64().unwrap_or(0.0),
                e["position"]["y"].as_f64().unwrap_or(0.0),
            )
        })
        .collect();
    let mut wires: Vec<(usize, i64, usize, i64)> = vec![];
    for net in &nets {
        wires.extend(spanning_wires(net, &at));
    }
    wires.extend(layout.wires.iter().copied());
    let jsonb = json!({
        "blueprint": {
            "item": "blueprint",
            "label": "Factorio counter machine",
            "icons": [{"signal": {"type": "item", "name": "decider-combinator"}, "index": 1}],
            "entities": ent,
            "wires": wires.iter().map(|w| json!([w.0, w.1, w.2, w.3])).collect::<Vec<_>>(),
            "version": 562954249306113u64
        }
    });
    let _ = ctx;
    Blueprint {
        json: jsonb,
        label: "Factorio counter machine".into(),
    }
}

/// The most filters one constant-combinator section holds.
const SECTION_SIZE: usize = 1000;

/// The sections of the constant combinator: the machine's constants, then one
/// disabled section holding the program's input signals.
fn sections(m: &Machine) -> Vec<Value> {
    let filter = |index: usize, s: &Signal, count: i64| {
        json!({
            "index": index + 1,
            "type": s.ty.as_str(),
            "name": s.name,
            "quality": s.quality,
            "comparator": "=",
            "count": count
        })
    };
    let constants: Vec<&(Signal, i64)> = m.dict.iter().filter(|(_, v)| *v != 0).collect();
    let mut out: Vec<Value> = constants
        .chunks(SECTION_SIZE)
        .enumerate()
        .map(|(k, chunk)| {
            let filters: Vec<Value> = chunk
                .iter()
                .enumerate()
                .map(|(j, (s, v))| filter(j, s, *v))
                .collect();
            json!({"index": k + 1, "filters": filters})
        })
        .collect();
    let mut inputs: Vec<Signal> = vec![];
    for (_, name) in &m.ports.ins {
        let s = parse_signal(name);
        if !inputs.contains(&s) {
            inputs.push(s);
        }
    }
    for chunk in inputs.chunks(SECTION_SIZE) {
        let filters: Vec<Value> = chunk
            .iter()
            .enumerate()
            .map(|(j, s)| filter(j, s, 1))
            .collect();
        out.push(json!({"index": out.len() + 1, "filters": filters, "active": false}));
    }
    out
}

/// Join all points of a net with a minimum spanning tree (Prim), which keeps
/// every wire as short as the layout allows and so within the game's reach.
fn spanning_wires(net: &[(usize, i64)], at: &[(f64, f64)]) -> Vec<(usize, i64, usize, i64)> {
    let dist = |a: usize, b: usize| {
        let (p, q) = (at[net[a].0 - 1], at[net[b].0 - 1]);
        (p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)
    };
    let mut best: Vec<(f64, usize)> = (0..net.len()).map(|i| (dist(0, i), 0)).collect();
    let mut joined = vec![false; net.len()];
    let mut wires = vec![];
    if let Some(first) = joined.first_mut() {
        *first = true;
    }
    for _ in 1..net.len() {
        let Some(next) = (0..net.len())
            .filter(|&i| !joined[i])
            .min_by(|&a, &b| best[a].0.total_cmp(&best[b].0))
        else {
            break;
        };
        joined[next] = true;
        let from = net[best[next].1];
        wires.push((from.0, from.1, net[next].0, net[next].1));
        for i in 0..net.len() {
            let d = dist(next, i);
            if !joined[i] && d < best[i].0 {
                best[i] = (d, next);
            }
        }
    }
    wires
}

impl Blueprint {
    /// `0` + base64(zlib(json))
    pub fn encode(&self) -> String {
        let s = serde_json::to_string(&self.json).unwrap_or_default();
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        use std::io::Write;
        enc.write_all(s.as_bytes()).ok();
        let bytes = enc.finish().unwrap_or_default();
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("0{}", b64)
    }
    pub fn entity_count(&self) -> usize {
        self.json["blueprint"]["entities"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0)
    }
}
