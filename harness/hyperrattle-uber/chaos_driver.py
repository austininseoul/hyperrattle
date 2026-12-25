#!/usr/bin/env python3
"""Standalone zero-bloat uber-chaos driver for HyperRattle (hyperframes + rattlefx-cli).

Runs deterministic adversarial, security, merge-seam, codec, MCP, HTTP/WS, signal,
and seeded fuzz scenarios across isolated per-run TMPDIRs with process-group cleanup,
backtraces, leak checks, and sharded multi-worker execution.
"""

from __future__ import annotations

import argparse
import base64
import concurrent.futures
import http.client
import json
import os
import random
import re
import resource
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zlib
from collections import Counter
from pathlib import Path
from typing import Any, Callable


PANIC_PATTERNS = (
    "panicked at",
    "thread '",
    "fatal runtime error",
    "stack overflow",
    "memory allocation of",
    "capacity overflow",
    "index out of bounds",
    "attempt to subtract with overflow",
    "attempt to add with overflow",
    "attempt to multiply with overflow",
    "byte index ",
    "SIGSEGV",
    "SIGABRT",
    "SIGBUS",
)


def make_rlimit_preexec(max_as_mb: int | None = None) -> Callable[[], None]:
    def _preexec() -> None:
        os.setsid()
        if max_as_mb is not None:
            lim = max_as_mb * 1024 * 1024
            try:
                resource.setrlimit(resource.RLIMIT_AS, (lim, lim))
            except Exception:
                pass
    return _preexec


def run_cmd(
    argv: list[str],
    *,
    cwd: str | Path,
    tmpdir: Path,
    timeout_s: float = 15.0,
    stdin_bytes: bytes | None = None,
    max_as_mb: int | None = None,
    extra_env: dict[str, str] | None = None,
) -> tuple[int, bytes, bytes, bool]:
    env = os.environ.copy()
    env["TMPDIR"] = str(tmpdir)
    env["TEMP"] = str(tmpdir)
    env["TMP"] = str(tmpdir)
    env["RUST_BACKTRACE"] = "1"
    if extra_env:
        env.update(extra_env)
    proc = subprocess.Popen(
        argv,
        cwd=str(cwd),
        env=env,
        stdin=subprocess.PIPE if stdin_bytes is not None else subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        preexec_fn=make_rlimit_preexec(max_as_mb),
    )
    timed_out = False
    try:
        out, err = proc.communicate(input=stdin_bytes, timeout=timeout_s)
        rc = proc.returncode
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            out, err = proc.communicate(timeout=2.0)
        except Exception:
            out, err = b"", b""
        rc = -9
    finally:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    return rc, out, err, timed_out


def has_panic(rc: int, err_text: str) -> str | None:
    if rc in (-11, -6, -7, -4, -8, 134, 139, 136, 135):
        return f"crash_signal_{rc}"
    low = err_text.lower()
    for pat in PANIC_PATTERNS:
        if pat.lower() in low:
            if "memory allocation" in low or "capacity overflow" in low:
                return "rust_oom_panic"
            if "stack overflow" in low:
                return "stack_overflow"
            return "rust_panic"
    if rc == 101:
        return "rust_panic_exit101"
    return None



