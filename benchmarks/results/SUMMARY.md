# HyperFrames (upstream) vs HyperRattle

**HyperRattle is not measured yet.** The upstream baseline is below; there are no speedups.

## Unsupported, failed, missing

- no results file, nothing measured: hyperrattle

## Hardware and versions

|  | upstream run | HyperRattle run |
| --- | --- | --- |
| CPU | AMD EPYC-Genoa Processor | n/a |
| cores | 16 | n/a |
| RAM | 30.6 GiB | n/a |
| OS | Linux 6.8.0-155-generic x64 | n/a |
| load avg (1 min) | 0.01 | n/a |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25) | n/a |
| Node | v22.24.0 | n/a |
| ffmpeg | ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2023 the FFmpeg developers | n/a |
| tool | hyperframes 0.10.68 | n/a |
| commit | 10def708f10b225f43243c1076ce219ebb77c9b6 | n/a |
| browser / binary | Google Chrome for Testing 158.0.8127.107 (/root/.cache/hyperframes/chrome/chrome-headless-shell/linux-158.0.8127.107/chrome-headless-shell-linux64/chrome-headless-shell) | n/a |
| generated | 2026-12-24T10:04:37.749Z | n/a |

## Startup

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| version | 89.5 ms [63.3 ms..96.8 ms] (n=5) | n/a | n/a | 58 MiB / n/a | n/a / n/a | hyperrattle not measured |

## Compositions

Times are medians with `[min..max]` ranges. Speedup = upstream / HyperRattle; below 1.0x means HyperRattle is slower.

### 01-title-card (1920x1080, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 260.4 ms [227.8 ms..270 ms] (n=5) | n/a | n/a | 94 MiB / n/a | n/a / n/a | hyperrattle not measured |
| check | 2.91 s [2.82 s..3.00 s] (n=5) | n/a | n/a | 209 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream cold vs HR full | 2.15 s [2.02 s..2.19 s] (n=5) | n/a | n/a | 235 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream warm vs HR full | 1.36 s [1.32 s..1.42 s] (n=5) | n/a | n/a | 57 MiB / n/a | n/a / n/a | hyperrattle not measured |
| render (wall) | 7.00 s [6.50 s..7.20 s] (n=5) | n/a | n/a | 584 MiB / n/a | 1281 MiB / n/a | hyperrattle not measured |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 12.85 | n/a |
| realtime factor | 0.43 | n/a |
| file size | 0.55 MB | n/a |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) | n/a |

### 02-lower-third (1920x1080, 30 fps, 4 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 276.5 ms [245.8 ms..312.2 ms] (n=5) | n/a | n/a | 98 MiB / n/a | n/a / n/a | hyperrattle not measured |
| check | 2.77 s [2.67 s..2.88 s] (n=5) | n/a | n/a | 213 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream cold vs HR full | 2.02 s [1.99 s..2.04 s] (n=5) | n/a | n/a | 226 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream warm vs HR full | 1.26 s [1.26 s..1.30 s] (n=5) | n/a | n/a | 57 MiB / n/a | n/a / n/a | hyperrattle not measured |
| render (wall) | 7.08 s [6.91 s..7.34 s] (n=5) | n/a | n/a | 584 MiB / n/a | 1470 MiB / n/a | hyperrattle not measured |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 16.96 | n/a |
| realtime factor | 0.56 | n/a |
| file size | 0.53 MB | n/a |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 120 frames (4.00 s) | n/a |

### 03-social-vertical (1080x1920, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 270 ms [260.3 ms..288.4 ms] (n=5) | n/a | n/a | 97 MiB / n/a | n/a / n/a | hyperrattle not measured |
| check | 2.59 s [2.51 s..2.62 s] (n=5) | n/a | n/a | 212 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream cold vs HR full | 2.09 s [2.07 s..2.12 s] (n=5) | n/a | n/a | 230 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream warm vs HR full | 1.31 s [1.30 s..1.33 s] (n=5) | n/a | n/a | 57 MiB / n/a | n/a / n/a | hyperrattle not measured |
| render (wall) | 6.62 s [6.30 s..6.74 s] (n=5) | n/a | n/a | 587 MiB / n/a | 1222 MiB / n/a | hyperrattle not measured |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 13.59 | n/a |
| realtime factor | 0.45 | n/a |
| file size | 0.48 MB | n/a |
| ffprobe stream | 1080x1920 h264 yuv420p, 30 fps, 90 frames (3.00 s) | n/a |

