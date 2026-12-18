# Bridge V2 — Module X Consolidated Application Design

Status: CONSERVATIVE DOCUMENTATION HANDOVER — source obligations retained; exhaustive semantic acceptance remains open. Architecture decisions remain approved as in their sources. No implementation, native POC, live rule activation or V1 modification authorized.

## 1. Source and authority
22 subsections, 23 source versions. The package preserves every source byte available, with SHA-256 and Drive IDs in the inventory. X.3 has two versions: the later version is the working baseline (Library copy matching Drive listing size); earlier version retained, not declared superseded without authority confirmation. Original source files remain authoritative. This document is a navigation and consolidation layer, not a replacement for source obligations. Original identifiers are qualified by subsection and version, never renumbered. Module I–IX and VCP remain inherited; their full audit is outside this Module X pass.

## 2. DIR01–DIR10
| ID | Binding direction |
|---|---|
| DIR01 | Personal application only |
| DIR02 | Greenfield V2 |
| DIR03 | No V1 repair or upgrade |
| DIR04 | Selective Codex/AGY communication and chat management reuse |
| DIR05 | No backward compatibility |
| DIR06 | No V1 data migration |
| DIR07 | X.20 restricted reuse scope |
| DIR08 | Minimum implementation; KISS/YAGNI |
| DIR09 | No enterprise infrastructure |
| DIR10 | Preserve quality and governance |

## 3. Minimum unified architecture
Rust modular monolith, Windows 11 x64 desktop UI, native-specific Codex and AGY adapters, SQLite and local evidence files, Git and workspace boundary. Portable-first manual update; native runtime reuse; no V1 runtime dependency. Physical crate/process/UI framework choices unresolved. Six logical responsibility groups (X.22 UG01–UG06) are not deployment units.

| Group | Responsibility | Source subsections |
|---|---|---|
| UG01 | Presentation and human interaction | X.11–13 |
| UG02 | Lifecycle, workflow, governance, execution, ownership and budget | X.1–3, X.5–6, X.9–11, X.13, X.17–18 |
| UG03 | Native integration and session management | X.4–5, X.18, X.20 |
| UG04 | Workspace, Git, VCP | X.7, X.17–18 |
| UG05 | Durable state, configuration, evidence | X.8, X.14–15, X.18 |
| UG06 | Events, diagnostics, resource, security and recovery support | X.10, X.15–18 |
| Cross-cutting | Release and verification, no separate runtime engine | X.19, X.21–22 |

## 4. Unified mechanism map
The following are responsibility-level consolidation mappings, not proof that all rules are equivalent. Preserve original source contracts.

| Mechanism | Sources | Consolidation boundary |
|---|---|---|
| UM01 Governance | X.1–2, X.6, X.9, X.13, X.17 | One authority evaluation; user product, Codex technical, bounded delegation |
| UM02 Eligibility | X.6, X.9, X.13, X.17–18 | Combine gates, not authorization grants |
| UM03 Ownership | X.5–7, X.13, X.18 | Single conflicting writer; unknown retains ownership |
| UM04 Budget | X.5–6, X.9, X.16, X.18 | Shared 5/5/3/3/2; no parallel recovery budget |
| UM05 State transitions | X.3, X.6, X.8–10 | Separate workflow, operation, attempt and control states |
| UM06 Connection | X.4–5, X.18, X.20 | Reconnect does not imply operation retry |
| UM07 Session lifecycle | X.5, X.16, X.18 | Slot distinct from session; Flexible clearing mandatory |
| UM08 Reconciliation | X.6, X.8, X.18 | Durable intent, no blind replay, no timeout release |
| UM09 Context | X.5, X.9, X.16, X.18 | Reuse and minimal reconstruction, preserve obligations |
| UM10 Persistence | X.3, X.8, X.14, X.18 | SQLite recorded state; no cross-system atomicity claim |
| UM11 Evidence | X.8, X.15, X.17–18, X.21 | Evidence provenance; logs not authority |
| UM12 Events | X.4, X.6, X.10, X.12 | Bounded event delivery; critical events preserved |
| UM13 Human control | X.11–13, X.17–18 | Pause/cancel persisted; request not termination |
| UM14 Resource evaluation | X.5, X.10, X.15–16 | Deterministic measurement; thresholds uncalibrated |
| UM15 Configuration | X.3, X.14, X.19 | Validated effective revision, no governance override |
| UM16 Diagnostics | X.10, X.15–18 | Structured bounded logs, no second state store |
| UM17 Workspace | X.7, X.17–18 | Stable identity and validated scope |
| UM18 VCP | X.7, X.9, X.17–18, X.21 | No AI direct stage/commit; no destructive automatic rollback |
| UM19 Verification | X.21–22 and all FV sources | Preserve IDs; actual native evidence; independent review |
| UM20 Release acceptance | X.19, X.21–22 | Evidence-based gates, not smoke test alone |