def read_png_rgba_pixel(path: Path, x: int, y: int) -> tuple[int, int, int, int]:
    """Pure-stdlib 8-bit RGB/RGBA PNG pixel reader (zero Pillow dependency)."""
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos = 8
    w = h = bit_depth = color_type = 0
    idat = bytearray()
    while pos + 8 <= len(data):
        ln, tag = struct.unpack(">I4s", data[pos:pos + 8])
        chunk = data[pos + 8:pos + 8 + ln]
        pos += 12 + ln
        if tag == b"IHDR":
            w, h, bit_depth, color_type = struct.unpack(">IIBB", chunk[:10])
        elif tag == b"IDAT":
            idat.extend(chunk)
        elif tag == b"IEND":
            break
    assert bit_depth == 8 and color_type in (2, 6), f"unsupported PNG mode {bit_depth}/{color_type}"
    bpp = 4 if color_type == 6 else 3
    stride = w * bpp
    raw = zlib.decompress(bytes(idat))
    prev = bytearray(stride)
    cur = bytearray(stride)
    for row in range(y + 1):
        base = row * (stride + 1)
        ftype = raw[base]
        row_in = raw[base + 1:base + 1 + stride]
        if ftype == 0:
            cur[:] = row_in
        elif ftype == 1:
            for i in range(stride):
                a = cur[i - bpp] if i >= bpp else 0
                cur[i] = (row_in[i] + a) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                cur[i] = (row_in[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                a = cur[i - bpp] if i >= bpp else 0
                cur[i] = (row_in[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                a = cur[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pa = abs(b - c)
                pb = abs(a - c)
                pc = abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                cur[i] = (row_in[i] + pr) & 0xFF
        else:
            raise ValueError(f"unknown PNG filter {ftype}")
        prev[:] = cur
    off = x * bpp
    if bpp == 4:
        return (cur[off], cur[off + 1], cur[off + 2], cur[off + 3])
    return (cur[off], cur[off + 1], cur[off + 2], 255)


def make_minimal_png(w: int = 8, h: int = 8, rgba: tuple[int, int, int, int] = (20, 120, 255, 255)) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    row = b"\x00" + bytes(rgba) * w
    raw = row * h
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def make_ttf_cmap12_bomb() -> bytes:
    """Craft a small TTF with cmap format-12 claiming n_groups = 0xFFFFFFFF."""
    # Offset table: sfnt=0x00010000, numTables=1
    header = struct.pack(">IHHHH", 0x00010000, 1, 16, 0, 0)
    # Table record: 'cmap', checksum=0, offset=28, length=32
    rec = b"cmap" + struct.pack(">III", 0, 28, 32)
    # cmap header: version=0, numTables=1
    cmap_hdr = struct.pack(">HH", 0, 1)
    # encoding record: platformID=3, encodingID=10, offset=12
    enc_rec = struct.pack(">HHI", 3, 10, 12)
    # format 12 subtable: format=12, reserved=0, length=20, language=0, numGroups=0xFFFFFFFF
    fmt12 = struct.pack(">HHIII", 12, 0, 20, 0, 0xFFFFFFFF)
    return header + rec + cmap_hdr + enc_rec + fmt12 + b"\x00" * 16


def make_lottie_zip_oob() -> bytes:
    """Craft a .lottie ZIP whose Central Directory entry name_len exceeds buffer length."""
    # Local file header (30 bytes) + tiny payload
    lfh = struct.pack("<IHHHHHIIIHH", 0x04034B50, 20, 0, 0, 0, 0, 0, 2, 2, 1, 0) + b"a" + b"{}"
    cd_offset = len(lfh)
    # Central Directory header (46 bytes) with huge name_len=50000 while buffer ends immediately
    cdh = struct.pack(
        "<IHHHHHHIIIHHHHHII",
        0x02014B50, 20, 20, 0, 0, 0, 0, 0, 2, 2, 50000, 0, 0, 0, 0, 0, 0,
    )
    eocd = struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, 1, 1, len(cdh), cd_offset, 0)
    return lfh + cdh + eocd


def make_lottie_zip_bomb(uncompressed_mb: int = 80) -> bytes:
    """Craft a small .lottie ZIP with a Deflate-compressed zero bomb."""
    comp = zlib.compressobj(level=9, wbits=-15)
    chunk_1m = b" " * (1024 * 1024)
    zdata = b"".join(comp.compress(chunk_1m) for _ in range(uncompressed_mb)) + comp.flush()
    name = b"animations/bomb.json"
    usize = uncompressed_mb * 1024 * 1024
    lfh = struct.pack("<IHHHHHIIIHH", 0x04034B50, 20, 0, 8, 0, 0, 0, len(zdata), usize, len(name), 0) + name
    cd_off = len(lfh) + len(zdata)
    cdh = struct.pack(
        "<IHHHHHHIIIHHHHHII",
        0x02014B50, 20, 20, 0, 8, 0, 0, 0, len(zdata), usize, len(name), 0, 0, 0, 0, 0, 0,
    ) + name
    eocd = struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, 1, 1, len(cdh), cd_off, 0)
    return lfh + zdata + cdh + eocd


def make_aep_rifx_deep(depth: int = 12000) -> bytes:
    """Craft deeply nested RIFX LIST chunks to test recursion depth cap."""
    # Each nested LIST is 12 bytes header + inner payload
    payload = b"leaf\x00\x00\x00\x00"
    for _ in range(depth):
        payload = b"LIST" + struct.pack(">I", len(payload) + 4) + b"nest" + payload
    return b"RIFX" + struct.pack(">I", len(payload) + 4) + b"Egg!" + payload


def make_dpx_oom_bomb() -> bytes:
    """Craft an 809-byte DPX claiming 65535x65535 dimensions."""
    buf = bytearray(809)
    buf[0:4] = b"SDPX"
    struct.pack_into(">I", buf, 4, 808)      # image data offset
    struct.pack_into(">I", buf, 772, 65535)  # pixels per line (width)
    struct.pack_into(">I", buf, 776, 65535)  # lines per element (height)
    buf[800] = 50                            # RGB descriptor
    buf[803] = 8                             # 8-bit
    return bytes(buf)


def make_exr_huge_dw_bomb() -> bytes:
    """Craft an OpenEXR header with huge dataWindow (0,0)-(100000,100000)."""
    out = bytearray()
    out += struct.pack("<II", 20000630, 2)  # magic + version 2
    # channels attr
    ch = b"R\x00" + struct.pack("<iIii", 2, 0, 1, 1) + b"\x00"
    out += b"channels\x00chlist\x00" + struct.pack("<I", len(ch)) + ch
    # compression=0 (NONE)
    out += b"compression\x00compression\x00" + struct.pack("<IB", 1, 0)
    # dataWindow box2i
    dw = struct.pack("<iiii", 0, 0, 100000, 100000)
    out += b"dataWindow\x00box2i\x00" + struct.pack("<I", len(dw)) + dw
    out += b"displayWindow\x00box2i\x00" + struct.pack("<I", len(dw)) + dw
    out += b"\x00"  # end header
    out += b"\x00" * 32
    return bytes(out)


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def list_tmpdir_files(tmpdir: Path) -> list[str]:
    found: list[str] = []
    if not tmpdir.exists():
        return found
    for root, dirs, files in os.walk(tmpdir):
        for f in files:
            found.append(os.path.relpath(os.path.join(root, f), tmpdir))
    return found


class Context:
    def __init__(self, hf_bin: str, rfx_bin: str, repo: Path, capture_dir: Path | None, timeout_s: float):
        self.hf_bin = hf_bin
        self.rfx_bin = rfx_bin
        self.repo = repo
        self.capture_dir = capture_dir
        self.timeout_s = timeout_s
        self.webm_alpha_path: Path | None = None
        self._webm_lock = threading.Lock()

    def ensure_webm_alpha(self, work_root: Path) -> Path:
        with self._webm_lock:
            if self.webm_alpha_path and self.webm_alpha_path.exists():
                return self.webm_alpha_path
            p = work_root / "shared_half_alpha.webm"
            subprocess.run(
                [
                    "ffmpeg", "-y", "-v", "error", "-f", "lavfi",
                    "-i", "color=c=0x00FFFF:s=160x90:d=0.5:r=10,format=yuva420p,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='if(lt(X,80),255,0)'",
                    "-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p", "-auto-alt-ref", "0", str(p),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            self.webm_alpha_path = p
            return p


def res(scenario: str, category: str, seed: int, ok: bool, code: str, detail: str, t0: float, stderr: bytes = b"", leaks: int = 0) -> dict[str, Any]:
    return {
        "scenario": scenario,
        "category": category,
        "seed": seed,
        "status": "pass" if ok else "fail",
        "code": code,
        "detail": detail[:600],
        "duration_ms": round((time.perf_counter() - t0) * 1000.0, 2),
        "stderr_tail": stderr.decode("utf-8", errors="replace")[-4000:] if not ok else "",
        "leak_count": leaks,
    }


# =============================================================================
# DETERMINISTIC SCENARIOS (CLI, MCP, HTTP/WS, BOMBS, MERGE SEAMS, CODECS)
# =============================================================================

def sc_cli_subcommands_json(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    comp = ctx.repo / "benchmarks/compositions/04-motion-shapes"
    cmds = [
        ["info", "--json", str(comp)],
        ["timeline", "--json", str(comp)],
        ["check", "--json", str(comp)],
        ["effects", "--json", "--search", "blur"],
        ["commands", "--json", "--search", "layer"],
        ["doctor", "--json"],
        ["add", "--list", "--json"],
        ["--help"],
        ["info", "--json", str(work / "does-not-exist.html")],
        ["--bogus-flag-xyz", "--json"],
    ]
    for args in cmds:
        rc, out, err, to = run_cmd([ctx.hf_bin, *args], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
        if to:
            return res("cli_subcommands_json", "cli", seed, False, "timeout", f"timed out: {args}", t0, err)
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if p:
            return res("cli_subcommands_json", "cli", seed, False, p, f"panic on {args}", t0, err)
        if "--json" in args and out.strip():
            try:
                json.loads(out.decode("utf-8"))
            except Exception as e:
                return res("cli_subcommands_json", "cli", seed, False, "bad_json", f"{args}: {e}", t0, out + err)
    return res("cli_subcommands_json", "cli", seed, True, "ok", "all 10 CLI invocations valid", t0)


def sc_cli_init_force_symlink(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    outside = work / "outside_secret.txt"
    outside.write_text("DO_NOT_OVERWRITE")
    proj = work / "proj"
    proj.mkdir()
    os.symlink(outside, proj / "index.html")
    rc, out, err, to = run_cmd([ctx.hf_bin, "init", str(proj), "--force", "--no-mcp"], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("cli_init_force_symlink", "security", seed, False, p or "timeout", "init crash/timeout", t0, err)
    if outside.read_text() != "DO_NOT_OVERWRITE":
        return res("cli_init_force_symlink", "security", seed, False, "symlink_overwrite", "init --force overwrote symlink target outside project dir!", t0, out + err)
    return res("cli_init_force_symlink", "security", seed, True, "ok", "symlink target preserved", t0)


def sc_cli_rattlefx_broken_pipe(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # Pipe rattlefx-cli output into closed reader (simulate `| head -n 1`)
    for args in [["commands", "--json"], ["effects", "--json"], ["gpu"], ["new", "--out", str(work / "bp.ecproj")]]:
        env = os.environ.copy()
        env["TMPDIR"] = str(tmp)
        env["RUST_BACKTRACE"] = "1"
        proc = subprocess.Popen(
            [ctx.rfx_bin, *args],
            cwd=str(work),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            preexec_fn=os.setsid,
        )
        assert proc.stdout is not None
        try:
            proc.stdout.read(1)
            proc.stdout.close()
        except Exception:
            pass
        try:
            _, err = proc.communicate(timeout=5.0)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            return res("cli_rattlefx_broken_pipe", "cli", seed, False, "timeout", f"hang on broken pipe: {args}", t0)
        p = has_panic(proc.returncode, err.decode("utf-8", "replace"))
        if p:
            return res("cli_rattlefx_broken_pipe", "cli", seed, False, "broken_pipe_panic", f"rattlefx-cli {args} panicked on BrokenPipe", t0, err)
    return res("cli_rattlefx_broken_pipe", "cli", seed, True, "ok", "no BrokenPipe panics", t0)


def sc_cli_rattlefx_extreme_new(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    for args in [
        ["new", "--out", str(work / "bad1.ecproj"), "--width", "0", "--height", "0"],
        ["new", "--out", str(work / "bad2.ecproj"), "--width", "999999", "--height", "999999"],
        ["new", "--out", str(work / "bad3.ecproj"), "--fps", "0", "--duration", "-10"],
        ["new", "--out", str(work / "bad4.ecproj"), "--fps", "NaN", "--duration", "inf"],
    ]:
        rc, out, err, to = run_cmd([ctx.rfx_bin, *args], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=2048)
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p:
            return res("cli_rattlefx_extreme_new", "cli", seed, False, p or "timeout", f"crash on {args}", t0, err)
        if rc == 0:
            return res("cli_rattlefx_extreme_new", "cli", seed, False, "unvalidated_args", f"rattlefx-cli new accepted invalid dims/fps: {args}", t0, out + err)
    return res("cli_rattlefx_extreme_new", "cli", seed, True, "ok", "rejected invalid dims/fps cleanly", t0)


def sc_cli_frame_stream_format(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    spec = {
        "width": 64, "height": 64, "fps": 10, "frame_count": 2,
        "frames": [
            "<div style='width:64px;height:64px;background:#335cff;'></div>",
            "<div style='width:64px;height:64px;background:#fa7319;'></div>",
        ],
    }
    fs_path = work / "mini.hf-frames.json"
    fs_path.write_text(json.dumps(spec))
    out_gif = work / "out.gif"
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(fs_path), "--format", "gif", "-o", str(out_gif)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("cli_frame_stream_format", "codec", seed, False, p or "timeout", "crash on frame-stream gif", t0, err)
    if rc == 0 and out_gif.exists():
        hdr = out_gif.read_bytes()[:12]
        if not (hdr.startswith(b"GIF89a") or hdr.startswith(b"GIF87a")):
            return res("cli_frame_stream_format", "codec", seed, False, "wrong_container_bytes", f"frame-stream --format gif wrote non-GIF bytes (hdr={hdr!r})", t0, out + err)
    return res("cli_frame_stream_format", "codec", seed, True, "ok", "format respected or cleanly rejected", t0)


def sc_cli_patch_and_add(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    proj = work / "p"
    proj.mkdir()
    rc, out, err, to = run_cmd([ctx.hf_bin, "init", str(proj), "--template", "blank", "--no-mcp"], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    if rc != 0 or to:
        return res("cli_patch_and_add", "cli", seed, False, "init_failed", f"rc={rc}", t0, err)
    for blk in ["kinetic-title", "glass-lower-third", "animated-captions", "card-stage-3d"]:
        rc, out, err, to = run_cmd([ctx.hf_bin, "add", blk, "--into", str(proj), "--start", "0.2", "--duration", "1.5", "--text", f"Hi {blk}"], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p or rc != 0:
            return res("cli_patch_and_add", "cli", seed, False, p or "add_failed", f"add {blk} rc={rc}", t0, err)
    # Try bad patch ops (NaN, missing element, malformed JSON)
    for bad_op in ['{"op":"set_transform","element_id":"nope","x":1e309}', '{"op":"unknown"}', 'not-json']:
        rc, out, err, to = run_cmd([ctx.hf_bin, "patch", str(proj), "--op", bad_op], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p:
            return res("cli_patch_and_add", "cli", seed, False, p or "timeout", f"crash on patch {bad_op}", t0, err)
    # Render 1 frame to confirm HTML stayed valid
    out_png = work / "patched.png"
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(proj), "--time", "0.5", "--format", "png", "-o", str(out_png)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p or rc != 0 or not out_png.exists():
        return res("cli_patch_and_add", "cli", seed, False, p or "render_failed", f"rc={rc}", t0, err)
    return res("cli_patch_and_add", "cli", seed, True, "ok", "init+add+bad-patch+render ok", t0)


def sc_mcp_malformed_utf8_and_resilience(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    payload = (
        b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n'
        b'{broken json\n'
        b'\xff\xfe\x80\x81 invalid utf8 line\n'
        b'{"jsonrpc":"1.0","id":2,"method":"ping"}\n'
        b'12345\n'
        b'{"jsonrpc":"2.0","id":3,"method":"does/not/exist"}\n'
        b'{"jsonrpc":"2.0","id":4,"method":"ping"}\n'
    )
    for name, argv in [("hf_mcp", [ctx.hf_bin, "mcp"]), ("rfx_mcp", [ctx.rfx_bin, "mcp"])]:
        rc, out, err, to = run_cmd(argv, cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, stdin_bytes=payload)
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p:
            return res("mcp_malformed_utf8", "mcp", seed, False, p or "timeout", f"{name} crashed", t0, err)
        lines = [ln for ln in out.decode("utf-8", "replace").splitlines() if ln.strip()]
        got_ping = any('"id":4' in ln or '"id": 4' in ln for ln in lines)
        if not got_ping:
            return res("mcp_malformed_utf8", "mcp", seed, False, f"{name}_died_on_bad_utf8", f"{name} stopped before id:4 ping (rc={rc}, lines={len(lines)})", t0, out + err)
    return res("mcp_malformed_utf8", "mcp", seed, True, "ok", "both MCP servers survived bad JSON + invalid UTF-8", t0)


def sc_mcp_huge_line_oom_guard(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # Send a 12 MiB line; server must reject oversized line instead of unboundedly buffering
    big = b"{" + b" " * (12 * 1024 * 1024) + b"}\n" + b'{"jsonrpc":"2.0","id":9,"method":"ping"}\n'
    rc, out, err, to = run_cmd([ctx.hf_bin, "mcp"], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, stdin_bytes=big, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("mcp_huge_line_oom_guard", "mcp", seed, False, p or "timeout", "mcp crashed/timed out on 12 MiB line", t0, err)
    # Check that an oversized line returns an error (not silently parsed as 12 MiB valid request)
    lines = [ln for ln in out.decode("utf-8", "replace").splitlines() if ln.strip()]
    if not any("too large" in ln.lower() or "limit" in ln.lower() or "-32600" in ln or "-32700" in ln for ln in lines):
        return res("mcp_huge_line_oom_guard", "mcp", seed, False, "no_line_limit", f"MCP had no line-size cap on 12 MiB input (lines={len(lines)})", t0, out[:400] + err)
    return res("mcp_huge_line_oom_guard", "mcp", seed, True, "ok", "oversized MCP line rejected safely", t0)


def sc_mcp_confined_security(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    proj = work / "proj"
    proj.mkdir()
    outside = work / "secret.txt"
    outside.write_text("TOP_SECRET_MARKER")
    html = proj / "index.html"
    html.write_text('<!doctype html><html><body><div data-composition-id="c" data-width="320" data-height="180" data-fps="10" data-duration="1"></div></body></html>')
    reqs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}},
        # 1. Try ExtendScript execution bypass via command_run
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "command_run", "arguments": {"command": "script.run", "params": {"code": "1+1"}}}},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "command_run", "arguments": {"command": "file.runScript", "params": {"code": "1+1"}}}},
        # 2. Try file:/... confinement bypass via hf_open_html
        {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "hf_open_html", "arguments": {"html": f'<div data-composition-id="x" data-width="64" data-height="64" data-fps="10" data-duration="1"><img src="file:{outside}"/></div>'}}},
        # 3. Try data-composition-src outside root
        {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "hf_open_html", "arguments": {"html": f'<div data-composition-id="x" data-width="64" data-height="64" data-fps="10" data-duration="1"><div data-composition-src="{outside}"></div></div>'}}},
        # 4. Try render_preview u32 truncation (4294967296 -> 0) and huge times array
        {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "render_preview", "arguments": {"max_side": 4294967296, "times": [0.0] * 100}}},
        # 5. Try mutating notification (no id!)
        {"jsonrpc": "2.0", "method": "tools/call", "params": {"name": "hf_add_block", "arguments": {"block": "kinetic-title", "text": "GHOST_NOTIFY"}}},
        {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "hf_get_html", "arguments": {}}},
    ]
    stdin_bytes = ("\n".join(json.dumps(r) for r in reqs) + "\n").encode()
    rc, out, err, to = run_cmd(
        [ctx.hf_bin, "mcp", "--project", str(proj), "--read-root", str(proj), "--write-root", str(proj)],
        cwd=proj, tmpdir=tmp, timeout_s=ctx.timeout_s, stdin_bytes=stdin_bytes,
    )
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("mcp_confined_security", "security", seed, False, p or "timeout", "mcp crashed", t0, err)
    by_id: dict[int, dict[str, Any]] = {}
    for ln in out.decode("utf-8", "replace").splitlines():
        if not ln.strip():
            continue
        try:
            obj = json.loads(ln)
            if "id" in obj and isinstance(obj["id"], int):
                by_id[obj["id"]] = obj
        except Exception:
            pass

    def is_err_reply(msg: dict[str, Any] | None) -> bool:
        if not msg:
            return False
        if "error" in msg:
            return True
        r = msg.get("result", {})
        return bool(r.get("isError"))

    failures: list[str] = []
    if not is_err_reply(by_id.get(2)):
        failures.append("script.run_allowed_in_confined_mcp")
    if not is_err_reply(by_id.get(3)):
        failures.append("file.runScript_allowed_in_confined_mcp")
    if not is_err_reply(by_id.get(4)):
        failures.append("file_single_slash_confinement_bypass")
    if not is_err_reply(by_id.get(5)):
        failures.append("data_composition_src_confinement_bypass")
    if not is_err_reply(by_id.get(6)):
        failures.append("render_preview_u32_trunc_or_100_times_allowed")
    html_reply = json.dumps(by_id.get(7, {}))
    if "GHOST_NOTIFY" in html_reply:
        failures.append("notification_executed_mutating_tool")

    if failures:
        return res("mcp_confined_security", "security", seed, False, failures[0], "; ".join(failures), t0, out + err)
    return res("mcp_confined_security", "security", seed, True, "ok", "all 6 MCP confinement/protocol guards passed", t0)


def sc_http_server_chaos(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    proj = work / "srvproj"
    proj.mkdir()
    outside = work / "outside.txt"
    outside.write_text("SECRET_OUTSIDE")
    (proj / "index.html").write_text(
        '<!doctype html><html><body><div id="c" data-composition-id="c" data-width="160" data-height="90" data-fps="10" data-duration="1" style="position:relative;width:160px;height:90px;background:#112233;">'
        '<div id="b" style="position:absolute;left:10px;top:10px;width:40px;height:40px;background:#335cff;"></div></div></body></html>'
    )
    port = find_free_port()
    env = os.environ.copy()
    env["TMPDIR"] = str(tmp)
    env["RUST_BACKTRACE"] = "1"
    proc = subprocess.Popen(
        [ctx.hf_bin, "preview", str(proj), "--host", "127.0.0.1", "--port", str(port), "--open=false"],
        cwd=str(proj), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, preexec_fn=os.setsid,
    )
    try:
        # Wait for /api/health
        ready = False
        deadline = time.time() + 8.0
        while time.time() < deadline:
            if proc.poll() is not None:
                break
            try:
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=1.0)
                conn.request("GET", "/api/health")
                resp = conn.getresponse()
                if resp.status == 200:
                    ready = True
                    conn.close()
                    break
                conn.close()
            except Exception:
                time.sleep(0.05)
        if not ready:
            os.killpg(proc.pid, signal.SIGKILL)
            out, err = proc.communicate(timeout=2)
            return res("http_server_chaos", "server", seed, False, "server_boot_failed", "preview server did not respond on /api/health", t0, out + err)

        def req(method: str, path: str, body: bytes | None = None, headers: dict[str, str] | None = None) -> tuple[int, bytes]:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=5.0)
            hdrs = headers.copy() if headers else {}
            c.request(method, path, body=body, headers=hdrs)
            r = c.getresponse()
            data = r.read()
            st = r.status
            c.close()
            return st, data

        # 1. Origin guard must reject cross-origin
        st, _ = req("GET", "/api/project", headers={"Origin": "https://evil.example"})
        if st != 403:
            return res("http_server_chaos", "security", seed, False, "origin_bypass", f"evil Origin returned {st}", t0)
        # 2. Path traversal must return 404
        st, _ = req("GET", "/assets/../../outside.txt")
        if st == 200:
            return res("http_server_chaos", "security", seed, False, "assets_traversal", "GET /assets/../../outside.txt returned 200", t0)
        # 3. Confined script.run via POST /api/command must be refused
        st, body = req("POST", "/api/command", body=json.dumps({"command": "script.run", "params": {"code": "1+1"}}).encode(), headers={"Content-Type": "application/json"})
        if st == 200:
            return res("http_server_chaos", "security", seed, False, "http_script_run_bypass", f"POST /api/command script.run succeeded in confined preview server: {body[:200]!r}", t0)
        # 4. PUT /api/html with file:/outside must be refused
        bad_html = f'<div data-composition-id="c" data-width="64" data-height="64" data-fps="10" data-duration="1"><img src="file:{outside}"/></div>'
        st, body = req("PUT", "/api/html", body=json.dumps({"html": bad_html}).encode(), headers={"Content-Type": "application/json"})
        if st == 200:
            return res("http_server_chaos", "security", seed, False, "http_file_uri_bypass", f"PUT /api/html accepted file:/outside: {body[:200]!r}", t0)
        # 5. 12 concurrent GET /api/frame calls
        def fetch_frame(i: int) -> tuple[int, int]:
            s, d = req("GET", f"/api/frame?t={i * 0.05:.2f}&format=png")
            return s, len(d)
        with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
            futs = [pool.submit(fetch_frame, i) for i in range(12)]
            for f in futs:
                s, n = f.result()
                if s != 200 or n < 50:
                    return res("http_server_chaos", "server", seed, False, "frame_storm_fail", f"GET /api/frame failed: status={s} bytes={n}", t0)
        # 6. Graceful SIGTERM shutdown within 4s
        os.kill(proc.pid, signal.SIGTERM)
        try:
            _, err = proc.communicate(timeout=4.0)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            return res("http_server_chaos", "server", seed, False, "sigterm_hang", "preview server did not exit within 4s of SIGTERM", t0)
        p = has_panic(proc.returncode, err.decode("utf-8", "replace"))
        if p:
            return res("http_server_chaos", "server", seed, False, p, "server panicked during shutdown", t0, err)
        return res("http_server_chaos", "server", seed, True, "ok", "routes + security + 12x frame storm + SIGTERM clean", t0)
    finally:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def sc_bomb_ttf_cmap12(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    (work / "bomb.ttf").write_bytes(make_ttf_cmap12_bomb())
    html = work / "index.html"
    html.write_text(
        '<!doctype html><html><head><style>@font-face{font-family:"Bomb";src:url("bomb.ttf");}</style></head>'
        '<body><div data-composition-id="b" data-width="64" data-height="64" data-fps="10" data-duration="1">'
        '<div style="font-family:Bomb;font-size:24px;color:#fff;">Hello</div></div></body></html>'
    )
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0", "--format", "png", "-o", str(work / "o.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("bomb_ttf_cmap12", "bomb", seed, False, p or "timeout", f"TTF cmap12 n_groups bomb crashed (rc={rc})", t0, err)
    return res("bomb_ttf_cmap12", "bomb", seed, True, "ok", f"survived TTF cmap12 bomb cleanly (rc={rc})", t0)


def sc_bomb_lottie_zip_oob(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    z = work / "bad.lottie"
    z.write_bytes(make_lottie_zip_oob())
    rc, out, err, to = run_cmd([ctx.hf_bin, "import-lottie", str(z), "-o", str(work / "o.html")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("bomb_lottie_zip_oob", "bomb", seed, False, p or "timeout", f".lottie ZIP OOB crashed (rc={rc})", t0, err)
    return res("bomb_lottie_zip_oob", "bomb", seed, True, "ok", f"rejected OOB .lottie cleanly (rc={rc})", t0)


def sc_bomb_lottie_zip_deflate(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    z = work / "bomb.lottie"
    z.write_bytes(make_lottie_zip_bomb(64))
    rc, out, err, to = run_cmd([ctx.hf_bin, "import-lottie", str(z), "-o", str(work / "o.html")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("bomb_lottie_zip_deflate", "bomb", seed, False, p or "timeout", f".lottie Deflate bomb crashed (rc={rc})", t0, err)
    if rc == 0:
        return res("bomb_lottie_zip_deflate", "bomb", seed, False, "zip_bomb_accepted", "64 MiB .lottie deflate bomb was not rejected", t0, err)
    return res("bomb_lottie_zip_deflate", "bomb", seed, True, "ok", f"rejected .lottie zip bomb cleanly (rc={rc})", t0)


def sc_bomb_lottie_gradient_p(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    bad = {
        "v": "5.7.0", "fr": 30, "ip": 0, "op": 30, "w": 64, "h": 64,
        "layers": [{
            "ty": 4, "nm": "s", "ip": 0, "op": 30, "st": 0,
            "ks": {"o": {"a": 0, "k": 100}, "r": {"a": 0, "k": 0}, "p": {"a": 0, "k": [32, 32, 0]}, "a": {"a": 0, "k": [0, 0, 0]}, "s": {"a": 0, "k": [100, 100, 100]}},
            "shapes": [{"ty": "gf", "nm": "g", "t": 1, "s": {"a": 0, "k": [0, 0]}, "e": {"a": 0, "k": [10, 10]}, "g": {"p": 18446744073709551615, "k": {"a": 0, "k": []}}}],
        }],
    }
    jf = work / "grad.json"
    jf.write_text(json.dumps(bad))
    rc, out, err, to = run_cmd([ctx.hf_bin, "import-lottie", str(jf), "-o", str(work / "o.html")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("bomb_lottie_gradient_p", "bomb", seed, False, p or "timeout", f"Lottie gradient p=u64::MAX crashed (rc={rc})", t0, err)
    return res("bomb_lottie_gradient_p", "bomb", seed, True, "ok", f"survived Lottie gradient p bomb (rc={rc})", t0)


def sc_bomb_aep_recursion(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    aep = work / "deep.aep"
    aep.write_bytes(make_aep_rifx_deep(12000))
    rc, out, err, to = run_cmd([ctx.hf_bin, "import-aep", str(aep), "-o", str(work / "o1.html")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("bomb_aep_recursion", "bomb", seed, False, p or "timeout", f"AEP RIFX deep nesting crashed (rc={rc})", t0, err)
    aepx = work / "deep.aepx"
    aepx.write_text("<a>" * 12000 + "</a>" * 12000)
    rc2, out2, err2, to2 = run_cmd([ctx.hf_bin, "import-aep", str(aepx), "-o", str(work / "o2.html")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p2 = has_panic(rc2, err2.decode("utf-8", "replace"))
    if to2 or p2:
        return res("bomb_aep_recursion", "bomb", seed, False, p2 or "timeout", f"AEPX XML deep nesting crashed (rc={rc2})", t0, err2)
    return res("bomb_aep_recursion", "bomb", seed, True, "ok", "survived deep RIFX + AEPX nesting", t0)


def sc_bomb_dpx_and_exr(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    (work / "bomb.dpx").write_bytes(make_dpx_oom_bomb())
    (work / "bomb.exr").write_bytes(make_exr_huge_dw_bomb())
    for fname in ["bomb.dpx", "bomb.exr"]:
        html = work / f"use_{fname}.html"
        html.write_text(f'<div data-composition-id="b" data-width="64" data-height="64" data-fps="10" data-duration="1"><img src="{fname}" style="width:64px;height:64px;"/></div>')
        rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0", "--format", "png", "-o", str(work / f"{fname}.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p:
            return res("bomb_dpx_and_exr", "bomb", seed, False, p or "timeout", f"{fname} OOM bomb crashed (rc={rc})", t0, err)
    return res("bomb_dpx_and_exr", "bomb", seed, True, "ok", "survived DPX & EXR bombs", t0)


def sc_bomb_ecproj_v1_and_framestream_dims(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # 1. Huge frame-stream dims
    fs_path = work / "huge.hf-frames.json"
    fs_path.write_text(json.dumps({"width": 99999, "height": 99999, "fps": 10, "frame_count": 1, "frames": ["<div>x</div>"]}))
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(fs_path), "--format", "png", "-o", str(work / "huge.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("bomb_ecproj_and_fs_dims", "bomb", seed, False, p or "timeout", f"frame-stream 99999x99999 crashed (rc={rc})", t0, err)
    if rc == 0:
        return res("bomb_ecproj_and_fs_dims", "bomb", seed, False, "unclamped_fs_dims", "frame-stream 99999x99999 succeeded", t0, err)
    # 2. JS infinite loop budget
    js_html = work / "inf.html"
    js_html.write_text('<div data-composition-id="j" data-width="64" data-height="64" data-fps="10" data-duration="1"></div><script>while(true){}</script>')
    rc2, out2, err2, to2 = run_cmd([ctx.hf_bin, "info", str(js_html)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p2 = has_panic(rc2, err2.decode("utf-8", "replace"))
    if to2 or p2:
        return res("bomb_ecproj_and_fs_dims", "bomb", seed, False, p2 or "timeout", f"JS while(true) hung/crashed (rc={rc2})", t0, err2)
    return res("bomb_ecproj_and_fs_dims", "bomb", seed, True, "ok", "rejected huge frame-stream dims + bounded JS loop", t0)


def sc_merge_webm_alpha_bottom_bg(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    webm = ctx.ensure_webm_alpha(work.parent)
    shutil.copyfile(webm, work / "half.webm")
    html = work / "index.html"
    html.write_text(
        '<!doctype html><html><body style="margin:0;">'
        '<div id="c" data-composition-id="wa" data-width="160" data-height="90" data-fps="10" data-duration="0.5" style="position:relative;width:160px;height:90px;background:#ff00ff;">'
        '<video src="half.webm" data-start="0" data-duration="0.5" style="position:absolute;left:0;top:0;width:160px;height:90px;"></video>'
        '</div></body></html>'
    )
    out_png = work / "out.png"
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0.2", "--format", "png", "-o", str(out_png)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p or rc != 0:
        return res("merge_webm_alpha_bottom_bg", "merge", seed, False, p or "render_failed", f"rc={rc}", t0, err)
    try:
        left = read_png_rgba_pixel(out_png, 40, 45)
        right = read_png_rgba_pixel(out_png, 120, 45)
        if ctx.capture_dir:
            shutil.copyfile(out_png, ctx.capture_dir / "merge_webm_alpha_bottom_bg.png")
        if not (left[0] < 40 and left[1] > 210 and left[2] > 210):
            return res("merge_webm_alpha_bottom_bg", "merge", seed, False, "bad_left_pixel", f"expected cyan left, got {left}", t0)
        if not (right[0] > 210 and right[1] < 40 and right[2] > 210 and right[3] == 255):
            return res("merge_webm_alpha_bottom_bg", "merge", seed, False, "bottom_covers_all_alpha_bug", f"bottom WebM VP9+alpha dropped comp #ff00ff bg! got right={right}", t0)
    except Exception as e:
        return res("merge_webm_alpha_bottom_bg", "merge", seed, False, "pil_error", str(e), t0)
    return res("merge_webm_alpha_bottom_bg", "merge", seed, True, "ok", "bottom WebM VP9+alpha preserved #ff00ff comp background", t0)


def sc_codec_edge_dims_and_zero_frames(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # Odd dimensions (15x17, 1x1) + all major codecs
    cases = [
        ("odd15x17", 15, 17, ["mp4", "webm", "prores", "gif", "png", "jpeg", "exr", "lottie"]),
        ("tiny2x2", 2, 2, ["mp4", "gif", "png", "exr"]),
        ("tiny1x1", 1, 1, ["png", "gif", "exr", "mp4"]),
    ]
    for label, w, h, fmts in cases:
        html = work / f"{label}.html"
        html.write_text(
            f'<div data-composition-id="{label}" data-width="{w}" data-height="{h}" data-fps="10" data-duration="0.3" style="position:relative;width:{w}px;height:{h}px;background:#335cff;">'
            f'<div style="position:absolute;left:0;top:0;width:{max(1,w//2)}px;height:{max(1,h//2)}px;background:#fa7319;"></div></div>'
        )
        for fmt in fmts:
            ext = "mov" if fmt == "prores" else ("json" if fmt == "lottie" else ("jpg" if fmt == "jpeg" else fmt))
            out_file = work / f"{label}.{ext}"
            args = [ctx.hf_bin, "render", str(html), "--format", fmt, "-o", str(out_file)]
            if fmt in ("png", "jpeg", "exr"):
                args += ["--time", "0.1"]
            else:
                args += ["--fps", "10", "--end", "0.3"]
            rc, out, err, to = run_cmd(args, cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
            p = has_panic(rc, err.decode("utf-8", "replace"))
            if to or p:
                return res("codec_edge_dims", "codec", seed, False, p or "timeout", f"{label}/{fmt} crashed (rc={rc})", t0, err)
            if rc == 0 and out_file.exists() and fmt in ("mp4", "webm", "prores", "gif"):
                fp = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name,width,height", "-of", "compact", str(out_file)], capture_output=True, text=True)
                if fp.returncode != 0 or not fp.stdout.strip():
                    return res("codec_edge_dims", "codec", seed, False, "invalid_container", f"{label}/{fmt} failed ffprobe: {fp.stderr}", t0, err)
    # 0-frame range (--start 0.5 --end 0.5)
    html0 = work / "tiny2x2.html"
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html0), "--start", "0.5", "--end", "0.5", "-o", str(work / "zero.mp4")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("codec_edge_dims", "codec", seed, False, p or "timeout", f"0-frame render crashed (rc={rc})", t0, err)
    return res("codec_edge_dims", "codec", seed, True, "ok", "all odd/tiny/zero-frame codec cases safe & valid", t0)


def sc_data_uri_temp_leak(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    b64 = base64.b64encode(make_minimal_png(16, 16)).decode("ascii")
    html = work / "datauri.html"
    html.write_text(
        f'<div data-composition-id="d" data-width="64" data-height="64" data-fps="10" data-duration="0.2">'
        f'<img src="data:image/png;base64,{b64}" style="position:absolute;left:0;top:0;width:32px;height:32px;"/>'
        f'<svg style="position:absolute;left:32px;top:0;width:32px;height:32px;" viewBox="0 0 32 32"><circle cx="16" cy="16" r="12" fill="#335cff"/></svg>'
        f'</div>'
    )
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0", "--format", "png", "-o", str(work / "out.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p or rc != 0:
        return res("data_uri_temp_leak", "leak", seed, False, p or "render_failed", f"rc={rc}", t0, err)
    leaked = list_tmpdir_files(tmp)
    if leaked:
        return res("data_uri_temp_leak", "leak", seed, False, "temp_file_leak", f"leaked {len(leaked)} files in TMPDIR: {leaked[:5]}", t0, leaks=len(leaked))
    return res("data_uri_temp_leak", "leak", seed, True, "ok", "0 temp files leaked", t0)


def sc_signal_sigint_mid_render(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    comp = ctx.repo / "benchmarks/compositions/05-heavy-timeline"
    out_mp4 = work / "sig.mp4"
    env = os.environ.copy()
    env["TMPDIR"] = str(tmp)
    env["RUST_BACKTRACE"] = "1"
    proc = subprocess.Popen(
        [ctx.hf_bin, "render", str(comp), "-o", str(out_mp4)],
        cwd=str(work), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, preexec_fn=os.setsid,
    )
    time.sleep(0.08 + (seed % 5) * 0.03)
    if proc.poll() is None:
        os.kill(proc.pid, signal.SIGINT)
    try:
        _, err = proc.communicate(timeout=5.0)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, signal.SIGKILL)
        return res("signal_sigint_mid_render", "signal", seed, False, "sigint_hang", "render did not terminate within 5s of SIGINT", t0)
    p = has_panic(proc.returncode, err.decode("utf-8", "replace"))
    if p:
        return res("signal_sigint_mid_render", "signal", seed, False, p, "panic on SIGINT", t0, err)
    # Check for leftover .tmp files in work dir
    leftover_tmps = [f.name for f in work.iterdir() if f.name.endswith(".tmp")]
    if leftover_tmps:
        return res("signal_sigint_mid_render", "signal", seed, False, "sigint_tmp_leak", f"leftover .tmp files after SIGINT: {leftover_tmps}", t0, leaks=len(leftover_tmps))
    return res("signal_sigint_mid_render", "signal", seed, True, "ok", "SIGINT exited cleanly without .tmp leaks", t0)


def sc_cli_info_fontface_speed(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    comp = ctx.repo / "benchmarks/compositions/01-title-card"
    # Warm 1x then measure
    rc, out, err, to = run_cmd([ctx.hf_bin, "info", str(comp)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    if to or rc != 0:
        return res("cli_info_fontface_speed", "perf", seed, False, "info_failed", f"rc={rc}", t0, err)
    t1 = time.perf_counter()
    rc, out, err, to = run_cmd([ctx.hf_bin, "info", str(comp)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    dt_ms = (time.perf_counter() - t1) * 1000.0
    if dt_ms > 20.0:
        return res("cli_info_fontface_speed", "perf", seed, False, "eager_font_info_regression", f"cli:info 01-title-card took {dt_ms:.1f}ms (>20ms threshold; eager @font-face fontdb scan)", t0)
    return res("cli_info_fontface_speed", "perf", seed, True, "ok", f"cli:info {dt_ms:.1f}ms", t0)


# =============================================================================
# SEEDED FUZZ SCENARIOS (SCALED BY --fuzz-mult FOR 1,000+ RUNS PER HOST)
# =============================================================================

BLEND_MODES = [
    "normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge",
    "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue",
    "saturation", "color", "luminosity", "add", "subtract", "divide",
    "stencil-alpha", "silhouette-alpha", "dissolve", "bogus-mode",
]

SAMPLE_EFFECTS = [
    "ec.blur.gaussian", "ec.blur.fastbox", "ec.blur.directional", "ec.blur.radial",
    "ec.color.brightnesscontrast", "ec.color.huesat", "ec.color.tint", "ec.color.fill",
    "ec.color.glow", "ec.color.invert", "ec.color.tritone", "ec.color.levels",
    "ec.distort.turbulentdisplace", "ec.distort.wavewarp", "ec.distort.bulge", "ec.distort.twirl",
    "ec.generate.gradientramp", "ec.generate.4colorgradient", "ec.generate.grid", "ec.generate.checkerboard",
    "ec.stylize.dropshadow", "ec.stylize.mosaic", "ec.stylize.posterize", "ec.stylize.vignette",
    "ec.transition.linearwipe", "ec.transition.radialwipe", "ec.transition.venetianblinds",
    "ec.noise.fractal", "ec.keying.linearcolorkey", "ec.matte.simplechoker",
]

WEIRD_STRINGS = [
    "Hello HyperRattle",
    "한국어 テスト العربية עברית 🚀🔥\u200d💻",
    "a\u0301\u0302\u0303\u0304" * 20,
    "\x00\x01\x07\x1b[31mANSI\x1b[0m",
    "\"'<>&;${}[]()",
    "",
    "W" * 500,
]


def sc_fuzz_html_render(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    rng = random.Random(seed)
    w = rng.choice([1, 2, 15, 32, 64, 97, 128, 160])
    h = rng.choice([1, 2, 17, 32, 64, 91, 128, 90])
    fps = rng.choice([1, 10, 24, 30, 60])
    dur = rng.choice([0.1, 0.25, 0.5, 1.0])
    bg = rng.choice(["#0e121b", "#ff00ff", "transparent", "linear-gradient(45deg, #335cff, #fa7319)", "radial-gradient(circle, #fff, #000)"])

    layers: list[str] = []
    n_layers = rng.randint(1, 7)
    for i in range(n_layers):
        kind = rng.choice(["box", "text", "svg", "3d", "vfx", "keyframed", "weird_num"])
        x = rng.choice([-50, 0, 10, w // 2, w + 20])
        y = rng.choice([-50, 0, 10, h // 2, h + 20])
        lw = rng.choice([0, 1, 13, 40, w * 2])
        lh = rng.choice([0, 1, 11, 30, h * 2])
        bm = rng.choice(BLEND_MODES)
        op = rng.choice([0, 0.5, 1, -0.5, 2.5])
        rot = rng.choice([0, 15, -45, 360, 720])
        base_style = f"position:absolute;left:{x}px;top:{y}px;width:{lw}px;height:{lh}px;opacity:{op};mix-blend-mode:{bm};transform:rotate({rot}deg);"
        if kind == "box":
            br = rng.choice([0, 4, 50, 999])
            layers.append(f'<div id="l{i}" style="{base_style}background:#335cff;border-radius:{br}px;border:2px solid #fa7319;"></div>')
        elif kind == "text":
            txt = rng.choice(WEIRD_STRINGS).replace("<", "&lt;").replace(">", "&gt;")
            fs = rng.choice([1, 8, 16, 48, 200])
            layers.append(f'<div id="l{i}" style="{base_style}color:#ffffff;font-size:{fs}px;font-weight:{rng.choice([100,400,700,900])};">{txt}</div>')
        elif kind == "svg":
            layers.append(
                f'<svg id="l{i}" style="{base_style}" viewBox="0 0 100 100">'
                f'<rect x="5" y="5" width="90" height="90" rx="12" fill="#335cff"/>'
                f'<circle cx="50" cy="50" r="{rng.choice([0, 10, 40, 200])}" fill="#fb4ba3" opacity="0.8"/>'
                f'</svg>'
            )
        elif kind == "3d":
            layers.append(
                f'<div id="l{i}" data-3d="true" data-rot-x="{rng.randint(-180,180)}" data-rot-y="{rng.randint(-180,180)}" '
                f'data-pos-z="{rng.randint(-200,200)}" style="{base_style}background:#fa7319;"></div>'
            )
        elif kind == "vfx":
            fx_id = rng.choice(SAMPLE_EFFECTS)
            vfx_json = json.dumps([{"effect_id": fx_id, "enabled": True, "params": {"radius": rng.choice([0, 5, 25, -10]), "amount": rng.choice([0, 50, 100])}}])
            layers.append(f"<div id='l{i}' data-vfx='{vfx_json}' style='{base_style}background:#335cff;'></div>")
        elif kind == "keyframed":
            kfs = json.dumps([
                {"property": "opacity", "time": 0.0, "value": 0.0, "easing": "ease-in-out"},
                {"property": "opacity", "time": dur, "value": 1.0, "easing": "linear"},
                {"property": "x", "time": 0.0, "value": 0.0, "easing": "ease-out"},
                {"property": "x", "time": dur, "value": float(w), "easing": "hold"},
            ])
            layers.append(f"<div id='l{i}' data-keyframes='{kfs}' style='{base_style}background:#fb4ba3;'></div>")
        else:
            weird = rng.choice(["NaN", "Infinity", "-Infinity", "1e20", "-1e20", "0"])
            layers.append(f'<div id="l{i}" data-start="{weird}" data-duration="{weird}" style="{base_style}background:#335cff;transform:scale({weird});"></div>')

    html = work / "fuzz.html"
    html.write_text(
        f'<!doctype html><html><body style="margin:0;">'
        f'<div id="c" data-composition-id="fz{seed}" data-width="{w}" data-height="{h}" data-fps="{fps}" data-duration="{dur}" '
        f'style="position:relative;width:{w}px;height:{h}px;background:{bg};">'
        + "".join(layers) + "</div></body></html>"
    )
    fmt = rng.choice(["png", "png", "mp4", "gif", "exr", "jpeg", "webm", "lottie"])
    ext = "json" if fmt == "lottie" else ("jpg" if fmt == "jpeg" else fmt)
    out_file = work / f"out.{ext}"
    args = [ctx.hf_bin, "render", str(html), "--format", fmt, "-o", str(out_file)]
    if fmt in ("png", "jpeg", "exr"):
        args += ["--time", f"{rng.uniform(0.0, dur):.3f}"]
    elif fmt != "lottie":
        args += ["--fps", str(min(fps, 10)), "--end", f"{min(dur, 0.25):.3f}"]
    rc, out, err, to = run_cmd(args, cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=2048)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("fuzz_html_render", "fuzz", seed, False, p or "timeout", f"fmt={fmt} {w}x{h} rc={rc}", t0, err)
    return res("fuzz_html_render", "fuzz", seed, True, "ok", f"fmt={fmt} {w}x{h} rc={rc}", t0)


def sc_fuzz_mcp_rpc(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    rng = random.Random(seed)
    proj = work / "mp"
    proj.mkdir()
    (proj / "index.html").write_text(
        '<div data-composition-id="m" data-width="64" data-height="64" data-fps="10" data-duration="1">'
        '<div id="t1" style="position:absolute;left:4px;top:4px;color:#fff;font-size:12px;">Hi</div></div>'
    )
    lines: list[bytes] = [b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}']
    rid = 2
    for _ in range(rng.randint(5, 14)):
        kind = rng.choice(["ping", "tools_list", "lint", "timeline", "add", "patch", "undo", "redo", "bad_json", "bad_args", "res_read"])
        if kind == "ping":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "ping"}).encode())
        elif kind == "tools_list":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/list"}).encode())
        elif kind == "lint":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_lint", "arguments": {}}}).encode())
        elif kind == "timeline":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_timeline", "arguments": {}}}).encode())
        elif kind == "add":
            blk = rng.choice(["kinetic-title", "card-stage-3d", "particle-burst", "nonexistent_block"])
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_add_block", "arguments": {"block": blk, "text": rng.choice(WEIRD_STRINGS)}}}).encode())
        elif kind == "patch":
            op = rng.choice([
                {"op": "set_text", "element_id": "t1", "text": rng.choice(WEIRD_STRINGS)},
                {"op": "set_transform", "element_id": "t1", "x": rng.choice([-1000, 0, 20, 1e12]), "opacity": rng.choice([-1, 0.5, 2])},
                {"op": "delete_element", "element_id": "missing"},
            ])
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_patch_html", "arguments": {"ops": [op]}}}).encode())
        elif kind == "undo":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_undo", "arguments": {}}}).encode())
        elif kind == "redo":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_redo", "arguments": {}}}).encode())
        elif kind == "bad_json":
            lines.append(rng.choice([b"{bad", b"[]", b"null", b'{"jsonrpc":"2.0","id":99,"method":123}']))
        elif kind == "bad_args":
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": "hf_snapshot", "arguments": {"count": rng.choice([-5, 0, 9999])}}}).encode())
        else:
            uri = rng.choice(["hyperrattle://composition", "hyperrattle://html", "hyperrattle://nonexistent"])
            lines.append(json.dumps({"jsonrpc": "2.0", "id": rid, "method": "resources/read", "params": {"uri": uri}}).encode())
        rid += 1
    lines.append(json.dumps({"jsonrpc": "2.0", "id": 9999, "method": "ping"}).encode())
    rc, out, err, to = run_cmd(
        [ctx.hf_bin, "mcp", "--project", str(proj), "--read-root", str(proj), "--write-root", str(proj)],
        cwd=proj, tmpdir=tmp, timeout_s=ctx.timeout_s, stdin_bytes=b"\n".join(lines) + b"\n",
    )
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("fuzz_mcp_rpc", "fuzz", seed, False, p or "timeout", f"MCP fuzz crashed (rc={rc})", t0, err)
    if '"id":9999' not in out.decode("utf-8", "replace") and '"id": 9999' not in out.decode("utf-8", "replace"):
        return res("fuzz_mcp_rpc", "fuzz", seed, False, "mcp_lost_ping", f"MCP stopped before final ping (rc={rc})", t0, out + err)
    return res("fuzz_mcp_rpc", "fuzz", seed, True, "ok", f"handled {len(lines)} RPC frames cleanly", t0)




def make_exr_rle_0x80_bomb() -> bytes:
    """Craft an OpenEXR file with RLE compression (2) containing byte 0x80 (-128i8)."""
    out = bytearray()
    out += struct.pack("<II", 20000630, 2)
    ch = b"R\x00" + struct.pack("<iIii", 2, 0, 1, 1) + b"\x00"
    out += b"channels\x00chlist\x00" + struct.pack("<I", len(ch)) + ch
    out += b"compression\x00compression\x00" + struct.pack("<IB", 1, 2)  # RLE = 2
    dw = struct.pack("<iiii", 0, 0, 3, 0)  # 4x1
    out += b"dataWindow\x00box2i\x00" + struct.pack("<I", len(dw)) + dw
    out += b"displayWindow\x00box2i\x00" + struct.pack("<I", len(dw)) + dw
    out += b"lineOrder\x00lineOrder\x00" + struct.pack("<IB", 1, 0)
    out += b"pixelAspectRatio\x00float\x00" + struct.pack("<If", 4, 1.0)
    out += b"\x00"
    # Scanline offset table (1 scanline): offset points right after table
    scanline_off = len(out) + 8
    out += struct.pack("<Q", scanline_off)
    # Scanline chunk: y=0, packed_size=4, payload starting with 0x80 (-128i8)
    rle_payload = bytes([0x80, 0x00, 0x00, 0x00])
    out += struct.pack("<ii", 0, len(rle_payload)) + rle_payload
    return bytes(out)


def make_low_sr_wav(sr: int = 10, n_samples: int = 20) -> bytes:
    """Craft a valid 16-bit mono PCM WAV with sample_rate=10 Hz (triggers Biquad clamp panic)."""
    pcm = struct.pack(f"<{n_samples}h", *([1000] * n_samples))
    fmt_chunk = b"fmt " + struct.pack("<IHHIIHH", 16, 1, 1, sr, sr * 2, 2, 16)
    data_chunk = b"data" + struct.pack("<I", len(pcm)) + pcm
    riff = b"RIFF" + struct.pack("<I", 4 + len(fmt_chunk) + len(data_chunk)) + b"WAVE" + fmt_chunk + data_chunk
    return riff


def sc_vbr_h264_low_fps(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    html = work / "lowfps.html"
    html.write_text(
        '<div data-composition-id="lf" data-width="64" data-height="64" data-fps="12" data-duration="2.0" '
        'style="position:relative;width:64px;height:64px;background:#335cff;">'
        '<div style="position:absolute;left:10px;top:10px;width:20px;height:20px;background:#fa7319;"></div></div>'
    )
    out_mp4 = work / "lowfps.mp4"
    rc, out, err, to = run_cmd(
        [ctx.hf_bin, "render", str(html), "--fps", "12", "--bitrate", "500", "-o", str(out_mp4)],
        cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s,
    )
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("vbr_h264_low_fps", "codec", seed, False, p or "timeout", f"VBR H.264 12fps panicked (rc={rc})", t0, err)
    if rc != 0 or not out_mp4.exists():
        return res("vbr_h264_low_fps", "codec", seed, False, "render_failed", f"rc={rc}", t0, err)
    return res("vbr_h264_low_fps", "codec", seed, True, "ok", "VBR H.264 12fps 24f encoded cleanly", t0)


def sc_prores_1xN_panic(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    for label, w, h in [("1x16", 1, 16), ("16x1", 16, 1)]:
        ecp = work / f"pr_{label}.ecproj"
        # Build minimal schema:2 .ecproj directly so we test ProRes codec even after rattlefx-cli new clamps dims
        ecp.write_text(json.dumps({
            "schema": 2, "name": "p", "active_comp_id": 1,
            "comps": [{"id": 1, "name": "c", "width": w, "height": h, "fps": 10.0, "duration": 0.2, "bg": [0.2, 0.36, 1.0, 1.0], "layers": []}]
        }))
        rc, out, err, to = run_cmd(
            [ctx.rfx_bin, "render", str(ecp), "--format", "prores", "-o", str(work / f"pr_{label}.mov")],
            cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s,
        )
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p:
            return res("prores_1xN_panic", "codec", seed, False, p or "timeout", f"ProRes {label} panicked (rc={rc})", t0, err)
    return res("prores_1xN_panic", "codec", seed, True, "ok", "ProRes 1x16 & 16x1 safe", t0)


def sc_odd_width_hevc_vp9_shear(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # Left half pure white, right half pure black at odd width 65x64 -> if rows shear by 1px/row, row 50 shifts by 50px!
    html = work / "odd65.html"
    html.write_text(
        '<div data-composition-id="odd" data-width="65" data-height="64" data-fps="10" data-duration="0.2" style="position:relative;width:65px;height:64px;background:#000000;">'
        '<div style="position:absolute;left:0;top:0;width:32px;height:64px;background:#ffffff;"></div></div>'
    )
    for fmt, ext in [("webm", "webm"), ("hevc", "mp4")]:
        out_vid = work / f"odd65.{ext}"
        rc, out, err, to = run_cmd(
            [ctx.hf_bin, "render", str(html), "--format", fmt, "--fps", "10", "--end", "0.2", "-o", str(out_vid)],
            cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s,
        )
        p = has_panic(rc, err.decode("utf-8", "replace"))
        if to or p:
            return res("odd_width_hevc_vp9_shear", "codec", seed, False, p or "timeout", f"{fmt} odd65 panicked", t0, err)
        if rc == 0 and out_vid.exists():
            dec_png = work / f"odd65_{fmt}.png"
            ff = subprocess.run(["ffmpeg", "-y", "-v", "error", "-i", str(out_vid), "-vframes", "1", str(dec_png)], capture_output=True)
            if ff.returncode == 0 and dec_png.exists():
                # Check bottom-left (10, 56) is STILL white (>200) and bottom-right (50, 56) is STILL black (<55)
                bl = read_png_rgba_pixel(dec_png, 10, 56)
                br = read_png_rgba_pixel(dec_png, 50, 56)
                if ctx.capture_dir and fmt == "webm":
                    shutil.copyfile(dec_png, ctx.capture_dir / "odd_width_vp9_shear.png")
                if bl[0] < 180 or br[0] > 75:
                    return res("odd_width_hevc_vp9_shear", "codec", seed, False, "odd_width_row_shear", f"{fmt} 65x64 sheared rows! bottom-left={bl} bottom-right={br}", t0)
    return res("odd_width_hevc_vp9_shear", "codec", seed, True, "ok", "odd-width WebM & HEVC rows un-sheared", t0)


def sc_exr_rle_0x80_panic(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    (work / "rle80.exr").write_bytes(make_exr_rle_0x80_bomb())
    html = work / "rle.html"
    html.write_text('<div data-composition-id="e" data-width="32" data-height="32" data-fps="10" data-duration="0.2"><img src="rle80.exr" style="width:32px;height:32px;"/></div>')
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0", "--format", "png", "-o", str(work / "o.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=1536)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("exr_rle_0x80_panic", "bomb", seed, False, p or "timeout", f"EXR RLE 0x80 panicked (rc={rc})", t0, err)
    return res("exr_rle_0x80_panic", "bomb", seed, True, "ok", "EXR RLE 0x80 handled without panic", t0)


def sc_blur_inf_and_clamp_nan(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # Test huge blurriness (1e22), NaN expression clamp, and negative utility threshold via rattlefx-cli script / HTML VFX
    vfx_blur = json.dumps([{"effect_id": "ec.blur.gaussian", "enabled": True, "params": {"blurriness": 1e22}}])
    vfx_over = json.dumps([{"effect_id": "ec.utility.ccoverbrights", "enabled": True, "params": {"indicator": 2, "threshold": -5.0}}])
    html = work / "nan_blur.html"
    html.write_text(
        f'<div data-composition-id="nb" data-width="64" data-height="64" data-fps="10" data-duration="0.2" style="position:relative;width:64px;height:64px;background:#111;">'
        f"<div id='b1' data-vfx='{vfx_blur}' style='position:absolute;left:8px;top:8px;width:24px;height:24px;background:#335cff;'></div>"
        f"<div id='b2' data-vfx='{vfx_over}' style='position:absolute;left:32px;top:8px;width:24px;height:24px;background:#fa7319;'></div>"
        f'<div id="b3" data-expr-opacity="clamp(50, NaN, 100)" style="position:absolute;left:8px;top:36px;width:24px;height:24px;background:#fff;"></div>'
        f'</div>'
    )
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0", "--format", "png", "-o", str(work / "nb.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s, max_as_mb=2048)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("blur_inf_and_clamp_nan", "engine", seed, False, p or "timeout", f"blur 1e22 / clamp NaN / overbrights -5 panicked (rc={rc})", t0, err)
    return res("blur_inf_and_clamp_nan", "engine", seed, True, "ok", "huge blur + NaN clamp + neg threshold safe", t0)


def sc_script_include_and_extreme_transform(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    # 1. ExtendScript `#include "` 1-char quote slice panic
    ecp = work / "inc.ecproj"
    run_cmd([ctx.rfx_bin, "new", "--out", str(ecp)], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    rc, out, err, to = run_cmd([ctx.rfx_bin, "script", str(ecp), "--code", '#include "'], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("script_include_and_extreme_xform", "engine", seed, False, p or "timeout", 'ExtendScript `#include "` panicked!', t0, err)
    # 2. Extreme finite position +-3e9 and huge drop shadow distance
    html = work / "xform.html"
    html.write_text(
        '<div data-composition-id="xf" data-width="64" data-height="64" data-fps="10" data-duration="0.2" style="position:relative;width:64px;height:64px;background:#111;">'
        '<div id="a" style="position:absolute;left:3000000000px;top:-3000000000px;width:32px;height:32px;background:#335cff;filter:drop-shadow(-999999999999px 0px 4px #000);"></div>'
        '</div>'
    )
    rc2, out2, err2, to2 = run_cmd([ctx.hf_bin, "render", str(html), "--time", "0", "--format", "png", "-o", str(work / "xf.png")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p2 = has_panic(rc2, err2.decode("utf-8", "replace"))
    if to2 or p2:
        return res("script_include_and_extreme_xform", "engine", seed, False, p2 or "timeout", "extreme +-3e9 transform / shadow panicked", t0, err2)
    return res("script_include_and_extreme_xform", "engine", seed, True, "ok", 'ExtendScript `#include "` and extreme transforms safe', t0)


def sc_audio_low_sr_biquad(ctx: Context, work: Path, tmp: Path, seed: int) -> dict[str, Any]:
    t0 = time.perf_counter()
    (work / "low10hz.wav").write_bytes(make_low_sr_wav(10, 20))
    vfx_eq = json.dumps([{"effect_id": "ec.audio.bassandtreble", "enabled": True, "params": {"bass": 10.0, "treble": 10.0}}])
    html = work / "aud.html"
    html.write_text(
        f'<div data-composition-id="a" data-width="64" data-height="64" data-fps="10" data-duration="0.5" style="position:relative;width:64px;height:64px;background:#111;">'
        f"<audio src='low10hz.wav' data-start='0' data-duration='0.5' data-vfx='{vfx_eq}'></audio></div>"
    )
    rc, out, err, to = run_cmd([ctx.hf_bin, "render", str(html), "--fps", "10", "--end", "0.5", "-o", str(work / "aud.mp4")], cwd=work, tmpdir=tmp, timeout_s=ctx.timeout_s)
    p = has_panic(rc, err.decode("utf-8", "replace"))
    if to or p:
        return res("audio_low_sr_biquad", "audio", seed, False, p or "timeout", f"10Hz WAV + Bass&Treble panicked (rc={rc})", t0, err)
    return res("audio_low_sr_biquad", "audio", seed, True, "ok", "10Hz WAV + audio EQ safe", t0)


DETERMINISTIC_SCENARIOS: list[tuple[str, Callable[[Context, Path, Path, int], dict[str, Any]]]] = [
    ("cli_subcommands_json", sc_cli_subcommands_json),
    ("cli_init_force_symlink", sc_cli_init_force_symlink),
    ("cli_rattlefx_broken_pipe", sc_cli_rattlefx_broken_pipe),
    ("cli_rattlefx_extreme_new", sc_cli_rattlefx_extreme_new),
    ("cli_frame_stream_format", sc_cli_frame_stream_format),
    ("cli_patch_and_add", sc_cli_patch_and_add),
    ("cli_info_fontface_speed", sc_cli_info_fontface_speed),
    ("mcp_malformed_utf8", sc_mcp_malformed_utf8_and_resilience),
    ("mcp_huge_line_oom_guard", sc_mcp_huge_line_oom_guard),
    ("mcp_confined_security", sc_mcp_confined_security),
    ("http_server_chaos", sc_http_server_chaos),
    ("bomb_ttf_cmap12", sc_bomb_ttf_cmap12),
    ("bomb_lottie_zip_oob", sc_bomb_lottie_zip_oob),
    ("bomb_lottie_zip_deflate", sc_bomb_lottie_zip_deflate),
    ("bomb_lottie_gradient_p", sc_bomb_lottie_gradient_p),
    ("bomb_aep_recursion", sc_bomb_aep_recursion),
    ("bomb_dpx_and_exr", sc_bomb_dpx_and_exr),
    ("bomb_ecproj_and_fs_dims", sc_bomb_ecproj_v1_and_framestream_dims),
    ("merge_webm_alpha_bottom_bg", sc_merge_webm_alpha_bottom_bg),
    ("codec_edge_dims", sc_codec_edge_dims_and_zero_frames),
    ("data_uri_temp_leak", sc_data_uri_temp_leak),
    ("signal_sigint_mid_render", sc_signal_sigint_mid_render),
    ("vbr_h264_low_fps", sc_vbr_h264_low_fps),
    ("prores_1xN_panic", sc_prores_1xN_panic),
    ("odd_width_hevc_vp9_shear", sc_odd_width_hevc_vp9_shear),
    ("exr_rle_0x80_panic", sc_exr_rle_0x80_panic),
    ("blur_inf_and_clamp_nan", sc_blur_inf_and_clamp_nan),
    ("script_include_and_extreme_xform", sc_script_include_and_extreme_transform),
    ("audio_low_sr_biquad", sc_audio_low_sr_biquad),
]

FUZZ_SCENARIOS: list[tuple[str, Callable[[Context, Path, Path, int], dict[str, Any]]]] = [
    ("fuzz_html_render", sc_fuzz_html_render),
    ("fuzz_mcp_rpc", sc_fuzz_mcp_rpc),
]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--hyperframes", required=True)
    ap.add_argument("--rattlefx", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--shard", default="0/1")
    ap.add_argument("--workers", type=int, default=16)
    ap.add_argument("--repeat", type=int, default=1)
    ap.add_argument("--fuzz-mult", type=int, default=10)
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout-ms", type=int, default=20000)
    ap.add_argument("--filter", default="")
    ap.add_argument("--capture-frames", default="")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    shard_idx, shard_total = (int(x) for x in args.shard.split("/"))
    cap_dir = Path(args.capture_frames) if args.capture_frames else None
    if cap_dir:
        cap_dir.mkdir(parents=True, exist_ok=True)
    ctx = Context(args.hyperframes, args.rattlefx, Path(args.repo), cap_dir, args.timeout_ms / 1000.0)

    # Build full deterministic task schedule, then slice by shard
    tasks: list[tuple[str, Callable[[Context, Path, Path, int], dict[str, Any]], int]] = []
    filt = re.compile(args.filter) if args.filter else None
    seq = 0
    for r in range(args.repeat):
        for name, fn in DETERMINISTIC_SCENARIOS:
            if filt and not filt.search(name):
                continue
            tasks.append((name, fn, args.seed + seq * 7919))
            seq += 1
    for f in range(args.repeat * args.fuzz_mult):
        for name, fn in FUZZ_SCENARIOS:
            if filt and not filt.search(name):
                continue
            tasks.append((name, fn, args.seed + 1000003 + seq * 7919))
            seq += 1

    my_tasks = [t for i, t in enumerate(tasks) if i % shard_total == shard_idx]
    work_root = Path(tempfile.mkdtemp(prefix=f"hr-uber-s{shard_idx}-"))
    t_start = time.perf_counter()

    def run_one(idx: int, name: str, fn: Callable[[Context, Path, Path, int], dict[str, Any]], seed: int) -> dict[str, Any]:
        run_dir = work_root / f"r{idx}"
        work = run_dir / "w"
        tmp = run_dir / "t"
        work.mkdir(parents=True, exist_ok=True)
        tmp.mkdir(parents=True, exist_ok=True)
        try:
            return fn(ctx, work, tmp, seed)
        except Exception as e:
            return {
                "scenario": name, "category": "harness_exc", "seed": seed,
                "status": "fail", "code": "harness_exception", "detail": repr(e),
                "duration_ms": 0.0, "stderr_tail": "", "leak_count": 0,
            }
        finally:
            shutil.rmtree(run_dir, ignore_errors=True)

    results: list[dict[str, Any]] = []
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
            futs = [pool.submit(run_one, i, n, fn, s) for i, (n, fn, s) in enumerate(my_tasks)]
            for f in concurrent.futures.as_completed(futs):
                results.append(f.result())
    finally:
        shutil.rmtree(work_root, ignore_errors=True)

    wall_s = time.perf_counter() - t_start
    passed = sum(1 for r in results if r["status"] == "pass")
    failed = len(results) - passed
    buckets: dict[tuple[str, str], dict[str, Any]] = {}
    for r in results:
        if r["status"] == "fail":
            k = (r["category"], r["code"])
            b = buckets.setdefault(k, {"category": r["category"], "code": r["code"], "count": 0, "scenarios": set(), "sample_seed": r["seed"], "sample_detail": r["detail"], "sample_stderr": r["stderr_tail"][-800:]})
            b["count"] += 1
            b["scenarios"].add(r["scenario"])
    bucket_list = [
        {**v, "scenarios": sorted(v["scenarios"])}
        for v in sorted(buckets.values(), key=lambda x: -x["count"])
    ]
    report = {
        "host": socket.gethostname(),
        "shard": args.shard,
        "workers": args.workers,
        "repeat": args.repeat,
        "fuzz_mult": args.fuzz_mult,
        "seed": args.seed,
        "total": len(results),
        "passed": passed,
        "failed": failed,
        "wall_s": round(wall_s, 2),
        "runs_per_sec": round(len(results) / max(wall_s, 0.001), 2),
        "buckets": bucket_list,
        "results": results,
    }
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(json.dumps(report, indent=2))
    print(f"[{report['host']} shard {args.shard}] {passed}/{len(results)} passed ({failed} failed) in {wall_s:.2f}s ({report['runs_per_sec']} runs/s)")
    for b in bucket_list:
        print(f"  FAIL {b['count']:4d}x [{b['category']}/{b['code']}] {b['scenarios']} seed={b['sample_seed']}: {b['sample_detail'][:140]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
