# liblvc: the native library (experiment)

The livecharts-rs engine as a C library implementing [`spec/include/lvc.h`](../../spec/include/lvc.h) (the C API,
designed in [`spec/CAPI.md`](../../spec/CAPI.md)), with an optional Skia painter. PLAN.md step 13. API 0.2: no
stability promise before 1.0.

## Building

Rust (the toolchain in `rust-toolchain.toml`), from the repository root:

```bash
# the engine and the buffer (lvc_chart_buffer): no C++ dependency
cargo build --profile native -p livecharts-native

# with the painter (lvc_chart_paint, lvc_chart_pixels, PNG): Skia through skia-safe's prebuilt binaries
cargo build --profile native -p livecharts-native --features skia
```

The `native` profile is opt-level 3 with `panic = "unwind"`: a panic inside the engine becomes `LVC_ERR_INTERNAL`
(every document is dropped, the library keeps working) instead of aborting the host. Outputs, in `target/native/`:

| platform | shared | static |
|---|---|---|
| Linux | `liblvc.so` | `liblvc.a` |
| macOS | `liblvc.dylib` (install name `@rpath/liblvc.dylib`) | `liblvc.a` |
| Windows (MSVC) | `lvc.dll` + import library `lvc.dll.lib` | `lvc.lib` |

The painter needs, on Linux, fontconfig and FreeType (`libfontconfig1-dev libfreetype-dev` on Debian and Ubuntu);
skia-safe downloads Skia's prebuilt binaries for Linux x64, macOS (arm64, x64) and Windows x64 at build time (other
targets build Skia from source). Sizes and the platforms CI runs are in `.github/workflows/native.yml`'s summary.

## Linking

Shared: `-I spec/include -L target/native -llvc` (and an rpath to the library's folder on Linux and macOS; on
Windows, link `lvc.dll.lib` and ship `lvc.dll` beside the executable).

Static: define `LVC_STATIC` before including `lvc.h` and add the system libraries the Rust standard library (and
Skia) need. `cargo rustc --profile native -p livecharts-native [--features skia] --crate-type staticlib -- --print
native-static-libs` prints them for a target (CI prints them on every platform); at the time of writing:

| platform | without the painter | with the painter |
|---|---|---|
| Linux | `-lgcc_s -lutil -lrt -lpthread -lm -ldl -lc` | `-lstdc++ -lfontconfig -lfreetype` and the same |
| macOS | `-lSystem -lc -lm` | `-lc++ -framework ApplicationServices -lclang_rt.osx` and the same |
| Windows (MSVC) | `kernel32.lib ntdll.lib userenv.lib ws2_32.lib dbghelp.lib synchronization.lib` (and the CRT, `msvcrt`) | `skia.lib skia-bindings.lib usp10.lib ole32.lib user32.lib gdi32.lib fontsub.lib advapi32.lib` and the same: on Windows `lvc.lib` does not bundle Skia, link the two Skia libraries from skia-safe's build output (`target/native/build/skia-bindings-*/out/skia/`) |

## A minimal C program

```c
#include "lvc.h"
#include <stdio.h>
#include <string.h>

int main(void)
{
    const char* spec = "{\"series\": [{\"type\": \"line\", \"values\": [2, 5, 4, 6]}]}";
    lvc_init_options init;
    lvc_load_options load;
    lvc_document* doc;
    lvc_chart* chart;

    lvc_init_options_default(&init);              /* text: the bundled Open Sans; events by polling */
    if (lvc_init(&init) != LVC_OK) return 1;

    lvc_load_options_default(&load);              /* 900 x 600 at scale 1 */
    load.flags = LVC_LOAD_NO_ANIMATIONS;
    if (lvc_document_load(spec, strlen(spec), &load, &doc) != LVC_OK) {
        fprintf(stderr, "%s\n", lvc_last_error(NULL));
        return 1;
    }
    lvc_document_chart(doc, 0, &chart);
    lvc_chart_settle(chart, 0, 0);                /* until the chart is laid out and idle (real clock) */

    if (lvc_chart_paint(chart, NULL) == LVC_OK)   /* a build with the painter */
        lvc_chart_save_png(chart, "chart.png", 9);
    else {                                        /* without it: paint the drawing commands yourself */
        const float* data;
        size_t count;
        lvc_chart_buffer(chart, &data, &count);   /* buffer v2, spec/BUFFER.md */
        printf("%zu floats\n", count);
    }
    lvc_document_destroy(doc);
    return 0;
}
```

`cc -std=c99 main.c -I spec/include -L target/native -llvc -Wl,-rpath,target/native -o main`.

## What it is made of

- `src/lib.rs`: the exports, one per function of `lvc.h`, each through `edge::export` (statuses, the last error,
  the logs and events delivered after the call, then the out-values written).
- `src/edge.rs`: the state at the C boundary: one `livecharts_core::Engine` behind a process-wide lock, the
  handles (tagged, never reused), per-chart frames and pixels, the real clock's timers (the 50 ms update throttle,
  the 300 ms zoom fit, forced updates), the event queue (4096, oldest dropped with a warning), the host functions,
  the maps read from disk. The re-entry guard (`LVC_ERR_BUSY`) and the panic boundary live here, never in the core.
- `src/text.rs`: the text backends: the host's callbacks (`lvc_text_host`), or the built-in one, the oracle's Open
  Sans files (`oracle/fonts`, SIL Open Font License) shaped with rustybuzz the way SkiaSharp + HarfBuzz shape them
  (equal to every answer of the oracle's text table; `tests/builtin_text.rs`).
- `src/paint.rs` (feature `skia`): pixels painted by `crates/livecharts-skia` (a port of the oracle's
  `BufferPainter`) and PNG encoding.

## Tests

- `tests/c/conformance.c` (C99): the whole conformance corpus through the C API, every frame compared with the
  oracle's references bit for bit, text answered from the oracle's table through `lvc_text_host`; `--png` paints
  every settled, hover and steps frame through `lvc_chart_paint`.
- `tests/c/api.c` (C99): statuses, handles, events, host functions, re-entry and, against a `panic-test` build, a
  panic.
- `examples/png_diff.rs`: the painted PNGs against the oracle's, pixel by pixel.
- `tests/builtin_text.rs`: the built-in text backend against the oracle's table (`LVC_TEXT_TABLE=<references>/text.json`).

`.github/workflows/native.yml` runs them all on Linux and Windows. GitHub-hosted macOS runners are not available to this repository ("the configuration is not supported"), so macOS (arm64) is checked locally.
