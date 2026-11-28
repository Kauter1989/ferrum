# 0022 — Annotation and segment-metadata lineage storage

- **Status:** Accepted (Stage 33 G2, 2026-11-28)
- **Date:** 2026-11-28

## Context

Stage 33 records the content history of every annotation and every segment's
metadata (the voxel-mask history is a follow-up). The record must let any
revision be reconstructed, link to the audit log's review decisions, stay
append-only and crash-safe, bound its growth, and leak no identifiers. The
items are lightweight: an annotation is bytes to kilobytes; segment metadata
(name, colour, visibility, opacity, status) is bytes.

The workspace already keeps an append-only `audit.jsonl` of commands and
decisions, and `ferrum-review-revision/1` hashes an item's content. The
lineage complements these; it does not replace them.

## Decision

A separate append-only workspace file **`lineage.jsonl`** (format
`ferrum-lineage/1`, workspace v3), one JSON object per revision event, holding
a **full content snapshot** of the item at that revision plus its
`ferrum-review-revision/1` hash, the actor, the event kind and the volume key.

- Full snapshots, not delta chains: every revision reconstructable on its own.
- A separate file, not embedded in `audit.jsonl`: the lineage is the content
  history, the audit is the command/decision log; the hash links them.
- Compaction rewrites the file keeping review-boundary revisions and the last
  K per item, and appends a `compacted` marker (never a silent drop, L37).
- Mask voxels are excluded; their delta storage is a follow-up decision.

## Alternatives considered

- **Per-item files** (`lineage/<id>.jsonl`): many small files, harder atomic
  compaction and export; the single append-only file matches the audit log.
- **Delta chains**: smaller for large items, but a revision needs its chain;
  overkill for byte-sized annotations and metadata, and fragile. Right for the
  later mask lineage, not here.
- **Embed in `audit.jsonl`**: mixes content history with the command log and
  bloats every audit read; the two have different readers and lifecycles.

## Consequences

- `ferrum-domain` gains the entry/snapshot types; `ferrum-io` the
  read/append/compact; `ferrum-app` the recording/restore use cases (one
  implementation for desktop, agent and host).
- Workspace v3 readers accept v2 (no lineage). The identifier scan covers the
  new file and its export.
- Growth is bounded by operator compaction; the load/query latencies are
  measured by a benchmark before the numbers are fixed (L13).
- The mask-lineage follow-up will need its own delta decision; this ADR does
  not prejudge it.