# Skill evaluations

The evaluations are tasks with known answers on synthetic phantoms. They
check that an agent using this skill:
- gets the right number;
- states the unit;
- took its numbers from tool results rather than from images;
- makes no diagnostic claims;
- asks for review when it created proposals;
- used the commands a task requires (e.g. `segment interactive`).

```bash
ferrum-cli eval tasks                         # ids and prompts
ferrum-cli eval phantoms /tmp/ferrum-evals    # writes sphere_cube.nii.gz
ferrum-cli eval engine 127.0.0.1:8765         # tasks with "engine": true — FERRUM's mock engine
# run your agent on a task's prompt with the phantom, record a transcript:
#   { "calls": [ { "command": "probe", "arguments": {…}, "result": {…envelope…} } ], "answer": "…" }
ferrum-cli eval grade --task sphere_diameter transcript.json   # exit 0 = passed
```

`tasks.json` lists the tasks. FERRUM's test suite contains a reference
solution for each task (`crates/ferrum-agent/tests/evals.rs`), which
proves that the answers can be reached with the tools.

## Nodule assessment task (Stage 40.4-a)

A nodule task reuses the `sphere_cube` phantom — the sphere is a nodule
proxy (radius 8 mm, 100 HU, in a 1×1×2 mm grid): expected **mean diameter
16.0 mm** and **volume 2.145 ml**, `proposes: true`, requiring a segment
command (`segment threshold` or `segment interactive`), `annotate nodule`
and `metrics table`. The grader checks correct / unit / from-tools /
no-diagnosis / review, exactly as for the other tasks. The study must be
opened with `modality: CT`, because `metrics table` needs HU.

Adding it to `tasks.json` is **coupled to three Rust tests** that pin the
task list to eight, so the data and the test updates land together (they
are not a skill/docs-only change):

- `crates/ferrum-agent/src/evals.rs` — `tasks_parse_and_numbers_are_read`
  asserts `t.len() == 8`;
- `crates/ferrum-cli/tests/package.rs` — `eval_commands` asserts
  `tasks.len() == 8`;
- `crates/ferrum-agent/tests/evals.rs` — `every_task_has_a_passing_reference_solution`
  needs a `solve` arm for the new id, and its `study open` must declare
  `modality: CT` for `metrics table`.

The ready-to-apply task object and the exact test edits are recorded in the
Stage 40 PR1 report; this PR ships the scenario and the separate
clinical-interpretation skill, and leaves `tasks.json` at eight so the
suite stays green.
