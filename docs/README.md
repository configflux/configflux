# ConfigFlux Documentation

Status: guide

Every ConfigFlux guide, contract and reference, grouped by what you want to do,
with one line on what each covers.

## Getting started

- [ConfigFlux Canonical Worked Example](canonical-worked-example.md) — a
  reference model taken from CUE source to a resolved, byte-reproducible
  configuration, as a transcript replayed against the real binaries.
- [Starting from Scratch: Modeling Your Domain with ConfigFlux](getting-started-new-domain.md) —
  author a model of your own product domain in CUE, from the first chunk to a
  resolved configuration.
- [ConfigFlux FAQ](faq.md) — the questions evaluators ask most: determinism,
  tested scale, CUE, service integration and licensing.
- [ConfigFlux Compared to Adjacent Tools](comparisons.md) — where the job of
  ConfigFlux ends and Helm, Kustomize, CUE, Nix and classical product-line
  tools begin.

## Model and language

- [ConfigFlux Canonical Model Specification](model-spec.md) — the data model
  from 150% authoring data to runtime state: layers, identities, hashes and
  lifecycle transitions.
- [ConfigFlux PLM Pipeline (150% -> 100% -> Consumable Outputs)](plm-approach.md) —
  how a product family is modelled once, one product selected from it, and
  auditable outputs emitted for build time or runtime.
- [Promotion lineage-link convention](promotion-lineage-convention.md) — how a
  commit that promotes a unit-scoped override to the base value records the
  override it came from and the owner who approved it.
- [Importing UVL Feature Models](uvl-import-guide.md) — turn a Boolean-level
  UVL feature model into a model chunk, and what the import refuses.

## Compile/link/verify

- [ConfigFlux Architecture](design.md) — the compiler, constraint solver and
  resolution pipeline: CUE authoring, compiled models, selection, scoped
  resolution and runtime handoff.
- [ConfigFlux Interface Contracts (V1 RC Freeze)](interface-contracts.md) — the
  frozen v1 compiler, loader and runtime API envelopes, diagnostic codes and
  hash semantics.
- [Interpreter CLI Product Contract v1 (Frozen)](interpreter-cli-contract.md) —
  the interpreter's commands for selecting, resolving and exporting a compiled
  model.
- [ConfigFlux Software BOM Schema (V1 RC Freeze)](software-bom-schema.md) — the
  software bill of materials payload, its canonical hash and its validation
  rules.
- [CMake and Build System Integration Guide](cmake-integration-guide.md) —
  consume the generated C++ artifacts from CMake, Make or a CI script.

## Runtime CLI and protocol

- [ConfigFlux Service Integration Guide](service-integration-guide.md) — how a
  service in any language consumes a resolved configuration: a snapshot read at
  startup, a validated session over the runtime CLI, or the C ABI in process.
- [Runtime CLI Product Contract v1 (Frozen)](runtime-cli-contract.md) — every
  runtime command with a worked request and response, and the transport and
  exit-code rules.
- [Runtime API and CLI Contract v2 (Frozen)](runtime-v2-contract.md) — dirty
  writes, commit and rollback, auto-reset, sync and events, with a worked
  example for each operation.
- [Runtime v2 State Machine Specification](runtime-v2-state-machine.md) — the
  runtime state model, its invariants and the transition each operation makes.
- [Runtime v2 Hash-Tree and Delta Commit Protocol (Frozen)](runtime-v2-hash-delta-protocol.md) —
  path-granular hashing and the delta manifests behind commits and sync.
- [Runtime v2 Sync and Telemetry Transport Contract (MQTT First)](runtime-v2-sync-transport.md) —
  the pluggable sync and telemetry transport, with MQTT as its first binding.
- [Snapshot durability guide for integrators](runtime-v2-persistence.md) — keep
  a committed configuration across a crash or restart by storing the snapshot
  the runtime returns.
- [Runtime v2 Operations Runbook (Operator + SDK)](runtime-v2-operations-runbook.md) —
  day-2 procedures: commissioning, backend sync, audit sinks and failure
  triage.
- [Runtime Use-Case Matrix (RUN-001..RUN-032)](runtime-run-matrix.md) — every
  runtime use case, its expected result and the test that covers it.

## SDKs

- [Runtime C ABI (v2.1)](runtime-c-abi.md) — the stable C ABI for running the
  runtime in process, and how to obtain and link the library.
- [C++ Engineering Standards](cpp-engineering-standards.md) — the rules the
  first-party C++ SDK code follows: language baseline, API design, embedded
  constraints and verification.
- [ROS2 Integration Guidelines (Bazel + Colcon)](ros2-bazel-colcon-guidelines.md) —
  how the ROS 2 wrapper is built and tested with colcon, including against the
  SDK tarball of a release.

## Release and security

- [ConfigFlux toolchain container image](toolchain-image.md) — run the four
  command-line tools from a signed container image, and verify the image
  before you use it.
- [Runtime v2 Security Envelope and External Auth Integration Points](runtime-v2-security-envelope.md) —
  TLS, external authentication and authorization hooks, and failure behaviour
  for the runtime's remote channels.

## Reference

- [ConfigFlux Glossary](glossary.md) — the vocabulary used across ConfigFlux and
  its documentation, in pipeline order.
- [Diagnostic Codes](diagnostics.md) — every diagnostic code the compiler,
  interpreter and runtime can emit, with its cause and remedy.
- [ConfigFlux — Solver Performance](benchmarks/public-benchmark.md) — measured
  solver query latency on two public feature-model benchmarks.
