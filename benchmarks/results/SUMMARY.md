# HyperFrames (upstream) vs HyperRattle

**Alternating multi-trial run:** 5 trials (T1: upstream -> hyperrattle; T2: hyperrattle -> upstream; T3: upstream -> hyperrattle; T4: hyperrattle -> upstream; T5: upstream -> hyperrattle).

## Unsupported, failed, missing

None.

## Hardware and versions

|  | upstream run | HyperRattle run |
| --- | --- | --- |
| CPU | AMD EPYC-Genoa Processor | AMD EPYC-Genoa Processor |
| cores | 16 | 16 |
| RAM | 30.6 GiB | 30.6 GiB |
| OS | Linux 6.8.0-155-generic x64 | Linux 6.8.0-155-generic x64 |
| load avg (1 min) | 2.51 | 3.66 |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25) | rustc 1.100.1 (20ddd0171 2026-11-25) |
| Node | v22.24.0 | v22.24.0 |
| ffmpeg | ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2023 the FFmpeg developers | ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2023 the FFmpeg developers |
| tool | hyperframes 0.10.68 | hyperframes (HyperRattle) hyperframes 0.1.0 |
| commit | 10def708f10b225f43243c1076ce219ebb77c9b6 | 4ccfc456cb8ae0d795ba6ea83a584fc583ba6714 |
| browser / binary | Google Chrome for Testing 158.0.8127.107 (/root/.cache/hyperframes/chrome/chrome-headless-shell/linux-158.0.8127.107/chrome-headless-shell-linux64/chrome-headless-shell) | target/release/hyperframes |
| generated | 2026-12-24T11:51:40.401Z | 2026-12-24T11:51:40.404Z |

## Startup

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| version | 89 ms [64.4 ms..96.7 ms] (n=5) | 11.2 ms [6.5 ms..12.1 ms] (n=5) | 7.9x | 58 MiB / 5 MiB | n/a / n/a |  |

## Compositions

Times are medians with `[min..max]` ranges. Speedup = upstream / HyperRattle; below 1.0x means HyperRattle is slower.

### 01-title-card (1920x1080, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 260.6 ms [258.6 ms..275.8 ms] (n=5) | 94.7 ms [74 ms..106.8 ms] (n=5) | 2.8x | 94 MiB / 46 MiB | n/a / n/a |  |
| check | 2.86 s [2.78 s..2.99 s] (n=5) | 93.3 ms [65 ms..98.1 ms] (n=5) | 30.6x | 208 MiB / 46 MiB | n/a / n/a |  |
| snapshot: upstream cold vs HR full | 2.09 s [2.06 s..2.20 s] (n=5) | 255.6 ms [222.9 ms..281.6 ms] (n=5) | 8.2x | 236 MiB / 118 MiB | n/a / n/a |  |
| snapshot: upstream warm vs HR full | 1.37 s [1.32 s..1.43 s] (n=5) | 255.6 ms [222.9 ms..281.6 ms] (n=5) | 5.4x | 57 MiB / 118 MiB | n/a / n/a |  |
| render (wall) | 7.14 s [6.76 s..7.36 s] (n=5) | 794.7 ms [768 ms..838.6 ms] (n=5) | 9.0x | 584 MiB / 1097 MiB | 1205 MiB / 1020 MiB |  |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 12.61 | 113.25 |
| realtime factor | 0.42 | 3.77 |
| file size | 0.55 MB | 4.48 MB |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) |

