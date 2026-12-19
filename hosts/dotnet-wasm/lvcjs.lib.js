// The page's text functions for the C# wasm build (JsTextBackend.cs): the same four the Rust wasm build imports from
// the module "lvcjs" (crates/livecharts-wasm). Emscripten links them as JS functions; each forwards to the host's
// implementation, which the host sets on the module before it starts (Module.lvcjs, see
// packages/livecharts-web/test/dotnet-runtime.mjs).
mergeInto(LibraryManager.library, {
  lvc_js_default_family: (buffer, capacity) => Module.lvcjs.lvc_js_default_family(buffer, capacity),
  lvc_js_font_metrics: (family, length, weight, slant, out) =>
    Module.lvcjs.lvc_js_font_metrics(family, length, weight, slant, out),
  lvc_js_shape: (family, length, weight, slant, text, textLength, advances, capacity) =>
    Module.lvcjs.lvc_js_shape(family, length, weight, slant, text, textLength, advances, capacity),
  lvc_js_has_family: (family, length) => Module.lvcjs.lvc_js_has_family(family, length),
});
