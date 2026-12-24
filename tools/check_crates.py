#!/usr/bin/env python3
"""Compare crates.txt, BUILD.bazel and tools/rattle_to_rust.py with the folder crates/.

A crate has its Bazel rule in the BUILD.bazel of the root, or in a BUILD.bazel of its own folder.
The script needs only the standard library. It prints each difference and then stops with
exit code 1.
"""

import ast
import glob as pyglob
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
# These crates come from Rattle. The Bazel rules add them without an entry.
RATTLE_CRATES = {"core", "global", "alloc", "bump"}
# These crates use Linux system calls, so the Rust engine does not contain them.
NOT_IN_ENGINE = {"os", "cli"}


def read(*parts):
    with open(os.path.join(ROOT, *parts), encoding="utf-8") as f:
        return f.read()


def crate_list():
    """The entries of crates.txt: name -> (path, dependencies)."""
    rows = [line.split() for line in read("crates.txt").splitlines() if line.strip()]
    return {name: (path, deps) for name, path, *deps in rows}


def eval_srcs_node(node, package=""):
    """Evaluate a Bazel srcs attribute: either a list literal or glob([...])."""
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "glob":
        patterns = ast.literal_eval(node.args[0])
        matched = set()
        for pat in patterns:
            full_pat = os.path.join(ROOT, package, pat)
            for hit in pyglob.glob(full_pat, recursive=True):
                if os.path.isfile(hit):
                    matched.add(os.path.relpath(hit, ROOT).replace(os.sep, "/"))
        return sorted(matched), patterns
    prefix = f"{package}/" if package else ""
    return [prefix + source for source in ast.literal_eval(node)], None


def infer_crate_name(target_name, kind, sources, patterns):
    """Map Bazel target name to crate directory name (handles e.g. rattle-fx -> cli)."""
    if kind == "rattle_binary":
        candidates = sources or (patterns or [])
        for item in candidates:
            m = re.match(r"^crates/([^/]+)/src/", item)
            if m:
                return m.group(1)
    return target_name


def bazel_targets():
    """The targets of the root's BUILD.bazel and of each crates/NAME/BUILD.bazel."""
    targets = package_targets("")
    for file in sorted(pyglob.glob(os.path.join(ROOT, "crates", "*", "BUILD.bazel"))):
        package = os.path.relpath(os.path.dirname(file), ROOT).replace(os.sep, "/")
        for name, target in package_targets(package).items():
            if name in targets:
                raise SystemExit(f"error: two BUILD.bazel files have a rule for the crate {name}")
            targets[name] = target
    return targets


def package_targets(package):
    """The targets of one BUILD.bazel. Handles literal lists and glob([...]) expressions."""
    targets = {}
    for node in ast.parse(read(package, "BUILD.bazel")).body:
        if not isinstance(node, ast.Expr) or not isinstance(node.value, ast.Call):
            continue
        call = node.value
        if not isinstance(call.func, ast.Name) or call.func.id == "load":
            continue
        name = None
        sources = []
        patterns = None
        deps = []
        for kw in call.keywords:
            if kw.arg == "name":
                name = ast.literal_eval(kw.value)
            elif kw.arg == "srcs":
                sources, patterns = eval_srcs_node(kw.value, package)
            elif kw.arg == "deps":
                deps = [d.rsplit(":", 1)[-1] for d in ast.literal_eval(kw.value)]
        if name is None:
            continue
        crate_key = infer_crate_name(name, call.func.id, sources, patterns)
        targets[crate_key] = (call.func.id, sources, deps)
    return targets


def used_crates(name, names):
    """The crates that the sources of a crate name in a path, for example `geom::Rect`."""
    found = set()
    folder = os.path.join(ROOT, "crates", name, "src")
    for file in sorted(os.listdir(folder)):
        if not file.endswith(".rt"):
            continue
        code = re.sub(r"//.*", "", read("crates", name, "src", file))
        code = re.sub(r'"(\\.|[^"\\])*"', '""', code)
        found |= set(re.findall(r"(?<![\w:.])([a-z_]\w*)::", code))
        # A name that the file declares itself is not a crate.
        found -= set(re.findall(r"\bmod\s+(\w+)", code))
    return (found & names) - {name}


def problems():
    listed, targets = crate_list(), bazel_targets()
    crates_dir = os.path.join(ROOT, "crates")
    crates = {
        d
        for d in os.listdir(crates_dir)
        if os.path.isdir(os.path.join(crates_dir, d))
    }
    own = [name for name in listed if name not in RATTLE_CRATES]
    for file, names in (("crates.txt", set(own)), ("BUILD.bazel", set(targets))):
        for name in sorted(crates - names):
            yield f"{file} does not list the crate {name}"
        for name in sorted(names - crates):
            yield f"{file} lists {name}, but crates/{name} does not exist"
    before = set()
    for name, (path, deps) in listed.items():
        if os.path.isabs(path):
            yield f"crates.txt has an absolute path for {name}: {path}"
        for dep in deps:
            if dep not in before:
                yield f"crates.txt must list {dep} before {name}"
        before.add(name)
        if name in RATTLE_CRATES or name not in crates:
            continue
        if not os.path.isfile(os.path.join(ROOT, path)):
            yield f"crates.txt has a wrong path for {name}: {path}"
        for dep in sorted(used_crates(name, crates | RATTLE_CRATES) - {"core"} - set(deps)):
            yield f"crates.txt does not have the dependency {dep} of {name}"
        if name in targets:
            kind, sources, bazel_deps = targets[name]
            src_dir = os.path.join(ROOT, "crates", name, "src")
            files = [
                f"crates/{name}/src/{f}"
                for f in sorted(os.listdir(src_dir))
                if f.endswith(".rt")
            ]
            if sorted(sources) != files:
                yield f"BUILD.bazel has wrong sources for {name}: {sources}, not {files}"
            if set(bazel_deps) != set(deps) - RATTLE_CRATES:
                yield f"BUILD.bazel and crates.txt have different dependencies for {name}"
            if (kind == "rattle_binary") != path.endswith("main.rt"):
                yield f"BUILD.bazel has the wrong rule for {name}: {kind}"
    sys.path.insert(0, os.path.join(ROOT, "tools"))
    sys.dont_write_bytecode = True
    from rattle_to_rust import CRATES  # pylint: disable=import-outside-toplevel
    for name in sorted((crates - NOT_IN_ENGINE) ^ set(CRATES)):
        yield f"the list in tools/rattle_to_rust.py is wrong for the crate {name}"


def main():
    found = list(problems())
    for text in found:
        print(f"error: {text}", file=sys.stderr)
    if found:
        return 1
    print(f"crates.txt, BUILD.bazel and rattle_to_rust.py agree with {len(bazel_targets())} crates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