### 02-lower-third (1920x1080, 30 fps, 4 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 267 ms [248.9 ms..286.6 ms] (n=5) | 98.2 ms [69.1 ms..100.1 ms] (n=5) | 2.7x | 98 MiB / 46 MiB | n/a / n/a |  |
| check | 2.77 s [2.66 s..2.87 s] (n=5) | 100.8 ms [79.9 ms..101.9 ms] (n=5) | 27.5x | 223 MiB / 46 MiB | n/a / n/a |  |
| snapshot: upstream cold vs HR full | 2.06 s [2.03 s..2.17 s] (n=5) | 277.9 ms [252.4 ms..280.8 ms] (n=5) | 7.4x | 227 MiB / 119 MiB | n/a / n/a |  |
| snapshot: upstream warm vs HR full | 1.28 s [1.23 s..1.32 s] (n=5) | 277.9 ms [252.4 ms..280.8 ms] (n=5) | 4.6x | 57 MiB / 119 MiB | n/a / n/a |  |
| render (wall) | 7.16 s [7.01 s..7.31 s] (n=5) | 864.4 ms [845 ms..893.2 ms] (n=5) | 8.3x | 584 MiB / 832 MiB | 1472 MiB / 800 MiB |  |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 16.76 | 138.83 |
| realtime factor | 0.56 | 4.63 |
| file size | 0.53 MB | 4.79 MB |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 120 frames (4.00 s) | 1920x1080 h264 yuv420p, 30 fps, 120 frames (4.00 s) |

### 03-social-vertical (1080x1920, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 262.8 ms [230.8 ms..284.6 ms] (n=5) | 94.7 ms [69.6 ms..101.3 ms] (n=5) | 2.8x | 97 MiB / 46 MiB | n/a / n/a |  |
| check | 2.64 s [2.52 s..2.73 s] (n=5) | 83.6 ms [68.4 ms..100.1 ms] (n=5) | 31.6x | 212 MiB / 46 MiB | n/a / n/a |  |
| snapshot: upstream cold vs HR full | 2.09 s [2.00 s..2.12 s] (n=5) | 229.4 ms [193.3 ms..240.1 ms] (n=5) | 9.1x | 230 MiB / 103 MiB | n/a / n/a |  |
| snapshot: upstream warm vs HR full | 1.33 s [1.33 s..1.37 s] (n=5) | 229.4 ms [193.3 ms..240.1 ms] (n=5) | 5.8x | 57 MiB / 103 MiB | n/a / n/a |  |
| render (wall) | 6.56 s [6.15 s..6.92 s] (n=5) | 655.6 ms [637.7 ms..704.4 ms] (n=5) | 10.0x | 587 MiB / 767 MiB | 1272 MiB / 735 MiB |  |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 13.72 | 137.28 |
| realtime factor | 0.46 | 4.58 |
| file size | 0.48 MB | 4.27 MB |
| ffprobe stream | 1080x1920 h264 yuv420p, 30 fps, 90 frames (3.00 s) | 1080x1920 h264 yuv420p, 30 fps, 90 frames (3.00 s) |

### 04-motion-shapes (1920x1080, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 266.2 ms [251.5 ms..277.5 ms] (n=5) | 73.9 ms [66.6 ms..95.2 ms] (n=5) | 3.6x | 95 MiB / 45 MiB | n/a / n/a |  |
| check | 2.30 s [2.23 s..2.38 s] (n=5) | 97 ms [67.2 ms..100 ms] (n=5) | 23.7x | 178 MiB / 45 MiB | n/a / n/a |  |
| snapshot: upstream cold vs HR full | 1.85 s [1.83 s..1.89 s] (n=5) | 251.2 ms [214.2 ms..260.2 ms] (n=5) | 7.4x | 208 MiB / 92 MiB | n/a / n/a |  |
| snapshot: upstream warm vs HR full | 1.10 s [1.07 s..1.10 s] (n=5) | 251.2 ms [214.2 ms..260.2 ms] (n=5) | 4.4x | 57 MiB / 92 MiB | n/a / n/a |  |
| render (wall) | 6.42 s [6.27 s..6.69 s] (n=5) | 986.5 ms [976.6 ms..1.09 s] (n=5) | 6.5x | 592 MiB / 1247 MiB | 1282 MiB / 964 MiB |  |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 14.02 | 91.23 |
| realtime factor | 0.47 | 3.04 |
| file size | 0.82 MB | 4.92 MB |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) |

