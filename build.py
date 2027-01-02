#!/usr/bin/env python3
"""Cross-platform tasks: python build.py [serve|build|content|check] [--port 8000]"""
import argparse, functools, http.server, shutil, subprocess, sys
from pathlib import Path

import web_content

ROOT = Path(__file__).resolve().parent
DIST = ROOT / "dist"
BINDGEN = "0.2.130"
TARGET = "wasm32-unknown-unknown"


def run(*cmd):
    print(">", " ".join(cmd), flush=True)
    if not shutil.which(cmd[0]):
        sys.exit(f"'{cmd[0]}' was not found. Install Rust from https://rustup.rs and reopen the terminal.")
    if subprocess.run(cmd, cwd=ROOT).returncode:
        sys.exit(f"Failed: {' '.join(cmd)}")


def setup():
    # skip the download when the target's standard library is already there
    libdir = subprocess.run(["rustc", "--print", "target-libdir", "--target", TARGET],
                            capture_output=True, text=True) if shutil.which("rustc") else None
    if not (libdir and libdir.returncode == 0 and Path(libdir.stdout.strip()).is_dir()):
        run("rustup", "target", "add", TARGET)
    found = shutil.which("wasm-bindgen")
    version = subprocess.run([found, "--version"], capture_output=True, text=True).stdout.split() if found else []
    if BINDGEN not in version:
        run("cargo", "install", "wasm-bindgen-cli", "--version", BINDGEN, "--force")


def build():
    setup()
    run("cargo", "build", "-p", "fcc-wasm", "--target", TARGET, "--release")
    shutil.rmtree(DIST, ignore_errors=True)
    content()
    wasm = ROOT / "target" / TARGET / "release" / "fcc_wasm.wasm"
    run("wasm-bindgen", str(wasm), "--target", "web", "--out-dir", str(DIST / "pkg"), "--out-name", "fcc_bg")
    # Copy custom loader (uses fetch + WebAssembly.instantiate instead of ESM import of .wasm)
    shutil.copy2(ROOT / "fcc-wasm" / "fcc.js", DIST / "pkg" / "fcc.js")
    # Copy the HTML entry point that imports ./fcc.js
    shutil.copy2(ROOT / "fcc-wasm" / "index.html", DIST / "index.html")
    shutil.copy2(ROOT / "fcc-wasm" / "404.html", DIST / "404.html")


def content():
    """Web files, text and examples only: no Rust compile."""
    shutil.copytree(ROOT / "web", DIST, dirs_exist_ok=True)
    try:
        web_content.generate(ROOT / "web", DIST)
    except web_content.ContentError as error:
        sys.exit(f"Content error: {error}")


def check():
    content()
    run("cargo", "fmt", "--all", "--", "--check")
    run("cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings")
    run("cargo", "test", "--workspace")
    run("cargo", "build", "--workspace", "--release")


def serve(port):
    class Handler(http.server.SimpleHTTPRequestHandler):
        # Windows can map .js to text/plain, which browsers refuse to run as a module.
        extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                          ".js": "text/javascript", ".wasm": "application/wasm"}

    handler = functools.partial(Handler, directory=str(DIST))
    with http.server.ThreadingHTTPServer(("127.0.0.1", port), handler) as server:
        print(f"Open http://localhost:{port}  (Ctrl+C to stop)", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("task", nargs="?", default="serve", choices=["serve", "build", "content", "check"])
    parser.add_argument("--port", type=int, default=8000)
    args = parser.parse_args()
    if args.task == "check":
        check()
    if args.task == "content":
        content()
        sys.exit()
    build()
    if args.task == "serve":
        serve(args.port)