//! Every C program shown in the online IDE documentation must compile.

use fcc::pipeline::{compile_source, CompileOpts};
use std::path::PathBuf;

#[test]
fn documented_programs_compile_with_both_backends() {
    let docs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../docs/ide");
    let mut checked = 0;
    for folder in ["lessons", "pages"] {
        for entry in std::fs::read_dir(docs.join(folder)).expect("docs folder") {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            for block in text.split("\n```c\n").skip(1) {
                let code = block.split("\n```").next().unwrap();
                for single in [true, false] {
                    let opts = CompileOpts {
                        single,
                        ..Default::default()
                    };
                    if let Err(e) = compile_source(code, &opts) {
                        panic!("{} (single={single}): {e}", path.display());
                    }
                }
                checked += 1;
            }
        }
    }
    assert!(checked >= 8, "found only {checked} programs");
}
