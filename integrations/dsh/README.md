# FERRUM in the DeepSeek Harness — panel plugin

The panel shows a study inside the harness and **renders it itself**: FERRUM's
own wgpu renderer, compiled to WebAssembly and given the browser's WebGPU
device, draws MPR (axial, coronal, sagittal) and a 3D volume into a `<canvas>`
in the panel. There is no frame server and no streamed image: the voxels are
taken once from the view host and every frame after that is drawn by the GPU
of the machine — measured at 144 fps for a 512×512×252 CT on an RTX 3080
([`docs/webgpu-panel.md`](https://github.com/Kauter1989/ferrum/blob/main/docs/webgpu-panel.md)).

Why not an `<iframe>` of the host's page: the Desktop window is loaded from
the `dsh-app://` scheme, a secure context, and Chromium does not render
`http://` content in a frame there — the panel stayed black. A WebGPU canvas
in the panel has no such limit and is the real-time path the demo needs.

| Path | What |
|---|---|
| `plugin/package.json` | the package: `dsh.client.platform: "web"`, `exports["./client"] → lib/client.js` |
| `plugin/lib/index.js` | the host half — an empty `apply()`, as every client plugin needs a Loader row |
| `plugin/lib/client.js` | the browser bundle: a `main` page, a sidebar row, a header button, the canvas and its controls |
| `plugin/cordis.patch.snippet.yml` | the one entry to add to the profile |
| `panel/build.cmd` | builds `ferrum_wasm.js` and `ferrum_wasm_bg.wasm` from `crates/ferrum-wasm` |
| `panel/stand.html` | a standalone page that proves WebGPU works in a browser window |
| `smoke.js` | drives a live host over HTTP (state, frame, input, events); exits non-zero on any mismatch |
| `plugin/smoke-load.cjs` | loads `lib/client.js` against a stub `window.__ModuleLoader__` and checks the registrations |

## 1. Build the pieces

**From a release archive:** the built module (`ferrum_wasm.js`,
`ferrum_wasm_bg.wasm`) already sits next to `ferrum-cli`, and this folder
ships in the archive as `integrations/dsh/` — skip the build and start the
host (§2). The steps below are for running from a checkout.

```powershell
cargo build --release -p ferrum-cli
integrations\dsh\panel\build.cmd          # needs: rustup target add wasm32-unknown-unknown
                                          #        cargo install wasm-bindgen-cli --version 0.2.129
```

`build.cmd` writes `ferrum_wasm.js` and `ferrum_wasm_bg.wasm` into
`integrations\dsh\panel\`. The host serves them at `/panel/…` from the folder
next to its executable (or from `./panel`), so copy them there too:

```powershell
copy integrations\dsh\panel\ferrum_wasm* target\release\
```

They are build artifacts and are not committed.

## 2. Start the view host

Open a workspace first — the agent does this with `study open`, the desktop
app with *Open workspace*:

```powershell
.\target\release\ferrum-cli.exe study open --workspace ws\ct1 D:\data\ct1
.\target\release\ferrum-cli.exe view serve --workspace ws\ct1
{"url":"http://127.0.0.1:41234","token":"8f3c…","workspace":"C:\\work\\ws\\ct1","backend":"gpu"}
```

From a release archive the binaries sit at the archive root, so the same
commands are `.\ferrum-cli.exe study open …` and `.\ferrum-cli.exe view serve …`
(no `target\release\`); the panel module is already beside them.

The panel takes the study from `/api/volume` (the voxels, once) and does not
need the host to render anything; `backend` then only describes the host's
own rendering, which the panel does not use.

## 3. Enable the plugin

Append the entry from `plugin/cordis.patch.snippet.yml` to the profile's
`cordis.patch.yml`, fixing the absolute path, then restart the harness:

```yaml
- insert:
    - id: ferrum-panel
      name: 'file:///<checkout>/integrations/dsh/plugin/lib/index.js'
```

A **FERRUM** row appears in the left sidebar and a **FERRUM** button in the
conversation header. The profile patch is composed at startup in this build:
editing it while the harness runs does not load the plugin.

## 4. Use the panel

1. paste the `url` and the `token` printed by `view serve` and press
   **Connect**;
2. the panel draws **MPR** by default: axial (top left), coronal (top right),
   sagittal (bottom left) and the 3D volume (bottom right);
3. drag over the canvas to orbit the 3D view, scroll to zoom;
   the panel opens in the conversation (FERRUM in the session header or the
   left sidebar) and, when the right sidebar is available, as a tab beside the
   chat: open it with **FERRUM** in the session header, or from the strip's
   **+** menu;
4. **3D** and **2D** switch to a single full-canvas view, and the select
   picks the 3D mode (`transfer_function` by default, with the desktop's CT
   soft tissue + bone preset; `tissue`, `isosurface` and `mip` are the others).
5. in `transfer_function` mode the **TF editor** appears under the canvas
   (Stage 29 PR 6): drag the control points over the histogram, double-click
   to add one, right-click to remove an interior one, and pick the selected
   point's colour. The 3D view follows on its next frame; the editor is a
   panel-local render setting (the host's view state does not carry it).
6. the **measurement tool** select (`navigate`, `distance`, `rect`, `angle`,
   `area`) switches to the 2D view: drag to draw a distance or rect, click
   three points for an angle, click a polygon and close it near the first
   point (or double-click) for an area. The host measures; the value appears
   over the slice (mm, deg, mm²) and in the list under the canvas, and the
   annotation is saved into the workspace (`roi_drawn`). Right-click cancels
   a draft; scrolling keeps the host on the shown slice.

The address and the token are kept in `localStorage`. The token changes when
`view serve` restarts.

## 5. Checks

```powershell
node integrations\dsh\plugin\smoke-load.cjs                     # the bundle's registrations
node integrations\dsh\smoke.js http://127.0.0.1:41234 <token>    # the host over HTTP
```

## Limits

- The panel draws the segment overlay (Stage 29 PR 5): it takes `/api/labels`
  and the segment metadata from `/api/state`, and offers an overlay toggle,
  style and fill-opacity controls that go back through `POST /api/input`.
- The TF editor and measurements are here since Stage 29 PR 6: the editor
  drives the module's `tf_*` bindings (the existing volume shader draws the
  edited function), and the measurement tools send `draw` inputs to the host
  and display the values from `GET /api/annotations`. The TF is panel-local;
  measurements are 2D (the axial slice the 2D view shows).
- The narration feed (Stage 36 PR 4): the panel polls
  `GET /api/narration?since=<last id>` incrementally on the live timer and
  shows the agent's latest commentary steps (phase + text, newest first),
  appended by `demo narrate`. The text is a proposal, not a decision; a
  hiccup keeps the last good feed on screen.
- The whole volume crosses the wire once as `u16` storage (half the bytes of
  `f32`; Stage 29 PR 3), reconstructed from `value_range`; `?storage=f32` keeps
  the original form.
- The panel does not start the host; the operator runs one command.
- The WebGPU path has an automated headed-browser test (Stage 29 PR 7):
  `tests/webgpu.mjs` (Playwright) loads `panel/stand.html` in headed Edge and
  checks the phantom renders in every mode and technique; `test_webgpu.py`
  skips gracefully without a headed GPU browser. Run it: `npm install` in
  `tests/`, build the panel module (`panel/build.cmd`), then `node webgpu.mjs`
  (Node ≥ 18) or `pytest tests/test_webgpu.py`. On a machine whose headed
  browser exposes no WebGPU adapter it skips — a field check on the GPU machine
  (the TF editor's and the measurement tools' interactive render is verified
  there).