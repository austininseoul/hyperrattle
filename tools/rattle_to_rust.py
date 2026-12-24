#!/usr/bin/env python3
"""
Mechanical Rattle (.rt) -> Native Rust (.rs) transpiler for RattleFX.
Generates 1:1 native Rust modules directly from our pure Rattle crates
(crates/{time,geom,color,keyframe,surface,vector,compose,audio,project,hf_timeline,hf_layout,hf_html_patch})
so the core engine has a SINGLE source of truth in Rattle while compiling natively
with `rustc -O3` inside `rust-engine` and our Rune GPU studio app.
Rust unit tests in crates/NAME/tests/NAME.rs are copied to rt_core/NAME/tests.rs.

Usage:
  rattle_to_rust.py          write rust-engine/src/rt_core/
  rattle_to_rust.py --check  verify rt_core matches crates/*.rt
"""

import difflib
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
CRATES_IN = os.path.join(ROOT, "crates")
OUT_BASE = os.path.join(ROOT, "rust-engine", "src", "rt_core")

CRATES = [
    "time",
    "geom",
    "color",
    "keyframe",
    "surface",
    "vector",
    "compose",
    "audio",
    "project",
    "hf_timeline",
    "hf_layout",
    "hf_html_patch",
]

# A test helper: compares engine functions with the values of the AnTT definitions.
VECTORS_HELPER = '''\
#[cfg(test)]
pub(crate) mod antt_vectors {
    /// Compares `eval` with each line of `verification/vectors.tsv` of one suite.
    /// Returns the names of the definitions that it compared.
    pub fn check(suite: &str, eval: impl Fn(&str, &[u64]) -> u64) -> Vec<String> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../verification/vectors.tsv");
        let text = std::fs::read_to_string(path).expect("vectors.tsv must be readable");
        let prefix = format!("{suite}.");
        let mut names: Vec<String> = Vec::new();
        for line in text.lines().filter(|l| l.starts_with(&prefix)) {
            let cells: Vec<&str> = line.split('\\t').collect();
            let (name, arguments) = (cells[0], cells[1]);
            if names.last().map(String::as_str) != Some(name) {
                names.push(name.to_string());
            }
            if let Some(table) = arguments.strip_prefix("table ") {
                check_table(name, table, cells[2], cells[3], &eval);
                continue;
            }
            let values: Vec<u64> = arguments
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            let wanted: u64 = cells[2].parse().unwrap();
            assert_eq!(eval(name, &values), wanted, "{name} {values:?}");
        }
        names
    }

    fn check_table(
        name: &str,
        table: &str,
        count: &str,
        hash: &str,
        eval: &impl Fn(&str, &[u64]) -> u64,
    ) {
        let axes: Vec<(u64, u64)> = table
            .split_whitespace()
            .map(|axis| {
                let (limit, step) = axis.split_once('/').unwrap();
                (limit.parse().unwrap(), step.parse().unwrap())
            })
            .collect();
        let mut point = vec![0u64; axes.len()];
        let (mut n, mut h) = (0u64, 0xCBF2_9CE4_8422_2325u64);
        'points: loop {
            h = (h ^ eval(name, &point)).wrapping_mul(0x100_0000_01B3);
            n += 1;
            for i in (0..axes.len()).rev() {
                point[i] += axes[i].1;
                if point[i] <= axes[i].0 {
                    continue 'points;
                }
                point[i] = 0;
            }
            break;
        }
        assert_eq!(n, count.parse::<u64>().unwrap(), "{name} table size");
        assert_eq!(h, hash.parse::<u64>().unwrap(), "{name} table {table}");
    }
}
'''

def strip_braced_clause(src: str, keyword: str) -> str:
    """Strip Rattle `requires { ... }` / `ensures { ... }` / `ghost { ... };` blocks."""
    out = []
    i = 0
    n = len(src)
    pat = re.compile(r'(?m)^[ \t]*' + keyword + r'[ \t]*\{')
    while i < n:
        m = pat.search(src, i)
        if not m:
            out.append(src[i:])
            break
        out.append(src[i:m.start()])
        j = m.end()
        depth = 1
        while j < n and depth > 0:
            ch = src[j]
            if ch == '{':
                depth += 1
            elif ch == '}':
                depth -= 1
            j += 1
        while j < n and src[j] in ' \t;':
            j += 1
        if j < n and src[j] == '\n':
            j += 1
        i = j
    return "".join(out)