### 04-motion-shapes (1920x1080, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 243.7 ms [240.7 ms..266.1 ms] (n=5) | n/a | n/a | 95 MiB / n/a | n/a / n/a | hyperrattle not measured |
| check | 2.31 s [2.24 s..2.39 s] (n=5) | n/a | n/a | 179 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream cold vs HR full | 1.91 s [1.85 s..1.97 s] (n=5) | n/a | n/a | 207 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream warm vs HR full | 1.10 s [1.09 s..1.13 s] (n=5) | n/a | n/a | 57 MiB / n/a | n/a / n/a | hyperrattle not measured |
| render (wall) | 6.31 s [6.15 s..6.61 s] (n=5) | n/a | n/a | 592 MiB / n/a | 1285 MiB / n/a | hyperrattle not measured |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 14.26 | n/a |
| realtime factor | 0.47 | n/a |
| file size | 0.82 MB | n/a |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) | n/a |

### 05-heavy-timeline (1920x1080, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 378.7 ms [358.4 ms..387.4 ms] (n=5) | n/a | n/a | 122 MiB / n/a | n/a / n/a | hyperrattle not measured |
| check | 3.59 s [3.42 s..3.68 s] (n=5) | n/a | n/a | 234 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream cold vs HR full | 2.40 s [2.28 s..2.49 s] (n=5) | n/a | n/a | 251 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream warm vs HR full | 1.49 s [1.44 s..1.53 s] (n=5) | n/a | n/a | 57 MiB / n/a | n/a / n/a | hyperrattle not measured |
| render (wall) | 8.08 s [7.92 s..8.19 s] (n=5) | n/a | n/a | 585 MiB / n/a | 1428 MiB / n/a | hyperrattle not measured |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 11.14 | n/a |
| realtime factor | 0.37 | n/a |
| file size | 1.78 MB | n/a |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) | n/a |

### 06-uhd-4k (3840x2160, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 267.8 ms [252.6 ms..301.4 ms] (n=5) | n/a | n/a | 98 MiB / n/a | n/a / n/a | hyperrattle not measured |
| check | 3.26 s [3.08 s..3.62 s] (n=5) | n/a | n/a | 231 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream cold vs HR full | 2.60 s [2.52 s..2.72 s] (n=5) | n/a | n/a | 261 MiB / n/a | n/a / n/a | hyperrattle not measured |
| snapshot: upstream warm vs HR full | 1.76 s [1.69 s..1.78 s] (n=5) | n/a | n/a | 57 MiB / n/a | n/a / n/a | hyperrattle not measured |
| render (wall) | 13.98 s [13.75 s..14.51 s] (n=5) | n/a | n/a | 1828 MiB / n/a | 3088 MiB / n/a | hyperrattle not measured |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 6.44 | n/a |
| realtime factor | 0.21 | n/a |
| file size | 3.40 MB | n/a |
| ffprobe stream | 3840x2160 h264 yuv420p, 30 fps, 90 frames (3.00 s) | n/a |

## Visual comparison

See contact-sheet.png (upstream, HyperRattle, absolute difference x8).