## 5. Execution and safety invariants
User product authority and Codex chief technical authority remain separate. Rust evaluates deterministic constraints, does not create authority. Effective authorization is the intersection of governance, delegated scope, workspace, verified native permissions and OS constraints. Eligibility is not authorization. Persist durable intent before dispatch; failure blocks dispatch. Native acknowledgement is not verified completion. Unknown execution retains ownership; reconcile before retry or release. Manual pause/cancel/revocation and security obligations survive restart. Independent verification and mandatory Codex final review remain. Preserve user changes and verified code; no destructive automatic rollback. Five logical slots do not require five live sessions. Flexible working context must be cleared after each safely completed assignment and evidence preservation; clearing does not erase participation history or prove independent review eligibility. Native reset semantics remain unverified.

## 6. Consistency findings and open issues
| Finding | Evidence | Disposition |
|---|---|---|
| C01 X.3 duplicate version | Two Drive IDs, distinct sizes and content; full diff included | Later working baseline only; confirm canonical version before integration |
| C02 Broad early V1 reuse vs restricted later scope | X.1 AAP-R042, X1-D10; X.2 X2-D20 and CBA-TU10–23; X.20 and DIR04–07 | Later approved DIR limits V1 reuse to native communication/chat. Keep early IDs, mark out-of-scope V1 reuse investigations as scope-limited, not resolved |
| C03 Logical layers vs physical components | X1-D04, X.2 twenty boundaries, X.22 UG01–06 | Complementary views; do not instantiate separate modules per boundary |
| C04 Persistent initialization vs lazy sessions | X.3 PAI01–12, X3-D10; X.5 and UNI-R031–033 | Initialize logical slots; native sessions only as eligible. Actual native startup behavior unverified |
| C05 Flexible clearing absent from concise unified summary | X.5 explicit mandatory clearing; X.22 session reuse | Preserve X.5 special policy; no blanket reuse override |
| C06 Native protocol assumptions | X.1, X.4, X.20, X.21 | App Server/ACP are intended, not proven; verify actual capability before dependent design |
| C07 Resource thresholds vs safety | X.16, X.17, X.18, X.22 | Calibration candidates only; safety/persistence/verification take precedence |
| C08 Recorded vs actual state | X.6, X.8, X.10, X.18 | SQLite records coordination; native evidence establishes external behavior; logs diagnostic |
| C09 Approval vs implementation | X.21–22 | Research approval grants no implementation permission |

These are targeted conceptual checks, not an exhaustive pairwise semantic audit. No new governance rule is activated. Any unresolved contradiction requires existing authority resolution, not silent edits.

## 7. Dependency and technical investigation order
Inventory and semantic audit → read-only restricted V1 inspection and actual native capability investigation (separate authorization) → physical architecture and state/adapter design → governance/execution/security/recovery design → UI/operational design → verification/release planning → readiness review. No implementation until explicitly authorized. Native capability unknowns, Windows path/security enforcement, SQLite schema and recovery, credential protection, UI framework, process/IPC, resource calibration and packaging remain open. Preserve all original TU IDs and group by X.22 TUG01–22; grouping is not resolution.

## 8. Catalog and verification handling
The TSV traceability matrix contains mechanically extracted ID-bearing table/list entries with source, line, section and original text. It includes supplementary catalogs. Counts are extracted rows, not unique semantic requirements. Prose obligations remain in full source archive; automated extraction is not proof of full semantic coverage. Exact-text duplicate candidates are separately indexed; no semantic merge or retirement is authorized. FV remain NOT_EXECUTED; TU remain UNRESOLVED/UNVERIFIED. A mock does not prove native capabilities. No release accepted.

## 9. Catalog inventory (working baseline)

| Category | Extracted rows |
|---|---:|
| Supplementary | 2008 |
| Policy | 842 |
| Rule | 2007 |
| FV | 1572 |
| TU | 857 |
| AD | 925 |

Total: 8211 baseline rows; 598 earlier X.3 rows retained separately. 189 exact-text duplicate candidate groups.

X.3 identifier comparison: later 612, earlier 598; later-only 14, earlier-only 0; 178 shared IDs have differing extracted text. These differences may be formatting or substantive; review before canonical selection.

## 10. Handover gates
Source inventory complete; source snapshots retained; mechanical catalog indexing complete; targeted mechanism mapping complete; full semantic deduplication and traceability audit pending; X.3 canonical version pending; Hydrogen documentation integration pending; technical design not started; implementation not authorized.

## 11. Package navigation
- `10.00-source-inventory.tsv`: source IDs, bytes, SHA-256.
- `10.00-requirement-traceability.tsv`: extracted original IDs and text.
- `10.00-exact-duplicate-candidates.md`: candidates only.
- `10.00-x3-version-diff.txt`: complete line diff.
- `sources/`: all 23 source snapshots, preserving both X.3 versions.