def transpile_rt(code: str, crate_name: str, is_root: bool) -> str:
    code = re.sub(r'(?m)^[ \t]*#!\[(targets\([^)]*\)|total|never_panics)\][ \t]*\n?', '', code)
    for kw in ("requires", "ensures", "ghost"):
        code = strip_braced_clause(code, kw)
    code = re.sub(r'#\[derive\(\s*Drop\s*\)\]', '#[derive(Clone, Debug)]', code)
    code = re.sub(r'#\[derive\(\s*Clone\s*,\s*Copy\s*\)\]', '#[derive(Clone, Copy, Debug, PartialEq, Eq)]', code)
    code = re.sub(r'#\[derive\(([^)]*)\bDrop\s*,\s*([^)]*)\)\]', r'#[derive(\1\2)]', code)
    code = re.sub(r'#\[derive\(([^)]*),\s*\bDrop\s*\)\]', r'#[derive(\1)]', code)
    for dep in CRATES:
        code = re.sub(rf'\buse\s+{dep}::', f'use crate::rt_core::{dep}::', code)
        code = re.sub(rf'(?<![:\w]){dep}::', f'crate::rt_core::{dep}::', code)
    code = re.sub(r'\bcrate::(?!rt_core::)', f'crate::rt_core::{crate_name}::', code)
    code = re.sub(r'\buse\s+alloc::vec::Vec;', 'use std::vec::Vec;', code)
    code = re.sub(r'\balloc::vec::Vec\b', 'std::vec::Vec', code)
    code = code.replace(".extend_from_bytes(", ".extend_from_slice(")
    code = re.sub(r'\bVec::zeroed\(([^)]+)\)', r'vec![0; \1]', code)
    code = code.replace(
        "use core::slice::{copy_run, fill_bytes};",
        "use crate::rt_core::shims::{copy_run, fill_bytes};",
    )
    code = code.replace("core::slice::fill_bytes(", "crate::rt_core::shims::fill_bytes(")
    code = code.replace("core::slice::copy_run(", "crate::rt_core::shims::copy_run(")
    code = code.replace("core::cmp::", "std::cmp::")
    code = code.replace("use core::", "use std::")
    header = (
        f"// AUTO-GENERATED from crates/{crate_name} (.rt) by tools/rattle_to_rust.py\n"
        f"#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]\n\n"
        if is_root
        else "// AUTO-GENERATED from Rattle .rt source by tools/rattle_to_rust.py\n\n"
    )
    return header + code


def generate():
    files = {}
    for crate_name in CRATES:
        src_dir = os.path.join(CRATES_IN, crate_name, "src")
        if not os.path.isdir(src_dir):
            continue
        for fname in sorted(os.listdir(src_dir)):
            if not fname.endswith(".rt"):
                continue
            with open(os.path.join(src_dir, fname), "r", encoding="utf-8") as f:
                raw = f.read()
            out_name = "mod.rs" if fname == "lib.rt" else fname[:-3] + ".rs"
            rs = transpile_rt(raw, crate_name, is_root=(fname == "lib.rt"))
            files[f"{crate_name}/{out_name}"] = rs
        test_dir = os.path.join(CRATES_IN, crate_name, "tests")
        test_file = os.path.join(test_dir, f"{crate_name}.rs")
        if os.path.isdir(test_dir) and os.listdir(test_dir) != [f"{crate_name}.rs"]:
            raise SystemExit(f"error: {test_dir} can only have the file {crate_name}.rs")
        if os.path.isfile(test_file):
            with open(test_file, "r", encoding="utf-8") as f:
                header = f"// AUTO-GENERATED from crates/{crate_name}/tests by tools/rattle_to_rust.py\n\n"
                files[f"{crate_name}/tests.rs"] = header + f.read()
            files[f"{crate_name}/mod.rs"] += "\n#[cfg(test)]\nmod tests;\n"

    mod_lines = [
        "//! 1:1 Native Rust twin mechanically transpiled from our pure Anthropic Rattle crates.",
        "#![forbid(unsafe_code)]",
        "#![allow(dead_code, unused_imports, unused_variables, unused_mut, unreachable_patterns)]",
        "",
        "pub mod shims {",
        "    #[inline]",
        "    pub fn fill_bytes(dst: &mut [u8], val: u8) {",
        "        dst.fill(val);",
        "    }",
        "",
        "    #[inline]",
        "    pub fn copy_run(buf: &mut [u8], src_start: usize, dst_start: usize, len: usize) {",
        "        if len == 0 {",
        "            return;",
        "        }",
        "        buf.copy_within(src_start..src_start + len, dst_start);",
        "    }",
        "}",
        "",
    ]
    for c in CRATES:
        if f"{c}/mod.rs" in files:
            mod_lines.append(f"pub mod {c};")
    if any(name.endswith("/tests.rs") for name in files):
        mod_lines += ["", VECTORS_HELPER.rstrip("\n")]
    mod_lines.append("")
    files["mod.rs"] = "\n".join(mod_lines)
    return files


def present_files():
    found = []
    if not os.path.isdir(OUT_BASE):
        return found
    for folder, _, names in os.walk(OUT_BASE):
        for name in names:
            found.append(os.path.relpath(os.path.join(folder, name), OUT_BASE).replace(os.sep, "/"))
    return sorted(found)


def check(files):
    problems = 0
    for name in sorted(set(present_files()) - set(files)):
        print(f"error: rt_core/{name} has no source in crates/", file=sys.stderr)
        problems += 1
    for name, wanted in sorted(files.items()):
        path = os.path.join(OUT_BASE, name)
        present = ""
        if os.path.isfile(path):
            with open(path, "r", encoding="utf-8") as f:
                present = f.read()
        if present != wanted:
            problems += 1
            print(f"error: rt_core/{name} is not the output of this tool", file=sys.stderr)
            diff = difflib.unified_diff(present.splitlines(), wanted.splitlines(), "present", "generated", lineterm="")
            for line in list(diff)[:20]:
                print(f"  {line}", file=sys.stderr)
    return problems


def main(arguments):
    if arguments not in ([], ["--check"]):
        print("usage: rattle_to_rust.py [--check]", file=sys.stderr)
        return 2
    files = generate()
    if arguments:
        problems = check(files)
        if problems == 0:
            print(f"rust-engine/src/rt_core/ is up to date ({len(files)} files)")
        return min(problems, 1)
    for name, text in files.items():
        path = os.path.join(OUT_BASE, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print(f"  rt_core/{name}")
    print("Generated rust-engine/src/rt_core/ successfully.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