| composition | time | PSNR | SSIM | note |
| --- | --- | --- | --- | --- |
| 01-title-card | 0.50 s | n/a | n/a | hyperrattle not available: no results file |
| 01-title-card | 1.50 s | n/a | n/a | hyperrattle not available: no results file |
| 01-title-card | 2.50 s | n/a | n/a | hyperrattle not available: no results file |
| 02-lower-third | 0.75 s | n/a | n/a | hyperrattle not available: no results file |
| 02-lower-third | 2.00 s | n/a | n/a | hyperrattle not available: no results file |
| 02-lower-third | 3.25 s | n/a | n/a | hyperrattle not available: no results file |
| 03-social-vertical | 0.50 s | n/a | n/a | hyperrattle not available: no results file |
| 03-social-vertical | 1.50 s | n/a | n/a | hyperrattle not available: no results file |
| 03-social-vertical | 2.50 s | n/a | n/a | hyperrattle not available: no results file |
| 04-motion-shapes | 0.50 s | n/a | n/a | hyperrattle not available: no results file |
| 04-motion-shapes | 1.50 s | n/a | n/a | hyperrattle not available: no results file |
| 04-motion-shapes | 2.50 s | n/a | n/a | hyperrattle not available: no results file |
| 05-heavy-timeline | 0.50 s | n/a | n/a | hyperrattle not available: no results file |
| 05-heavy-timeline | 1.50 s | n/a | n/a | hyperrattle not available: no results file |
| 05-heavy-timeline | 2.50 s | n/a | n/a | hyperrattle not available: no results file |
| 06-uhd-4k | 0.50 s | n/a | n/a | hyperrattle not available: no results file |
| 06-uhd-4k | 1.50 s | n/a | n/a | hyperrattle not available: no results file |
| 06-uhd-4k | 2.50 s | n/a | n/a | hyperrattle not available: no results file |

## HyperRattle only (no upstream counterpart, no speedup)

Not measured.

## Methodology

- Each time is the median wall time with `[min..max]` range over n runs of the command (process spawn to exit); n is shown per cell. Any discarded warm-up runs are listed in the run settings below.
- When invoked with `--run --trials N`, trials alternate engine order (`T1: upstream -> hyperrattle`, `T2: hyperrattle -> upstream`, ...) to cancel drift and order bias, then aggregate samples across all N trials.
- upstream cold: snapshot with no background server to reuse, so browser startup is included. upstream warm: snapshot served by the already running background server. Both are compared against the same HyperRattle full-resolution snapshot.
- Both engines are run with identical flags and environment; a speedup is refused when the recorded flags differ. The one exception is upstream's render --no-wait, which does no work: it fails instead of waiting for another render of the same user.
- Every upstream snapshot also writes a contact-sheet.jpg next to the PNG; that is included in its time.
- half, quarter and RAM-cache-hit snapshots do different work from any upstream command and get no speedup.
- max RSS: GNU time's maximum resident set size, the largest single process in the tree (not a sum). A warm server that is not a child of the timed command is not included.
- tree PSS: peak of the summed proportional set size of the timed process and its descendants, polled every 100 ms in a separate run; short spikes can be missed.
- effective fps = frames / median render wall seconds. Every render output is validated with ffprobe (codec, pix_fmt, dimensions, fps, frame count, duration) and decoded frame PSNR.
- PSNR and SSIM are computed by ffmpeg on RGB at native resolution (alpha composited over black). Different dimensions are an error, never rescaled. The contact sheet scales for display only and amplifies differences 8x.
- upstream run settings: `{"trials":5,"runs":5,"renderRuns":5,"warmupRuns":{"version":1,"lint":1,"check":1,"snapshotCold":1,"snapshotWarm":"1 priming run","render":0},"env":{"HYPERFRAMES_NO_TELEMETRY":"1","DO_NOT_TRACK":"1","HYPERFRAMES_NO_UPDATE_CHECK":"1","HYPERFRAMES_NO_AUTO_INSTALL":"1","HYPERFRAMES_SKIP_SKILLS":"1"},"cold":"HYPERFRAMES_NO_WARM_CHECK=1: new CLI process and new browser every run","lint":"lint --json","check":"check --no-cache --json","snapshot":"snapshot --at <first reference time> --no-end; upstream also writes contact-sheet.jpg, which is part of its time","render":"render --output <mp4> --no-wait; upstream defaults (quality looks, workers auto, composition fps, browser GPU auto). --no-wait is upstream only and does no work: it fails instead of waiting for another render of this user","snapshotWarm":"upstream warm server (private XDG_RUNTIME_DIR, CI unset, piped stdio). Before each timed run: wait until the server has a renderer and its process tree is CPU idle. Proof per run: that server PID exited (it served or declined) and the client used under half the cold run's peak RSS and CPU time (so it was not declined).","treePeakPssKb":"separate untimed render, process tree PSS polled every 100 ms"}`
- HyperRattle run settings: `{}`