### 05-heavy-timeline (1920x1080, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 373.2 ms [366.2 ms..400 ms] (n=5) | 94 ms [86.9 ms..131.8 ms] (n=5) | 4.0x | 122 MiB / 51 MiB | n/a / n/a |  |
| check | 3.68 s [3.53 s..3.75 s] (n=5) | 120.9 ms [93.3 ms..125.6 ms] (n=5) | 30.4x | 231 MiB / 52 MiB | n/a / n/a |  |
| snapshot: upstream cold vs HR full | 2.51 s [2.35 s..2.53 s] (n=5) | 410.3 ms [402 ms..424.7 ms] (n=5) | 6.1x | 253 MiB / 126 MiB | n/a / n/a |  |
| snapshot: upstream warm vs HR full | 1.59 s [1.52 s..1.65 s] (n=5) | 410.3 ms [402 ms..424.7 ms] (n=5) | 3.9x | 57 MiB / 126 MiB | n/a / n/a |  |
| render (wall) | 8.10 s [7.24 s..8.25 s] (n=5) | 963 ms [945.2 ms..999 ms] (n=5) | 8.4x | 585 MiB / 747 MiB | 1394 MiB / 715 MiB |  |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 11.11 | 93.45 |
| realtime factor | 0.37 | 3.12 |
| file size | 1.78 MB | 10.49 MB |
| ffprobe stream | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) | 1920x1080 h264 yuv420p, 30 fps, 90 frames (3.00 s) |

### 06-uhd-4k (3840x2160, 30 fps, 3 s)

| metric | upstream (median [min..max]) | HyperRattle (median [min..max]) | speedup | max RSS up / HR | tree PSS up / HR | why no speedup |
| --- | --- | --- | --- | --- | --- | --- |
| lint | 276 ms [269.1 ms..292.4 ms] (n=5) | 85.8 ms [67.9 ms..103.7 ms] (n=5) | 3.2x | 98 MiB / 46 MiB | n/a / n/a |  |
| check | 3.23 s [3.20 s..3.27 s] (n=5) | 78.3 ms [72.2 ms..102.7 ms] (n=5) | 41.2x | 262 MiB / 46 MiB | n/a / n/a |  |
| snapshot: upstream cold vs HR full | 2.60 s [2.52 s..2.63 s] (n=5) | 602.9 ms [577.6 ms..624.8 ms] (n=5) | 4.3x | 263 MiB / 333 MiB | n/a / n/a |  |
| snapshot: upstream warm vs HR full | 1.76 s [1.66 s..1.77 s] (n=5) | 602.9 ms [577.6 ms..624.8 ms] (n=5) | 2.9x | 57 MiB / 333 MiB | n/a / n/a |  |
| render (wall) | 13.96 s [13.82 s..14.46 s] (n=5) | 2.98 s [2.56 s..3.09 s] (n=5) | 4.7x | 1828 MiB / 2663 MiB | 3131 MiB / 2661 MiB |  |

| render output | upstream | HyperRattle |
| --- | --- | --- |
| effective fps | 6.45 | 30.18 |
| realtime factor | 0.21 | 1.01 |
| file size | 3.40 MB | 17.58 MB |
| ffprobe stream | 3840x2160 h264 yuv420p, 30 fps, 90 frames (3.00 s) | 3840x2160 h264 yuv420p, 30 fps, 90 frames (3.00 s) |

## Visual comparison

See contact-sheet.png (upstream, HyperRattle, absolute difference x8).

| composition | time | PSNR | SSIM | note |
| --- | --- | --- | --- | --- |
| 01-title-card | 0.50 s | 25.69 dB | 0.9760 |  |
| 01-title-card | 1.50 s | 24.26 dB | 0.9714 |  |
| 01-title-card | 2.50 s | 24.27 dB | 0.9726 |  |
| 02-lower-third | 0.75 s | 34.27 dB | 0.9944 |  |
| 02-lower-third | 2.00 s | 33.62 dB | 0.9943 |  |
| 02-lower-third | 3.25 s | 31.23 dB | 0.9920 |  |
| 03-social-vertical | 0.50 s | 24.50 dB | 0.9835 |  |
| 03-social-vertical | 1.50 s | 24.18 dB | 0.9840 |  |
| 03-social-vertical | 2.50 s | 23.36 dB | 0.9805 |  |
| 04-motion-shapes | 0.50 s | 16.57 dB | 0.9624 |  |
| 04-motion-shapes | 1.50 s | 12.43 dB | 0.9117 |  |
| 04-motion-shapes | 2.50 s | 42.97 dB | 0.9953 |  |
| 05-heavy-timeline | 0.50 s | 19.37 dB | 0.9149 |  |
| 05-heavy-timeline | 1.50 s | 20.78 dB | 0.9401 |  |
| 05-heavy-timeline | 2.50 s | 21.52 dB | 0.9498 |  |
| 06-uhd-4k | 0.50 s | 23.53 dB | 0.9787 |  |
| 06-uhd-4k | 1.50 s | 23.03 dB | 0.9778 |  |
| 06-uhd-4k | 2.50 s | 23.02 dB | 0.9775 |  |

