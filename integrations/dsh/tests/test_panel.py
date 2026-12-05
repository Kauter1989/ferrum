"""The DeepSeek Harness panel bundle, checked without the harness.

The bundle is a classic script that registers itself with the harness's module
loader and returns a Cordis plugin; `smoke-load.cjs` loads it against a stub
loader and asserts the registrations. This file runs that script from the
repository's own test command and checks the pieces the panel needs to be
reachable and to fit beside the conversation.

Nothing here needs Node in CI's Rust jobs: the test skips when `node` is not on
PATH, and the description says what was skipped.
"""

import json
import shutil
import subprocess
from pathlib import Path

import pytest

PLUGIN = Path(__file__).resolve().parents[1] / "plugin"
MANIFEST = PLUGIN / "package.json"
BUNDLE = PLUGIN / "lib" / "client.js"
SMOKE = PLUGIN / "smoke-load.cjs"
STAND = Path(__file__).resolve().parents[1] / "panel" / "stand.html"


def node() -> str:
    executable = shutil.which("node")
    if executable is None:
        pytest.skip("node is not on PATH: the panel bundle was not exercised")
    return executable


def test_the_bundle_is_a_classic_script_the_harness_can_serve():
    # covers 26.4-a
    text = BUNDLE.read_text(encoding="utf-8")

    assert "window.__ModuleLoader__.load(" in text, "the bundle does not register itself"
    for line in text.splitlines():
        stripped = line.lstrip()
        assert not stripped.startswith(("import ", "export ")), (
            f"the bundle is not a classic script: {line.strip()[:60]}"
        )
    assert "await " not in text.split("factory:")[0], "the bundle awaits at load time"

    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    assert manifest["dsh"]["client"]["platform"] == "web"
    assert manifest["exports"]["./client"], "the package exports no client bundle"


def test_the_registrations_make_the_panel_reachable():
    # covers 26.4-a
    # The executable and the script are this repository's own files.
    result = subprocess.run(  # noqa: S603
        [node(), str(SMOKE)],
        cwd=PLUGIN,
        capture_output=True,
        text=True,
        check=False,
    )

    assert result.returncode == 0, f"smoke-load failed:\n{result.stdout}\n{result.stderr}"
    assert "registers 5 slots" in result.stdout, result.stdout


def test_the_panel_takes_the_token_from_the_person_not_the_environment():
    # covers 26.4-b
    text = BUNDLE.read_text(encoding="utf-8")

    # A stale token must name its cause: a bare 401 leaves the person guessing.
    assert "refused the token" in text, "a refused token is not explained"
    assert "ferrum-cli view serve" in text, "the message does not say where a token comes from"
    # The address is loopback only, and the token shape is checked before a request.
    assert "isLoopback" in text, "a remote address is not refused"
    assert "tokenLooksValid" in text, "a malformed token is not refused"


def test_the_mode_dropdown_states_its_own_colours():
    """A native popup does not inherit the page's palette.

    With `color: inherit` the options came out white on a white popup inside a
    dark harness: the text was there and could not be read. The list and its
    options therefore carry explicit colours, and the option list is the four
    desktop render modes.
    """
    text = BUNDLE.read_text(encoding="utf-8")

    assert "select: {" in text, "the mode dropdown has no style of its own"
    assert "option: {" in text, "the dropdown options have no style of their own"
    # Both the popup and the options set a foreground colour.
    for style in ("select: {", "option: {"):
        block = text[text.index(style) :]
        block = block[: block.index("}")]
        assert "color:" in block, f"{style} sets no text colour"
        assert "background:" in block, f"{style} sets no background"

    for mode in ("tissue", "isosurface", "mip", "transfer_function"):
        assert f'"{mode}"' in text, f"the dropdown does not offer {mode}"


