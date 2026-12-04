# ConfigFlux PLM Pipeline (150% -> 100% -> Consumable Outputs)

Status: guide

This document defines how ConfigFlux supports software product line engineering:
model many possible products (150%), select one concrete product context, and emit
auditable outputs (100%) for build-time or runtime consumption.

## Core Product Framing
- ConfigFlux is a Configuration Compiler, not a code compiler.
- Wrappers (for example C++ or ROS2) are integration layers, not the product core.
- The core product is:
  - model ingestion + constraint validation
  - deterministic 150% -> 100% resolution
  - outputs users can consume in build systems, commissioning, and runtime engines

## Two Usage Modes

### 1) Build-Time (Early Binding)
Use when teams compile code with product-specific values/artifacts.
- Input: product model + context/scope.
- Output examples:
  - generated headers (`config.hpp`)
  - macro definitions or compile-time constants
  - selected artifact references for packaging/linking

### 2) Commissioning / Production (Late Binding)
Use when technicians choose concrete product options during manufacturing/commissioning.
- This happens after the compiler stage as a separate application/stage.
- Typical execution locations: CI target-selection stage or technician PC tool.
- Selection UI/process applies model constraints and prunes invalid options.
- Example: selecting water cooling removes air-cooling-only options and incompatible parts.
- Final selection is resolved into a concrete 100% package for deployment.

## 100% Output Contract
A resolved product output must be auditable and consumable. It includes:
- Parameter configuration values.
- Artifact/blob references (files, libraries, images, other resources).
- Metadata required for traceability and compliance.
- Software BOM output that captures exactly what was selected/resolved.

Target runtime consumption direction (deferred implementation):
- A low-resource target daemon acts as the central configuration source.
- It loads resolved outputs and exposes CRUD operations to client systems.
- CRUD scope includes parameters, artifact references, and metadata.
- Write operations are validated against the compiled configuration model.
- Persistence across reboot is required; local-dirty state is tracked for later sync/promote flows.

## Pipeline
```mermaid
flowchart LR
  subgraph Authoring
    chunks["Distributed config chunks"]
  end

  subgraph Compiler["Configuration Compiler application"]
    ingest["Parse + Merge 150% model"]
    verify["Link + Verify constraints"]
    compile_out["Emit compiled model artifacts"]
  end

  subgraph Loader["Model Parser/Loader application"]
    load_model["Load compiled model"]
    guided_select["Guided constrained selection"]
    resolve["Resolve 100% for context + scope"]
  end

  subgraph Outputs
    buildout["Build-time outputs\n(headers/macros)"]
    runtimeout["Runtime outputs\n(parameters + artifacts)"]
    sbom["Software BOM\n(audit)"]
  end

  chunks --> ingest --> verify --> compile_out --> load_model --> guided_select --> resolve
  resolve --> buildout
  resolve --> runtimeout
  resolve --> sbom
```

## Implementation Snapshot (Current)
- Shipped:
  - CUE-exported JSON chunk ingestion/merge.
  - Link/verify checks (including dependency and condition checks).
  - Scoped and full in-memory resolution APIs.
  - Artifact references in schema and artifact parameter validation.
  - Incremental IR chunk/index emission and integrity verification.
  - Frozen CLI contracts for the interpreter and the runtime:
    [`docs/interpreter-cli-contract.md`](interpreter-cli-contract.md),
    [`docs/runtime-cli-contract.md`](runtime-cli-contract.md) and
    [`docs/runtime-v2-contract.md`](runtime-v2-contract.md).
  - The Model Parser/Loader application, shipped as the interpreter, and the
    commissioning selection flow it serves: `open`, `init-selection-state`,
    `options`, `select`, `explain` and `resolve`
    ([`docs/interpreter-cli-contract.md`](interpreter-cli-contract.md)).
  - A build-time generator: `export-resolved` with profile
    `cpp_early_binding_v1` writes `config.hpp` and `config_build_flags.cmake`
    ([`docs/cmake-integration-guide.md`](cmake-integration-guide.md)).
  - A software BOM emitter: `export-software-bom`
    ([`docs/software-bom-schema.md`](software-bom-schema.md)).
  - A runtime that serves and changes parameter values in a session, as a
    command-line tool and as a C ABI library
    ([`docs/runtime-v2-contract.md`](runtime-v2-contract.md),
    [`docs/runtime-c-abi.md`](runtime-c-abi.md)).
- Not shipped:
  - Generator backends other than the C++ early-binding one (no manifest or
    config-DB generator).
  - A resident runtime daemon. The runtime keeps no state between processes; a
    caller stores the `runtime_snapshot` and passes it back
    ([`docs/runtime-v2-persistence.md`](runtime-v2-persistence.md)).

## Documentation Next Steps
1) Lock a canonical output schema for 100% outputs and software BOM.
2) Define commissioning selection contract and constrained-choice behavior.
3) Define build-time generator contracts (`config.hpp`, macros, build flags).
4) Define target runtime daemon contract (loader, CRUD boundary, sync/promotion extension points).

Reference:
- Cross-application contract baseline is maintained in [`docs/interface-contracts.md`](interface-contracts.md).
- Canonical end-to-end data model is maintained in [`docs/model-spec.md`](model-spec.md).
- Canonical software BOM schema is maintained in [`docs/software-bom-schema.md`](software-bom-schema.md).
- Canonical end-to-end worked example is maintained in [`docs/canonical-worked-example.md`](canonical-worked-example.md).