## HyperRattle only (no upstream counterpart, no speedup)

| project | snapshot half | snapshot quarter | snapshot ramCacheHit | snapshot full |
| --- | --- | --- | --- | --- |
| 01-title-card | 153.7 ms [122.1 ms..169 ms] (n=5) | 127.4 ms [110.8 ms..128.7 ms] (n=5) | 5 ms [3.9 ms..7.9 ms] (n=5) | 255.6 ms [222.9 ms..281.6 ms] (n=5) |
| 02-lower-third | 161.8 ms [147.8 ms..185.4 ms] (n=5) | 113.2 ms [107 ms..134.6 ms] (n=5) | 7 ms [5.5 ms..7.8 ms] (n=5) | 277.9 ms [252.4 ms..280.8 ms] (n=5) |
| 03-social-vertical | 148.2 ms [141.3 ms..149.3 ms] (n=5) | 111.4 ms [103.9 ms..124.9 ms] (n=5) | 4.4 ms [4.1 ms..5.1 ms] (n=5) | 229.4 ms [193.3 ms..240.1 ms] (n=5) |
| 04-motion-shapes | 172.8 ms [147.1 ms..183.5 ms] (n=5) | 117.8 ms [110.2 ms..153.1 ms] (n=5) | 9.2 ms [8.9 ms..11.4 ms] (n=5) | 251.2 ms [214.2 ms..260.2 ms] (n=5) |
| 05-heavy-timeline | 317.5 ms [301.7 ms..359.8 ms] (n=5) | 283.8 ms [278 ms..309.5 ms] (n=5) | 7.7 ms [7.5 ms..22.9 ms] (n=5) | 410.3 ms [402 ms..424.7 ms] (n=5) |
| 06-uhd-4k | 322.1 ms [270.1 ms..350.3 ms] (n=5) | 186.2 ms [136.8 ms..208.8 ms] (n=5) | 93 ms [87.8 ms..94.4 ms] (n=5) | 602.9 ms [577.6 ms..624.8 ms] (n=5) |

### RattleFX showcases

| showcase | size / fps / s | via | snapshot half | snapshot quarter | snapshot ramCacheHit | snapshot full | render |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 3D Particle Burst (Particle World + Light Burst + Glow) | 1920x1080 / 30 / 6 | rattlefx-cli | 348.3 ms [328 ms..368.9 ms] (n=5) | 210.8 ms [178.8 ms..235.8 ms] (n=5) | 3.3 ms [3.1 ms..3.4 ms] (n=5) | 617.2 ms [585.6 ms..639.9 ms] (n=5) | 74.83 s [73.92 s..75.17 s] (n=5) |
| 3D Intersecting Cards + ray-traced soft shadows | 1920x1080 / 30 / 6 | rattlefx-cli | 211.1 ms [173.5 ms..220.2 ms] (n=5) | 163.9 ms [139.7 ms..167.9 ms] (n=5) | 7 ms [6.5 ms..7.3 ms] (n=5) | 336.2 ms [313.3 ms..348.6 ms] (n=5) | 32.20 s [31.90 s..32.42 s] (n=5) |

## Methodology

