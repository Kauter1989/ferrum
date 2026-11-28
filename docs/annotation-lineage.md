# Annotation and segment-metadata lineage — design (Stage 33, G2)

Spec: [dev_plan.md](../dev_plan.md) Stage 33 (G1 ✅ 2026-11-22). Scope option
(b): all five annotation kinds plus segment **metadata**; the voxel-mask
history is a follow-up stage.

## 1. Context

What exists today:

- `Annotation` (five kinds: Distance, Angle, Area/polygon, Rectangle, Text)
  and `AnnotationSet` — `crates/ferrum-domain/src/annotation.rs`. Each entry
  is `{ key: SliceKey, annotation, name, provenance }`.
- `Segment` (label, name, colour, visible, opacity, provenance) and the
  `LabelMap` of voxels — `crates/ferrum-domain/src/segmentation.rs`.
- `Provenance` (author kind/name, status, created, reviewed_by, reviewed) —
  `crates/ferrum-domain/src/provenance.rs`.
- The append-only audit log `audit.jsonl` (commands + review decisions) and
  the item revision hash `ferrum-review-revision/1` —
  `docs/workspace-format.md` §4, `crates/ferrum-io/src/workspace.rs`.
- Change notifications (16.8) report *that* an item changed, not its prior
  content.

Nothing stores the prior content of an item. The lineage adds that record.

## 2. Constitution check

| Point | Answer |
|---|---|
| Layering | The entry type lives in `ferrum-domain`; the append/compact/read of `lineage.jsonl` in `ferrum-io`; the use cases that record/restore/query in `ferrum-app`; the agent commands in `ferrum-agent`; the history view in `ferrum-ui`. No wgpu/egui in app/agent. |
| Ports | Files only in `ferrum-io` (the lineage file). No engine involvement. |
| No inference in Rust | Unchanged; lineage is bookkeeping. |
| Agents propose, people confirm | A lineage entry records the actor and the review status; it creates no decision. Restore is a person's/agent's explicit mutation, recorded as a new revision. |
| Values from voxels | Annotation geometry stays in-plane mm derived from voxels; the lineage stores the same content the revision hash already covers. |
| No identifiers leave FERRUM | Actors are operator/host-given names (as provenance); the identifier scan covers `lineage.jsonl` and the export. No patient identifiers. |
| Rendering rule | The history view reuses the existing slice overlay (one rule, GPU↔CPU parity); no new image formation. |

No hard stop.

## 3. Design

### 3.1 Storage: an append-only `lineage.jsonl`

A new workspace file `lineage.jsonl`, format `ferrum-lineage/1`, one JSON
object per revision event — the same append-only shape as `audit.jsonl`.
Full content snapshots for the lightweight items (annotations and segment
metadata are bytes to kilobytes); mask voxels are **not** stored (follow-up).

```json
{"item":"annotation","id":3,"rev":2,"time":"2026-11-28T12:00:00Z",
 "event":"revised","actor":{"kind":"human","name":null},
 "volume":null,
 "state":{"type":"Distance","plane":"axial","slice_index":119,
          "name":"Nodule A","text":null,"points_mm":[[120.4,98.0],[131.1,107.3]],
          "status":"proposed"},
 "hash":"9a…"}
```

| Field | Meaning |
|---|---|
| `item` | `annotation` or `segment` |
| `id` | annotation id, or segment label |
| `rev` | monotonic per item, 1-based; `created` is rev 1 |
| `event` | `created`, `revised`, `reviewed`, `deleted`, `restored`, `compacted` |
| `actor` | the provenance author kind + optional operator/host name |
| `volume` | the volume key for a multi-volume series, else null |
| `state` | the full content snapshot (annotation: type/plane/slice/points_mm/name/text/status; segment: name/colour/visible/opacity/status — never voxels) |
| `hash` | `ferrum-review-revision/1` of the content; links the entry to the audit log's `revision` |

A `deleted` entry carries the last state and a tombstone marker; the history
stays queryable. A `compacted` entry records that compaction happened and
which revisions were dropped (never a silent drop, L37).

**Why this shape** (ADR [0022](decisions/0022-annotation-lineage.md)):
append-only is crash-safe and matches the audit log; full snapshots keep
every revision reconstructable without a delta chain; a separate file keeps
the lineage independent of the command log. Alternatives (per-item files,
delta chains, embedding in `audit.jsonl`) are weighed in the ADR.

### 3.2 Recording (one implementation)

The `ferrum-app` use cases that mutate an annotation or a segment's metadata
build a `LineageEntry` (domain) and append it through `ferrum-io`. The desktop,
the agent commands and the host decision channel all go through these use
cases, so every path records identically (33.2-a). A handle drag records one
entry on release (the committed mutation), not per tick (L6). A review
decision records a `reviewed` entry whose `hash` equals the audit's
`revision` (33.2-c).

`ferrum-domain` gains `LineageEntry`, `ItemKind`, `LineageEvent` and the
snapshot types; `ferrum-io` gains `lineage::append`, `lineage::read`,
`lineage::compact`.

### 3.3 Restore

A restore reads a past revision's `state`, applies it as a new mutation, and
appends a `restored` entry (a new rev). History is never rewritten (33.2-b).

### 3.4 Compaction