def test_the_mode_reaches_the_view_by_name_so_an_unknown_one_is_reported():
    """F1.1-b: no caller converts its mode string itself.

    It used to map with nested ternaries (`mode === "volume" ? … : mode ===
    "mpr" ? … : Slice2d`), so any other value silently rendered one 2D slice.
    Now the string goes to `set_mode`, which refuses an unknown value and
    leaves the current mode alone.

    Every page that calls `set_mode` is checked, not only the bundle: the
    stand-alone probe page was the third caller and kept the ternary after the
    bundle was fixed, which is exactly how a fix stops being a fix.
    """
    pages = [BUNDLE, STAND]
    for page in pages:
        text = page.read_text(encoding="utf-8")
        calls = [line.strip() for line in text.splitlines() if "set_mode(" in line]
        assert calls, f"{page.name} never sets the view mode"
        for call in calls:
            assert "FerrumMode" not in call, f"{page.name} still converts the mode itself: {call}"
            assert "?" not in call, f"{page.name} still falls back through a ternary: {call}"

    bundle = BUNDLE.read_text(encoding="utf-8")
    calls = [line.strip() for line in bundle.splitlines() if "set_mode(" in line]
    assert any("set_mode(mode)" in c for c in calls), "the mode effect does not pass its string through"
    assert any("set_mode(modeRef.current)" in c for c in calls), "the load path does not pass its string through"

    # The stand page reads its own select, and reports a refusal instead of
    # throwing out of the listener.
    stand = STAND.read_text(encoding="utf-8")
    assert "set_mode(modeSelect.value)" in stand, "the stand page does not pass its select value through"
    after = stand[stand.index("set_mode(modeSelect.value)") :][:160]
    assert "catch" in after, "the stand page does not catch a refusal"

    # The three values the panel can hold are the three the module accepts.
    for mode in ("slice", "volume", "mpr"):
        assert f'"{mode}"' in bundle, f"the panel does not offer mode {mode}"
        assert f'"{mode}"' in stand, f"the stand page does not offer mode {mode}"


def test_the_transfer_function_editor_drives_the_modules_edit_api():
    """29.2-b: the panel edits the TF through the module, not by its own math.

    Every edit binding is used, the editor reads the points and the histogram
    back from the module, and it is offered for the transfer_function mode —
    the one mode whose colours follow the transfer function.
    """
    # covers 29.2-b
    text = BUNDLE.read_text(encoding="utf-8")

    for binding in (
        "tf_points(",
        "tf_histogram(",
        "tf_move_point(",
        "tf_insert_point(",
        "tf_remove_point(",
        "tf_set_color(",
        "tf_hit_test(",
    ):
        assert binding in text, f"the panel does not use {binding}"
    assert "function TfEditor(" in text, "the panel has no transfer-function editor"
    assert 'renderMode === "transfer_function"' in text, "the editor is not tied to the transfer_function mode"
    # The editor is mounted only once a view exists (no edits before Connect).
    assert "viewRef.current ? h(TfEditor" in text, "the editor mounts without a loaded view"


def test_the_measurement_tools_draw_through_the_host_and_show_its_values():
    """29.2-c: the panel sends `draw` inputs and reads the measured values.

    The tool machine stays in the host (PR 2): the panel collects pixels of
    the active plane's slice, sends them with `POST /api/input`, and displays
    the values the host computed — it does not measure by its own math. The
    plane and slice go to the host before the draw, so the measurement lands
    on the slice the person sees.
    """
    # covers 29.2-c
    text = BUNDLE.read_text(encoding="utf-8")

    for tool in ("distance", "rect", "angle", "area"):
        assert f'"{tool}"' in text, f"the tool selector does not offer {tool}"
    assert '"aria-label": "Measurement tool"' in text, "there is no tool selector"
    assert "sendInput({ draw: { tool: toolName, points } })" in text, "the draw does not go through the input path"
    assert "/api/annotations" in text, "the panel does not read the host's annotation values"
    # The host measures on its active plane's slice: both are synced first.
    commit = text[text.index("const commitDraw") :]
    commit = commit[: commit.index("}, [sendInput, fetchAnnotations]);")]
    assert commit.index("{ plane:") < commit.index("{ slice:") < commit.index("{ draw:"), (
        "the plane and slice must reach the host before the draw"
    )
    # The values are displayed with their units, and drawn over the slice.
    for unit in ('"mm"', '"deg"', '"mm2"'):
        assert unit in text, f"the panel does not display the {unit} unit"
    assert "measureCanvasRef" in text, "there is no measurement overlay canvas"
    assert "drawAnnotation(ctx, a, toScreen)" in text, "committed annotations are not drawn"


def _sync_source(text: str) -> str:
    """The live-sync callback's source, from its definition to its dependency list."""
    start = text.index("const syncFromHost = React.useCallback(")
    end = text.index("}, [refreshToken]);", start)
    return text[start:end]


