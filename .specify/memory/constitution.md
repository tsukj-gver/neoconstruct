# neoconstruct Constitution

This constitution governs how neoconstruct is specified, designed, reviewed, changed, and verified.
It derives from the norms in `docs/architecture.md`, `docs/design/*`, `docs/acceptance-criteria.md`,
and `docs/testing.md`. If this file and a normative project document conflict, stop and reconcile
them through the amendment procedure before implementing.

## Core Principles

### I. Specification and Single Source of Truth

Every behavior change starts from an explicit, observable contract. Public signatures, input values,
parse/build semantics, return shapes, and error classes are specified in `docs/api/` and
`docs/acceptance-criteria.md`; architecture decisions are specified in `docs/architecture.md` and
`docs/design/*`. Code, tests, plans, and explanations derive from those specifications rather than
redefining them.

Each constructor fact has one authoritative declaration in `ConstructorSpec`; metadata is derived at
construction time; semantic decisions are exhaustive or derived from the spec. No second handwritten
mirror, test-only production seam, or undocumented parallel API is allowed. If the specification is
incomplete or wrong, fix the specification first, then re-derive plan, tasks, tests, and code.
Rationale: drift between code, tests, docs, and agent assumptions caused rework and invisible
incompatibilities.

### II. Ownership and Memory Safety (NON-NEGOTIABLE)

Python values retained beyond a call are owned references; borrowed references stay within the call
stack. Slots are owned; the `Context` owned slots are the single authority and visible mappings are
read-only projections. A plan must not keep user classes alive through strong references: handles use
weak references or entry tokens and nested types resolve through the resolver, or the cycle is covered
by an explicit GC protocol. Compile-time checks must reject unsafe declaration shapes rather than
letting invalid lifetimes reach runtime.

Any input bytes, malformed values, or user callbacks must fail as documented construct errors or host
exceptions; they must not cause panics, out-of-bounds access, use-after-free, or silent data loss.
Rationale: memory safety and authoritative state are correctness requirements, not performance
options.

### III. Contract-Driven Testing (TDD)

For new behavior or bug fixes, define the contract and write an independently testable test first;
watch it fail for the intended missing behavior, implement only enough to pass, then refactor while
keeping all behavior tests green. Tests assert observable behavior, not implementation shape or mock
calls. Tests that cannot fail when the contract is violated do not count as coverage.

For behavior-preserving refactoring or dead-code removal, first confirm or add characterization and
regression tests that lock the existing contract; then make small, independently verifiable changes.
Do not invent a fake red test for a structural change, and never weaken, delete, or rewrite a test
merely to make the current implementation pass. A contract change requires an explicit specification/
acceptance update with recorded rationale. Independent review must check test strength and failed
baseline, not just a green suite. Rationale: executable expectations are the mechanism that forces
interface-first design and prevents implementation-shaped tests.

### IV. Simplicity, Boundaries, and Dependency Direction

The layered responsibilities (L1–L7) and their allowed dependency directions are binding. A lower
layer does not import an upper layer's types merely for convenience; shared pure values have a single
neutral owner. Shared vocabulary, plans, and descriptors follow the ownership and dependency table in
`docs/architecture.md` and the simplification baseline. Removing an accidental reverse dependency must
be justified by a concrete change/value case, not by a desire for a perfectly pure diagram.

Abstractions must pay for themselves through reuse, isolation of a dangerous boundary, or a clear
reduction in understanding cost. Single-use forwarding helpers, duplicate variants, dead or test-only
production APIs, and speculative extension points are defects. Do not optimize or split for line-count
targets; reduce real duplication/cycles or leave the code alone. Every new abstraction, layer, public
interface, feature flag, or gate must name the concrete problem it solves and the cost it adds.
Rationale: unneeded structure caused the code-size growth and cross-layer churn this project must
reverse.

### V. Compatibility and Evidence-Based Quality

Public Python API, wire format behavior, and documented error classes remain compatible unless a
versioned compatibility decision explicitly says otherwise. Differences from the reference
implementation are recorded in `docs/limitations.md` or the compatibility documentation, not merely
observed by tests. Performance claims require measurements on a defined workload/environment with
an explicit baseline and threshold; a single run, a subset of points, or "recorded cost" is not proof
of no regression. Security, GC/weakref behavior, error propagation, and public behavior require
executable evidence or an explicitly recorded manual review; a ticket/status line cannot declare a
quality property satisfied. Rationale: users depend on behavior and performance, and unverified
claims shift risk downstream.

## Additional Constraints

- Runtime: CPython 3.10–3.13, non-abi3 PyO3 0.22 series, Cargo/maturin wheels; an ABI or supported-Python
  change requires an explicit architecture decision.
- Error taxonomy is DataMismatch / Program / Control / Host / User. User callbacks pass through the
  single `call_user` boundary; BaseException is not wrapped, ordinary exceptions retain their cause,
  and error classification must not rely on message substrings.
- `docs/` is for long-lived public contracts and user/contributor documentation. Local plans, task
  records, scratch evidence, and agent reports live under `.dsh/` and are never added to public docs or
  commit messages. Public docs and code comments state current facts, not local process history.

## Development Workflow

1. **Constitution once per project.** Amendments are recorded in this file and follow the Governance rules.
2. **Specify before building.** New features, behavior changes, and non-trivial architectural decisions
   use the Spec Kit SDD workflow: clarify intent and observable acceptance criteria, then plan/tasks,
   then implementation and convergence. Bug fixes use the Spec Kit bugfix flow or a minimal failing-test-first
   TDD flow. Purely internal refactors use an engineering plan grounded in existing specs; do not invent
   user stories or call an internal task list a specification.
3. **Bound work before dispatch.** Every work item states its problem/value, in-scope and out-of-scope
   behavior/files/interfaces, acceptance evidence (including TDD/characterization strategy), risks,
   rollback/stop conditions, and roles. One independently verifiable item is in flight at a time; new
   findings become backlog items or require re-planning, never silent scope expansion.
4. **Verify before merging.** Run the relevant tests, gates, and review level from the repository's
   review policy. The author never approves their own change; for cross-layer/high-risk changes use the
   required independent reviewers. Tests/gates and implementation are accepted together; a green local
   subset is not acceptance. Preserve test count/coverage unless a contract change justifies it.
5. **Keep the design sources truthful.** Update `docs/architecture-evidence.md`, as-built/design
   references, and relevant API/compatibility docs in the same change when facts change. Every completed
   task records actual scope versus forecast, unresolved debt, and the next verified outcome. Do not
   carry out follow-up phases merely because a plan listed them; each needs a value/cost case.

## Governance

This constitution supersedes conflicting local practices; normative project specifications (architecture
DEC/FR/AC and API documentation) remain the detailed contract and must be consistent with it. Any
change that alters a principle, public contract, safety invariant, dependency rule, or quality gate
requires a written proposal, impact review, and an updated version per semantic versioning: MAJOR for
incompatible principle/contract changes, MINOR for new or materially expanded governance, PATCH for
clarifications. Amendments include the rationale, migration plan, and date; review compliance during
every change and at every phase exit. Any unimplemented or unimplemented-verification item is documented
as open debt rather than claimed done. Reasonable exceptions are narrow, recorded with owner/expiry,
and must not silently become the new baseline.

**Version**: 1.0.0 | **Ratified**: 2026-12-26 | **Last Amended**: 2026-12-26
