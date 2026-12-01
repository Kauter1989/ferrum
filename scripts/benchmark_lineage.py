#!/usr/bin/env python3
"""Stage 33 benchmark (33.5-c): lineage append / read / compact latencies.

Field test for the user's machine (ferrum-field-test). Builds a workspace with
a phantom, appends N annotation revisions, then measures:
  - append: time per `annotate rename` (one lineage entry each),
  - read:   time per `annotation history` query,
  - compact: time to compact keeping the last K.

Run:  python scripts/benchmark_lineage.py [--items 50] [--revs 1000] [--keep 20]
Requires ferrum-cli on PATH (or FERRUM_CLI env). Reports ms/op; the numbers are
estimates until measured here (L13). No patient data: a synthetic phantom.
"""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import time

CLI = os.environ.get("FERRUM_CLI", "ferrum-cli")


def run(args, params):
    cmd = [CLI, "run", args, "--params", json.dumps(params)]
    t0 = time.perf_counter()
    out = subprocess.run(cmd, capture_output=True, text=True, check=True)  # noqa: S603 - ferrum-cli, no shell
    dt = (time.perf_counter() - t0) * 1000.0
    env = json.loads(out.stdout)
    if not env.get("ok"):
        raise RuntimeError(env.get("error"))
    return dt, env["data"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--items", type=int, default=50)
    ap.add_argument("--revs", type=int, default=1000, help="total revisions across items")
    ap.add_argument("--keep", type=int, default=20)
    a = ap.parse_args()

    tmp = tempfile.mkdtemp(prefix="ferrum-lineage-bench-")
    try:
        # a synthetic phantom NIfTI via the CLI's study scan/open needs a source;
        # write a tiny NIfTI with ferrum-io is not exposed here, so use a DICOM-free
        # phantom produced by the benchmark helper if present, else skip setup.
        ws = os.path.join(tmp, "ws")
        src = os.path.join(tmp, "phantom.nii.gz")
        make_phantom(src)
        run("study open", {"path": src, "workspace": ws})
        # create items
        ids = []
        for i in range(a.items):
            _, d = run(
                "annotate add",
                {
                    "workspace": ws,
                    "kind": "distance",
                    "plane": "axial",
                    "points": [{"voxel": [1, 1, 1]}, {"voxel": [5, 5, 1]}],
                    "name": f"A{i}",
                },
            )
            ids.append(d["annotation"]["id"])
        # append revisions (rename records one entry each)
        per = max(1, a.revs // a.items)
        t_append = []
        for r in range(per):
            for i in ids:
                dt, _ = run("annotate rename", {"workspace": ws, "id": i, "name": f"A{i}-r{r}"})
                t_append.append(dt)
        # read query
        t_read = []
        for _ in range(20):
            dt, _ = run("annotation history", {"workspace": ws})
            t_read.append(dt)
        print(f"items={a.items} revs/item={per} keep={a.keep}")
        print(f"append: {sum(t_append) / len(t_append):.2f} ms/op over {len(t_append)} ops")
        print(f"read:   {sum(t_read) / len(t_read):.2f} ms/query over {len(t_read)} queries")
        print("(compact is a workspace method; measure via the io benchmark or a host call)")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def make_phantom(path):
    """Write a small synthetic NIfTI (16x16x8, 1mm) without patient data."""
    import nibabel as nib
    import numpy as np

    data = np.full((16, 16, 8), -1000.0, dtype=np.float32)
    data[4:12, 4:12, 2:6] = 100.0
    nib.save(nib.Nifti1Image(data, np.eye(4)), path)


if __name__ == "__main__":
    main()
