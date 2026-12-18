# V — Context Management

**Trạng thái:** Approved **14/14 tiểu mục** (`V.1`–`V.14`).  
**Nguồn gốc:** Tổng hợp từ 14 tài liệu nghiên cứu đã duyệt tại `C:\Users\ADMIN\Downloads\05.01-*.md`..`05.14-*.md` (tài liệu gốc giữ nguyên vai trò nguồn chuẩn chi tiết cho mọi catalog, schema, policy, mandatory rule, gate, outcome và functional verification requirement).  
**Phạm vi tài liệu:** Tài liệu nghiên cứu đã tổng hợp, **không phải** đặc tả implementation cuối cùng hay quyền sửa source code. Theo định hướng ứng dụng desktop **cá nhân** (KISS, YAGNI, Practical-first), Context Management tích hợp trực tiếp vào **Central Lifecycle Coordinator** của Bridge bằng Rust tất định — **không** tạo Context Scheduler độc lập, **không** nhân đôi lifecycle state machine, **không** tạo Context Manager AI Agent riêng, **không** dựng enterprise memory infrastructure hay vector database thừa.

---

## 1. Mục lục 14 tiểu mục (`V.1` – `V.14`)

| Tiểu mục | Chủ đề | Tóm tắt quyết định & cơ chế cốt lõi | Nguồn gốc (`C:\Users\ADMIN\Downloads\`) |
|---|---|---|---|
| **V.1** | Context Management Architecture | Kiến trúc logic gắn chặt Lifecycle; tách storage domains; role-aware delivery; authority & versioning; không nhân đôi authoritative state. | `05.01-context-management-architecture.md` |
| **V.2** | Context Classification & Hierarchy | Phân loại đa chiều, logical record schema, resolution, code preservation bindings, reclassification có kiểm soát. | `05.02-context-classification-hierarchy.md` |
| **V.3** | Context Ownership & Authority | Phân quyền sở hữu ngữ cảnh; thao tác & thẩm quyền; promotion có kiểm soát; structured response ingestion; giải quyết xung đột. | `05.03-context-ownership-authority.md` |
| **V.4** | Project Knowledge Management | Tri thức dự án tăng dần (`incremental project knowledge`); phân loại nguồn; record schema & quan hệ; lifecycle cập nhật & bootstrap. | `05.04-project-knowledge-management.md` |
| **V.5** | Workflow & Task Context | Ngữ cảnh workflow/task; dependency transfer; assignment context; revision continuity; replanning & version binding. | `05.05-workflow-task-context.md` |
| **V.6** | Agent Session & Memory Management | Registry & lifecycle phiên; tái sử dụng & liên tục phiên native; context pressure; bảo trì (`/clear`, `compact`); slot policies (fixed Neon/Hydrogen/Carbon + flexible). | `05.06-agent-session-memory-management.md` |
| **V.7** | Context Retrieval & Selection | Truy xuất & chọn lọc ngữ cảnh tối thiểu đủ dùng (`minimum sufficient context`); adaptive depth; on-demand retrieval; continuity, indexing & cache cục bộ. | `05.07-context-retrieval-selection.md` |
| **V.8** | Context Assembly & Prompt Injection | Cấu trúc prompt sections; preparation levels & templates; assembly modes; **reference-first delivery**; runtime injection. | `05.08-context-assembly-prompt-injection.md` |
| **V.9** | Context Budget & Optimization | Đánh giá sức chứa; phân bổ thích ứng; bảo vệ ngữ cảnh ưu tiên/bắt buộc; phương pháp tối ưu; liên kết native session pressure & routing. | `05.09-context-budget-optimization.md` |
| **V.10** | Context Compression & Summarization | Nén & tóm tắt có điều kiện (`conditional context compression`); domains, triggers, decision factors; preservation fields bảo toàn thông tin bắt buộc. | `05.10-context-compression-summarization.md` |
| **V.11** | Context Handoff & Transfer | Chuyển giao ngữ cảnh có kiểm soát (`CHT01–16`, `HTR01–10`, `HPF01–20`, `HFM01–06`); role-aware transfer; giữ nguyên participation & budget. | `05.11-context-handoff-transfer.md` |
| **V.12** | Context Consistency & Invalidation | Tính nhất quán & vô hiệu hóa nhắm mục tiêu (`targeted context invalidation`); phát hiện sai lệch phiên bản/artifact; quy tắc bắt buộc. | `05.12-context-consistency-invalidation.md` |
| **V.13** | Context Persistence & Recovery | Lưu trữ bền vững, thủ tục phục hồi đối chiếu (`reconciled recovery`), backup/restore, xử lý lỗi không blind replay. | `05.13-context-persistence-recovery.md` |
| **V.14** | Unified Context Coordination | Điều phối ngữ cảnh hợp nhất gắn với vòng đời (`V.14`): coordination domains, triggers, unified lifecycle, actions, preparation & delivery. | `05.14-unified-context-coordination.md` |

---

## 2. Bất biến kiến trúc bắt buộc (24 Invariants)

1. **Deterministic-first Rust coordination**; tích hợp vào Lifecycle (`Lifecycle-integrated Context Management`).
2. **Không** có Context Scheduler độc lập; **không** nhân đôi lifecycle state machine; **không** có Context Manager AI Agent riêng; **không** nhân đôi authoritative state.
3. **Minimum sufficient context**; bảo toàn ngữ cảnh bắt buộc và thiết yếu; **role-aware context selection**.
4. Thực thi nghiêm **Context authority and validity enforcement** — Context Management **không** tự ý sửa đổi approved requirements, task specifications, acceptance criteria, routing decisions hay authorization.
5. Bảo toàn **persistent native session references** (Codex thread & AGY session IDs); không tự động thay thế phiên ngoài chính sách đã duyệt.
6. **Adaptive context budget management**; **conditional context compression**; **controlled context handoff**.
7. **Independent verification context** (bảo toàn ngữ cảnh kiểm định độc lập); **incremental project knowledge**; **targeted context invalidation**.
8. **Durable persistence and reconciled recovery**; bảo toàn authorization, budget và participation history.
9. **Single Writer** và **Sequential Agent Execution**; **không** blind replay; **không** tự động rollback source; **không** mặc nhiên coi việc đã gửi ngữ cảnh là agent đã hiểu (`comprehension`).

---

## 3. Tích hợp Verified Incremental Code Preservation Policy (VCP)

- Context Management cung cấp đầy đủ **candidate references**, **acceptance decisions**, **verification evidence**, **source versions** và **authorization** cho **Bridge VCP handler** thực hiện scoped staging và local commit sau khi đạt đủ 12 cổng.
- **Không** cho phép Executor tự nghiệm thu hoặc tự commit; bảo toàn thay đổi của user và đối chiếu thao tác bảo toàn bị gián đoạn; cấm `push`/`pull` và mọi Git mutation trái phép.
- Giữ nguyên ghi chú migration: `AGENTS.md` / `ANTIGRAVITY.md` hiện hành giao local commit cho Codex; kiến trúc V2 chuyển sang Bridge khi triển khai được duyệt (không sửa file rule live trong đợt tài liệu này).

---

## 4. Truy xuất nguồn gốc (Source Traceability & SHA-256)

| File nguồn (`C:\Users\ADMIN\Downloads\`) | Kích thước (bytes) | SHA-256 |
|---|---:|---|
| `05.01-context-management-architecture.md` | 10,600 | `893944C18893E2229C0A4E41DD43AA922585D2ECA3F7B8A972D63E3FA839F092` |
| `05.02-context-classification-hierarchy.md` | 11,588 | `63D4F5DD93EE1F5E9823ABD602F3A69A2ED7ABEFB84523EF22211D938F84EE55` |
| `05.03-context-ownership-authority.md` | 14,429 | `88A1536C63888B55D5C873E1B6B2514D1ACC1C0214CD162FE744301E3570E86` |
| `05.04-project-knowledge-management.md` | 17,536 | `3089CCB2221D15AA9D2010915B6B2514D1ACC1C0214CD162FE744301E3570E86` |
| `05.05-workflow-task-context.md` | 14,929 | `6CD1C7F65308321F02DA45EC0A96BE37F61DE413A7A75D0EB2CD3568BBE7EE33` |
| `05.06-agent-session-memory-management.md` | 14,282 | `ECD312981BE23A12B2516AE32CF14514FA6E77B7F75AEB20674560D821297A04` |
| `05.07-context-retrieval-selection.md` | 13,554 | `3BDAA5ADD206CE369D171D1709670267DFCDC3989F6EB5EB9548D1FADB0116F7` |
| `05.08-context-assembly-prompt-injection.md` | 14,805 | `A941AD76B17E26615061344187F59242EA4B7A4E648B240CD5392A58EA89A93E` |
| `05.09-context-budget-optimization.md` | 14,246 | `9F6C8D2BDC32675585AC7CC058439324B7CD0D12E9CAACB794B6E091427CDBD1` |
| `05.10-context-compression-summarization.md` | 15,376 | `59DCB7AEC6EE93511EEC84BB3E8FB93783908E137CD5352CD1E5611C75C4E8DB` |
| `05.11-context-handoff-transfer.md` | 14,554 | `91598A8D9F475BB2C1C93A2370B1ADECD0D42ED2B5746933C354ED8DCEF1AFA2` |
| `05.12-context-consistency-invalidation.md` | 16,602 | `01A400FFDF9905D378A8A4402F61DA7A4A84B517B2149FB0B16295F962ADB7DE` |
| `05.13-context-persistence-recovery.md` | 15,779 | `F334A928F00012916264225AEECBFBCE0AFFA61B610B0A957F2391875242A552` |
| `05.14-unified-context-coordination.md` | 18,643 | `8C46EA38665D1262DCCBDEDF981F07E1EF326520DB2F00084FF2F0931BEF46AD` |