def test_the_poll_timer_syncs_the_host_state_and_keeps_the_annotations_cadence():
    """36.1-b/c, the poll-by-rev fallback: one timer, guarded by the session.

    The panel reads /api/state every 500 ms and applies a changed rev without
    a reconnect; the annotations keep their 5 s cadence on the same timer.
    The heavy label-grid fetch is gated behind the light /api/labels.json
    sha256, so a view-only change never re-uploads the grid. The session
    generation stops a reconnect's old loop, and an unmount bumps it so an
    in-flight fetch cannot apply to a page that is gone.
    """
    # covers 36.1-b, 36.1-c
    text = BUNDLE.read_text(encoding="utf-8")
    sync = _sync_source(text)

    interval = text[text.index("pollTimer.current = setInterval(") :]
    interval = interval[: interval.index("}, 500);")]
    assert "syncFromHost()" in interval, "the poll timer does not run the live sync"
    assert "sessionGen.current !== gen" in interval, "the poll loop is not guarded by the session generation"
    assert "fetchAnnotations()" in interval, "the annotations poll was dropped from the timer"
    assert "ticks % 10 === 0" in interval, "the annotations no longer ride at their 5 s cadence"

    assert 'fetch(clean + "/api/state?token="' in sync, "the sync does not read the host state with the token"
    assert 'fetch(clean + "/api/labels?token="' in sync, "the sync does not re-fetch the label grid"
    # The heavy grid fetch is gated behind the light /api/labels.json sha256: a
    # view-only rev change (a scroll, a window, a plane) must NOT re-upload the
    # grid. If the gate is removed these assertions fail (the branch is gone).
    assert 'fetch(clean + "/api/labels.json?token="' in sync, "the sync does not read the light label description"
    assert sync.index("/api/labels.json?token=") < sync.index("/api/labels?token="), (
        "the heavy grid fetch is not preceded by the light description"
    )
    assert "if (labDoc.sha256 !== labelsShaRef.current) {" in sync, "the grid fetch is not gated by the sha256"
    gate = sync[sync.index("if (labDoc.sha256 !== labelsShaRef.current) {") :]
    gate = gate[: gate.index("const items =")]
    assert 'fetch(clean + "/api/labels?token="' in gate, "the heavy grid fetch is outside the sha gate"
    assert "view.set_labels(" in gate, "set_labels is outside the sha gate (a view-only change re-uploads the grid)"
    assert "labelsShaRef.current = labDoc.sha256" in gate, "the grid hash is not recorded after the upload"
    assert "/api/volume" not in sync, "the sync re-fetches the voxels (they are taken once)"
    assert "loadWasm" not in sync, "the sync reconnects the renderer instead of updating it"
    assert "FerrumView.create" not in sync, "the sync recreates the view instead of updating it"
    assert "st.rev === revRef.current" in sync, "the sync does not gate on the host revision"
    assert "sessionGen.current !== gen" in sync, "an in-flight sync is not dropped after a reconnect"
    # A 401 goes through the existing token-refresh path, not a blank panel.
    assert "stateResponse.status === 401" in sync, "the sync does not recognise a refused token"
    assert "labMetaResponse.status === 401" in sync, "the label description does not recognise a refused token"
    assert "refreshToken()" in sync, "a refused token does not trigger the refresh path"
    # The revision is committed only after the renderer took the state, so a
    # failed apply retries on the next tick instead of being skipped.
    assert sync.index("view.set_labels(") < sync.index("revRef.current = st.rev"), (
        "the revision is committed before the state reached the renderer"
    )

    # Connect baselines the revision it applied and resets it for a new session;
    # the plane/window baselines are the panel's own values at connect.
    connect = text[text.index("const connect = React.useCallback(") :]
    connect = connect[: connect.index("}, [origin, token, renderMode, draw, syncFromHost]);")]
    assert "revRef.current = null" in connect, "a reconnect keeps the old session's revision"
    assert 'planeRef.current = "axial"' in connect, "a reconnect keeps the old session's plane"
    assert 'if (typeof st.rev === "number") revRef.current = st.rev;' in connect, (
        "connect does not baseline the revision it applied"
    )
    assert "windowRef.current = { center: header.value_range[0], width: header.value_range[1] }" in connect, (
        "connect does not baseline the window it set"
    )
    # Connect baselines the grid hash and the segment signature so the first
    # poll does not re-upload what connect just applied; a reconnect resets them.
    assert 'take("/api/labels.json", "json")' in connect, "connect does not read the grid hash to baseline it"
    assert "labelsShaRef.current = labDoc.sha256" in connect, "connect does not baseline the grid hash"
    assert "segmentsSigRef.current = JSON.stringify(items)" in connect, (
        "connect does not baseline the segment signature"
    )
    assert "labelsShaRef.current = null" in connect, "a reconnect keeps the old session's grid hash"
    assert "segmentsSigRef.current = null" in connect, "a reconnect keeps the old session's segment signature"

    # Unmount stops the timer and invalidates an in-flight sync.
    unmount = text[text.index("React.useEffect(() => () => {") :]
    unmount = unmount[: unmount.index("}, []);")]
    assert "clearInterval(pollTimer.current)" in unmount, "unmount does not stop the poll timer"
    assert "sessionGen.current += 1" in unmount, "an in-flight sync can apply after unmount"


