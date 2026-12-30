//! Assembly pretty-printer (for `--dump-asm` and diagnostics).

use crate::ir::*;

pub fn format(prog: &Program) -> String {
    let mut out: Vec<String> = vec![];
    for (k, s) in &prog.ports.ins {
        out.push(format!(".in {} {}", k, s));
    }
    for o in &prog.ports.outs {
        let ent = match &o.ent {
            Some(e) => format!(" {}", e),
            None => String::new(),
        };
        if o.wire {
            out.push(format!(".out {} {} wire", o.v, o.sig));
        } else {
            out.push(format!(".out {} {}{}", o.v, o.sig, ent));
        }
    }
    for (nm, nn) in &prog.ports.disp {
        out.push(format!(".disp {} {}", nm, nn));
    }
    for sc in &prog.ports.screens {
        let md = match sc.md {
            ScreenMd::Lamp => "lamp",
            ScreenMd::Rgb => "rgb",
        };
        let mut extra = String::new();
        if sc.scale > 1 {
            extra.push_str(&format!(" {}", sc.scale));
        }
        if sc.add {
            extra.push_str(" add");
        }
        if sc.pair {
            extra.push_str(" pair");
        }
        out.push(format!(
            ".screen {} {} {} {}{}",
            sc.name, sc.w, sc.h, md, extra
        ));
    }
    for (k, v) in &prog.cregs {
        out.push(format!("; creg {} = {}", k, v));
    }
    for (i, op) in prog.ins.iter().enumerate() {
        let s = match op {
            Op::Nop => "nop".into(),
            Op::Jmp(t) => format!("jmp {}", t),
            Op::Jz(x, t) => format!("jz {},{}", x, t),
            Op::Jnz(x, t) => format!("jnz {},{}", x, t),
            Op::JPin(p, t) => format!("jpin {},{}", p, t),
            Op::JnPin(p, t) => format!("jnpin {},{}", p, t),
            Op::Jgtv { x, t, p } => format!("jgtv {},{},{}", x, t, p),
            Op::Jltv { x, t, p } => format!("jltv {},{},{}", x, t, p),
            Op::Inc(x) => format!("inc {}", x),
            Op::Add(x, k) => format!("add {} {}", x, k),
            Op::Dec(x) => format!("dec {}", x),
            Op::Halt => "halt".into(),
            Op::Tick(rules) => {
                let mut s = String::from("tick");
                for r in rules {
                    let kw = if r.rom.is_some() {
                        "rom"
                    } else if r.set {
                        "set"
                    } else {
                        "clr"
                    };
                    let num = r.rom.map(|v| format!(" {}", v)).unwrap_or_default();
                    let lits: Vec<String> = r
                        .lits
                        .iter()
                        .map(|l| {
                            let n = if l.neg { "!" } else { "" };
                            if let Some(p) = &l.pin {
                                if l.k != 0 {
                                    format!("{}@{}>{}", n, p, l.k)
                                } else {
                                    format!("{}@{}", n, p)
                                }
                            } else {
                                format!("{}{}", n, l.x.clone().unwrap_or_default())
                            }
                        })
                        .collect();
                    s += &format!("\n    {} {}{} : {}", kw, r.x, num, lits.join(" "));
                }
                s += "\n    endtick";
                s
            }
        };
        out.push(format!("{:4}: {}", i, s));
    }
    out.join("\n")
}