- Each time is the median wall time with `[min..max]` range over n runs of the command (process spawn to exit); n is shown per cell. Any discarded warm-up runs are listed in the run settings below.
- When invoked with `--run --trials N`, trials alternate engine order (`T1: upstream -> hyperrattle`, `T2: hyperrattle -> upstream`, ...) to cancel drift and order bias, then aggregate samples across all N trials.
- upstream cold: snapshot with no background server to reuse, so browser startup is included. upstream warm: snapshot served by the already running background server. Both are compared against the same HyperRattle full-resolution snapshot.
- Both engines are run with identical flags and environment; a speedup is refused when the recorded flags differ. The one exception is upstream's render --no-wait, which does no work: it fails instead of waiting for another render of the same user.
- Every upstream snapshot also writes a contact-sheet.jpg next to the PNG; that is included in its time.
- half, quarter and RAM-cache-hit snapshots do different work from any upstream command and get no speedup.
- RAM cache hit measures: MCP stdio JSON-RPC round trip of command_run render.preview: project hash, cache lookup, copy of the full-resolution float frame. No PNG encode, no pixel transfer, no process start.
- max RSS: GNU time's maximum resident set size, the largest single process in the tree (not a sum). A warm server that is not a child of the timed command is not included.
- tree PSS: peak of the summed proportional set size of the timed process and its descendants, polled every 100 ms in a separate run; short spikes can be missed.
- effective fps = frames / median render wall seconds. Every render output is validated with ffprobe (codec, pix_fmt, dimensions, fps, frame count, duration) and decoded frame PSNR.
- PSNR and SSIM are computed by ffmpeg on RGB at native resolution (alpha composited over black). Different dimensions are an error, never rescaled. The contact sheet scales for display only and amplifies differences 8x.
- upstream run settings: `{"trials":5,"runs":5,"renderRuns":5,"warmupRuns":{"version":1,"lint":1,"check":1,"snapshotCold":1,"snapshotWarm":"1 priming run","render":0},"env":{"HYPERFRAMES_NO_TELEMETRY":"1","DO_NOT_TRACK":"1","HYPERFRAMES_NO_UPDATE_CHECK":"1","HYPERFRAMES_NO_AUTO_INSTALL":"1","HYPERFRAMES_SKIP_SKILLS":"1"},"cold":"HYPERFRAMES_NO_WARM_CHECK=1: new CLI process and new browser every run","lint":"lint --json","check":"check --no-cache --json","snapshot":"snapshot --at <first reference time> --no-end; upstream also writes contact-sheet.jpg, which is part of its time","render":"render --output <mp4> --no-wait; upstream defaults (quality looks, workers auto, composition fps, browser GPU auto). --no-wait is upstream only and does no work: it fails instead of waiting for another render of this user","snapshotWarm":"upstream warm server (private XDG_RUNTIME_DIR, CI unset, piped stdio). Before each timed run: wait until the server has a renderer and its process tree is CPU idle. Proof per run: that server PID exited (it served or declined) and the client used under half the cold run's peak RSS and CPU time (so it was not declined).","treePeakPssKb":"separate untimed render, process tree PSS polled every 100 ms","alternating":true,"trialSchedule":[{"trial":1,"order":["upstream","hyperrattle"]},{"trial":2,"order":["hyperrattle","upstream"]},{"trial":3,"order":["upstream","hyperrattle"]},{"trial":4,"order":["hyperrattle","upstream"]},{"trial":5,"order":["upstream","hyperrattle"]}]}`
- HyperRattle run settings: `{"trials":5,"runs":5,"renderRuns":5,"warmupRuns":1,"renderWarmupRuns":0,"noTreePss":false,"only":null,"showcaseFrames":null,"env":{"HYPERFRAMES_NO_TELEMETRY":"1","DO_NOT_TRACK":"1","HYPERFRAMES_NO_UPDATE_CHECK":"1","HYPERFRAMES_NO_AUTO_INSTALL":"1","HYPERFRAMES_SKIP_SKILLS":"1"},"cold":"HYPERFRAMES_NO_WARM_CHECK=1: new CLI process and new browser every run","alternating":true,"trialSchedule":[{"trial":1,"order":["upstream","hyperrattle"]},{"trial":2,"order":["hyperrattle","upstream"]},{"trial":3,"order":["upstream","hyperrattle"]},{"trial":4,"order":["hyperrattle","upstream"]},{"trial":5,"order":["upstream","hyperrattle"]}]}`