Operator policy (`lineage.keep_last`, default: keep all). Compaction keeps at
least every review-boundary revision (`created`, `reviewed`) and the last K
per item, drops the rest, and appends a `compacted` marker listing what went
(33.5-b). It rewrites `lineage.jsonl` atomically (temp + rename, like the
other workspace files).

### 3.5 Query, UI, export

- Agent: `annotation history` and `segment history` (read-only) return the
  ordered revisions, `--from N` optional; unknown id → `not_found`, tombstoned
  id → history with a deleted marker (33.4-a, 33.6-b).
- UI: a history view per item — revisions oldest→newest, the selected
  revision's geometry drawn on its slice through the existing overlay, and a
  metadata diff against the previous revision (33.1-b, 33.6-c).
- Export: `export bundle --lineage` copies `lineage.jsonl` into the bundle;
  without the flag the export is unchanged (33.3-a…b).

### 3.6 Workspace version

Workspace v3 adds `lineage.jsonl`. Readers accept v2 (no lineage) and v3;
saving an empty lineage removes the file (like the other optional files).

## 4. Contracts

- **Commands** (`schema.rs`): `annotation history`, `segment history` —
  JSON Schema, `commands.json` regenerated, `docs/agent-cli.md` +
  `skills/ferrum/reference/commands.md` updated, contract tests CLI = MCP.
- **Workspace file**: `lineage.jsonl` (`ferrum-lineage/1`), workspace v3 —
  `docs/workspace-format.md` new section; `ferrum-io` reader/writer tests.
- **Export**: `export bundle --lineage` — schema + docs + round-trip test.
- **UI**: history view — `ferrum-ui` test (egui_kittest), visual check of the
  drawn past geometry.
- **Config**: `lineage.keep_last` — `docs/agent-cli.md` config section.

## 5. Risks and assumptions

- **Storage growth** — full snapshots accumulate; bounded by compaction
  (33.5-b). The 1 000 × 50 load/query latencies (33.5-c) are **estimates**
  until measured (L13); the benchmark sets them.
- **Hash stability** — the lineage `hash` reuses `ferrum-review-revision/1`;
  if that encoding changes, both change together (the tag governs).
- **Multi-volume** — the `volume` key follows Stage 20's convention; assumed
  consistent (Q8).
- **Mask lineage deferred** — the follow-up needs delta storage over
  `LabelEdit`; out of scope here (Q1).

## 6. Validation plan

| Criterion | Verified by | Level |
|---|---|---|
| [33.1-a] | `lineage.rs::k_mutations_yield_k_plus_one_states` (planned) | test |
| [33.1-b] | `ferrum-ui` history-view test + `phantom_render.py` past-geometry PNGs | test + visual |
| [33.1-c] | `lineage.rs::deleted_item_keeps_tombstone_history` | test |
| [33.2-a] | contract test: same edit via desktop/agent/host yields identical entries | test |
| [33.2-b] | `lineage.rs::restore_appends_and_never_rewrites` | test |
| [33.2-c] | `lineage.rs::review_hash_equals_audit_revision` | test |
| [33.3-a] | `export.rs::lineage_round_trip` + identifier scan | test |
| [33.3-b] | `export.rs::default_export_unchanged` | test |
| [33.4-a] | `annotation history` / `segment history` contract tests CLI = MCP | test |
| [33.4-b] | `lineage.rs::agent_cannot_edit_or_purge` (forbidden) | test |
| [33.5-a] | identifier scan over `lineage.jsonl` + export | test |
| [33.5-b] | `lineage.rs::compaction_keeps_boundaries_and_marks` | test |
| [33.5-c] | `scripts/benchmark_lineage.py` load/query/append latencies | field |
| [33.5-d] | anisotropic phantom + sagittal series lineage test | test |
| [33.6-a] | `lineage.rs::segment_metadata_revisions` (mask edit appends none) | test |
| [33.6-b] | `segment history` contract tests | test |
| [33.6-c] | history-view segment test + review-hash link | test + visual |

## 7. Size and PR split

Provisional **L/XL** (ferrum-size), split domain → io → app → agent → UI →
docs:

| PR | Scope | Criteria |
|---|---|---|
| 1 | domain `LineageEntry` + io `lineage.jsonl` read/append/compact + workspace v3 | 33.1-a, 33.1-c, 33.2-b, 33.5-a…b, 33.6-a |
| 2 | app use cases record/restore + agent `annotation history` / `segment history` | 33.2-a, 33.2-c, 33.4-a…b, 33.6-b |
| 3 | UI history view (annotation + segment) | 33.1-b, 33.6-c |
| 4 | export `--lineage` + docs + benchmark | 33.3-a…b, 33.5-c…d |

## 8. Tasks

| Task | Criteria | Tests first | Touches (matrix rows) | Depends on | PR |
|---|---|---|---|---|---|
| 33.T1 domain entry + io file | 33.1-a, 33.1-c, 33.2-b, 33.5-a…b, 33.6-a | lineage read/append/compact round-trip | workspace format, domain | — | 1 |
| 33.T2 recording + restore + query | 33.2-a, 33.2-c, 33.4-a…b, 33.6-b | contract CLI = MCP; forbidden purge | agent command, app use case | T1 | 2 |
| 33.T3 history view | 33.1-b, 33.6-c | egui_kittest + visual | UI, parity | T2 | 3 |
| 33.T4 export + docs + bench | 33.3-a…b, 33.5-c…d | round-trip + identifier scan | export, docs | T2 | 4 |