def test_a_changed_revision_reaches_the_renderer_and_the_camera_stays_local():
    """36.1-b: what a changed rev applies, and what it must not.

    The label grid, the segment metadata, the overlay and the view fields
    reach the local renderer without a reconnect. The grid re-upload is gated
    by its sha256 and the segment metadata by a cheap signature. Each view
    field is applied only when it differs from the panel's own value (28.2-a:
    the person's next input wins, the echo of a pushed input is a no-op). The
    camera is not synced — orbit/zoom stay local until 37.2 — and the sync
    pushes nothing back, so it cannot feed its own echo.
    """
    # covers 36.1-b
    text = BUNDLE.read_text(encoding="utf-8")
    sync = _sync_source(text)

    assert "view.set_labels(new Uint32Array(info.dims), new Uint8Array(labBytes))" in sync, (
        "the changed label grid does not reach the renderer"
    )
    assert "for (const seg of items)" in sync, "the segment metadata is not walked"
    assert "view.set_segment(" in sync, "the segments do not reach the renderer"
    assert "catch (segErr)" in sync, "one bad segment can disable the whole overlay"
    # The metadata is gated by a cheap signature and re-applied after a grid
    # upload (set_labels resets the set) even when the signature is unchanged.
    assert "const sig = JSON.stringify(items)" in sync, "the segment metadata has no cheap signature"
    assert "if (gridUploaded || sig !== segmentsSigRef.current) {" in sync, (
        "the metadata is not gated by its signature / the grid-upload flag"
    )
    meta = sync[sync.index("if (gridUploaded || sig !== segmentsSigRef.current) {") :]
    meta = meta[: meta.index("const ov =")]
    assert "view.set_segment(" in meta, "set_segment is outside the metadata gate"
    assert "segmentsSigRef.current = sig" in meta, "the signature is not recorded after the metadata apply"
    assert "view.set_overlay(shown, fillOpacity, style)" in sync, "the overlay display is not applied"
    assert "overlayRef.current = { shown, fill: fillOpacity, style }" in sync, "the overlay ref is not kept in step"
    for setter in ("setOverlayShown(shown)", "setOverlayStyle(style)", "setOverlayFill(fillOpacity)"):
        assert setter in sync, f"the overlay UI does not follow the host ({setter})"

    assert "view.set_mode(st.component)" in sync, "the host component does not reach set_mode"
    assert "st.component !== modeRef.current" in sync, "the mode is applied without a diff against the panel"
    assert "view.set_slice(st.plane, st.slice_index)" in sync, "the host plane/slice does not reach set_slice"
    assert "st.plane !== planeRef.current" in sync, "the plane is applied without a diff"
    assert "st.slice_index !== sliceRef.current" in sync, "the slice is applied without a diff"
    assert "view.set_window(win.center, win.width)" in sync, "the host window does not reach set_window"
    assert "win.center !== localWin.center" in sync, "the window center is applied without a diff"
    assert "win.width !== localWin.width" in sync, "the window width is applied without a diff"
    # The refs stay in step, so the next diff is against the applied value.
    assert "modeRef.current = st.component" in sync, "modeRef is not kept in step"
    assert "planeRef.current = st.plane" in sync, "planeRef is not kept in step"
    assert "sliceRef.current = st.slice_index" in sync, "sliceRef is not kept in step"

    # The camera stays local (37.2) and the sync pushes nothing back to the host.
    assert "camera" not in sync, "the sync touches the camera (deferred to 37.2)"
    assert ".orbit(" not in sync, "the sync drives the camera orbit"
    assert ".zoom(" not in sync, "the sync drives the camera zoom"
    assert "pushInput" not in sync, "the sync pushes inputs back (an echo loop)"
    assert "sendInput" not in sync, "the sync sends inputs back (an echo loop)"
