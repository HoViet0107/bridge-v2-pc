# VIII — Autonomous Execution (Option C: Unified Specification)

**Trạng thái nghiên cứu:** APPROVED — **18/18 tiểu mục (`VIII.1`–`VIII.18`)**, phương án **Option C** (`Bounded Adaptive State-driven Unified Autonomous Execution Coordination`), xác nhận ngày 2026-12-10.  
**Nguồn chuẩn:** Tổng hợp từ 18 tài liệu nghiên cứu gốc đã duyệt (`08.01-*.md`..`08.18-*.md`), đặc tả hợp nhất `08.00-autonomous-execution-unified-specification.md` và thanh ghi nguồn ma trận truy xuất `08.00-requirement-traceability-matrix.md`.  
**Ranh giới tài liệu (DOCUMENTATION ONLY):** Đây là đặc tả kiến trúc nghiên cứu hợp nhất cho giai đoạn thiết kế, **không** phải báo cáo audit V1, **không** phải kết quả kiểm thử chức năng hay kiểm chứng runtime, và **không** cấp quyền triển khai mã nguồn hoặc thay đổi Git. Toàn bộ các `TU`/`U*` giữ trạng thái **UNVERIFIED**; toàn bộ `FC`/`V*` là nghĩa vụ kiểm chứng tương lai (không phải kết quả test đã chạy hay bộ benchmark bắt buộc tách riêng cho từng dòng).

---

## 1. Bất biến Kiến trúc & Ranh giới Thẩm quyền Xuyên Học phần (Modules I–VII + VCP + VIII)

1. **Định hướng ứng dụng cá nhân (`DEC-054`, `DEC-055`, `DEC-039`):** Bridge V2 là ứng dụng desktop dùng cho **cá nhân** (không phải sản phẩm enterprise/SaaS/multi-tenant). Ưu tiên KISS, YAGNI, Practical-first, Minimum Sufficient Architecture/Verification và Selective Reuse hạ tầng phù hợp. Các mặt phẳng, miền trạng thái, danh mục ID hay thành phần logic (`AEP`, `ALC`, `AEM-C`, `WAR-C`, `AEL-C`, `ATS-C`, `AAH-C`, `ARS-C`, `APO-C`, `UEC`) là **trách nhiệm logic**, **không** bắt buộc tách microservices, message broker, engine lập lịch thứ hai, database thứ hai, AI manager riêng, benchmark model nội bộ hoặc n8n-style graph editor.
2. **Thẩm quyền (`DA0`–`DA4`, `PH0–PH7`, `08.01`, `08.18`):**
   - **`DA3` — User:** Quyền tối hậu đối với mục tiêu sản phẩm, yêu cầu nghiệp vụ, phạm vi workflow, `Approve`/`Activate`/`Revoke`, chế độ thực thi, mở rộng ngân sách/quyền, `User Acceptance` và quyền phát hành/deploy. Im lặng, vắng mặt hoặc timeout **tuyệt đối không** phải là chấp thuận (`absence ≠ approval`, `silence ≠ consent`).
   - **`DA2` — Codex (`SL01`, phiên `Sol` cố định):** Chief Supervisor nắm quyền quyết định kỹ thuật trong ủy quyền (`CA01–18`), trọng tài xung đột bằng chứng, gợi ý điều kiện phê duyệt (`UAM-P29`), tái lập kế hoạch kỹ thuật có giới hạn và **Codex Final Workflow Review bắt buộc (`DDS-P25`)** trước `COMPLETED`. Giữ nguyên model và reasoning effort người dùng đã chọn; hết quota **không** được chuyển quyền Chief Supervisor sang AGY hoặc tự đổi cấu hình Codex.
   - **`DA0` — Rust Bridge (`Unified Coordinator`):** Sở hữu trạng thái tất định, cổng sẵn sàng (`RL0`–`RL4`), khóa Sequential Execution & Single Writer, kiểm tra giao quyền `Effective Authorization = Project ∩ Workflow ∩ Package ∩ Task ∩ Role ∩ Assignment ∩ Environment` (Deny precedence), lưu quyết định vật chất và ý định thao tác ngoài trước dispatch, và điều phối VCP handler. Không tự suy diễn phán đoán ngữ nghĩa, không tạo mục tiêu sản phẩm, không gọi AI khi kiểm tra tất định đủ đáp ứng.
   - **`DA1` — AGY Agents (`SL02` Neon, `SL03` Hydrogen, `SL04` Carbon, `SL05` Flexible):** Hoạt động trong phạm vi giao việc; không tự tăng quyền qua model, reasoning effort, reset hay chế độ tự chủ; không tự nghiệm thu độc lập công việc của mình; không tự stage/commit.
   - **`DA4` — Prohibited:** Hành vi bị cấm, không thể mở khóa bởi phê duyệt cấp thấp hơn hoặc nội dung file/tool output/prompt bên ngoài (`UEC-87`).
3. **Ngân sách chia sẻ tách biệt (`08.01`–`08.18` & Modules III/IV/VII):**
   - `VIII.12` **không** tạo ngân sách tái lập kế hoạch mới và **kế thừa đầy đủ 5 ngân sách chia sẻ đã phê duyệt trước đó**:
     1. Planning revision budget: `5`.
     2. Shared implementation revision budget: `5` (cộng dồn trên cùng root task/chu kỳ, **không** reset khi đổi agent, đổi model/effort, tách task, khởi động lại, chờ quota hay chuyển giữa các mode).
     3. Dynamic structural replanning budget: `3`.
     4. Transport retry budget: `3` (tách khỏi vòng sửa).
     5. Reassessment budget: `2` (bắt buộc tái đánh giá sau **2 lần sửa tương tự thất bại**).
   - Bảo toàn ngữ nghĩa reservation: *reserve trước dispatch → consume khi xác thực bắt đầu chạy → release chỉ khi xác nhận chưa chạy → giữ reservation nếu kết quả còn `OUTCOME_UNKNOWN` đến khi đối chiếu*.
4. **Thực thi tuần tự & An toàn Runtime (`Sequential Execution` & `Single Writer`):**
   - Thực thi tuần tự (kể cả Codex) là chuẩn nền (`08.01/AEA-R15`, `08.07/ARS-R22`, `08.18/UEC-33`). Kết nối bền vững (`persistent sessions`) hay cô lập thư mục làm việc (`W2`/`W3`) **không** tự động cho phép chạy song song tác động cùng phạm vi.
   - Kết nối ≠ Sẵn sàng; Phản hồi cuối (`final response`) ≠ Idle đã xác nhận / Child processes đã dừng; Ngắt kết nối ≠ Đã dừng; Yêu cầu hủy ≠ Đã hủy; Đợi quyền (`WAITING_PERMISSION`) ≠ Child process đã dừng an toàn. Khi trạng thái runtime còn `UNKNOWN`, giữ khóa bảo vệ đến khi đối chiếu.
   - Chồng lấn có điều kiện ở `08.17`/`08.18` (đọc/kiểm tra độc lập hoặc song song nhiều agent chỉ khi chính sách, cô lập, tài nguyên, ownership và năng lực runtime thực tế cho phép) giữ trạng thái **UNVERIFIED** trước audit và kiểm chứng runtime.
5. **Kiểm định, Tích hợp, Bảo toàn Code (`VCP` + `BAA-P27`) & Hoàn tất (`DDS-P25`):**
   - Phân biệt rạch ròi: `Reported` ≠ `Observed` ≠ `Verified` ≠ `Technical Acceptance (ACCEPTED)` ≠ `Preserved (VCP)` ≠ `User Acceptance` ≠ `Workflow Completion (COMPLETED)` ≠ `Delivery / Deployment / Release`.
   - Sửa đổi xuyên task (`BAA-P27`) được phép trong ủy quyền để sửa task đã hoàn tất/commit khi tích hợp đòi hỏi, tách rõ `Modification Scope`, `Impact Scope`, `Verification Scope` và `Preservation Scope`, bảo toàn hành vi đúng hiện có và lịch sử hoàn tất cũ, kiểm định độc lập phần ảnh hưởng và tạo logical commit mới đủ cổng VCP.
   - VCP chỉ cho phép **Bridge Rust Handler** thực hiện scoped staging & local commit khi đủ cổng VCP (`VCP-P01`..`P26`, `VI.14`, `08.08/APO-R43–48`, `08.14`), tuyệt đối cấm `git add .`, `git commit -a`, tự động `push`/`pull`/`fetch`/`reset`/`clean`/`amend`/`rebase`/rollback lịch sử. **Xung đột quy tắc live (`AGENTS.md` Mục 2.2–2.3 & `ANTIGRAVITY.md`):** quy tắc repo live hiện tại giao `git add`/`git commit` thủ công cho Codex khi người dùng cho phép; không sửa file rule live trong nhiệm vụ tài liệu này, ghi nhận thành **yêu cầu migration V2**.
6. **Mô hình UI đã duyệt (`08.01`, `08.02`, `08.03`, `08.05`, `08.07`, `08.08`, `08.15`, `08.18`):**
   - Gồm `Dashboard`, `Codex Chat`, `Planning`, `Workflow Graph` (hiển thị **read-only** trạng thái/phụ thuộc thực tế + click mở `Task Inspector` — **không** làm graph editor kéo thả), `Agents`, `Approvals`, `Reports`, và các nút điều khiển thực thi (`Approve & Start`, `Pause`, `Resume`, `Stop`, `Cancel`, `Change Mode`, `Revoke`). Chat và UI dùng chung bản ghi cấu trúc tin cậy (`trusted structured records`). Cấm hiển thị `%` tiến độ bịa từ thời gian, token hay số task thô.

---

## 2. Quy chuẩn Namespace, Mở rộng Nhóm & Truy xuất Trùng lặp

### 2.1. Quy tắc giữ nguyên và mở rộng định danh nhóm
- Tuân thủ quy tắc nguồn tại `08.00-requirement-traceability-matrix.md`: giữ nguyên các định danh nhóm khi liệt kê theo dải (`AEA-P01–28`, `AEM-P01–26`, `ARS-P01–31`, `APO-R01–81`, v.v.); **chỉ** ánh xạ từng số thứ tự khi văn bản nguồn đã thiết lập thứ tự tường minh từng mục (ví dụ `08.05` `TSC01–18`, `08.07` `RIM01–10`/`ARS-R01–78`, `08.08` `OPT01–22`/`APO-R01–81`).
- Mọi trích dẫn chéo giữa tiểu mục bắt buộc dùng khóa ghép **`08.xx/<Original-ID>`** (hoặc `VII.x:<ID>`, `VI.x:<ID>` khi nối về học phần trước).

### 2.2. Bảng giải xung đột Namespace (Collision Qualification Table)

| Tiền tố trùng | Ý nghĩa theo tiểu mục / học phần (bắt buộc gắn tiền tố `08.xx/` hoặc `M.x:`) |
|---|---|
| `CP` | `08.01/CP01–12` (Control Plane 12 năng lực) vs `07.15:CP0–4` (Context Priority) vs `08.14` (`CP-014`/`CP-021` ID ví dụ checkpoint) |
| `ELC` | `08.04/ELC01–18` (18 nhóm ngữ cảnh vòng lặp) vs `08.07/ELC01–12` (12 trường khóa thực thi `Execution Lock`) |
| `EP` | `08.01/EP01–12` (12 năng lực Execution Plane) vs `08.04/EP0–7` (8 mức ưu tiên hành động vòng lặp) vs `08.17/EP1–4` (4 Efficiency Profiles) |
| `P0–P3` / `P0–P8` | `08.15/P0–P3` (4 mức ưu tiên can thiệp) vs `08.17/P1–P8` (8 thứ tự ưu tiên tối ưu tài nguyên) vs `08.01` `P0–P2` (độ ưu tiên triển khai) |
| `RL0–4` | `08.03/RL0–RL4` (5 tầng sẵn sàng Project→Operation) vs `02.12:RL0–3` (4 tầng routing) |
| `TP` | `08.05/TP0–5` (6 mức ưu tiên task) vs `VI` Test Policy |
| `WAP` | `08.03/WAP01–15` (15 trường bền vững Activation & Readiness) vs `07.12:WAP01–16` (Workflow Approval Preauthorization) |
| `L0–4` / `W0–4` / `R0–4` / `D0–3` / `I0–4` / `E0–2` / `B0–4` / `RC0–4` / `CR0–3` / `CX0–4` / `RE0–4` / `CT0–4` / `RP0–3` | Gắn chặt tiền tố học phần (`08.12/L0–4` Adaptation Levels, `08.14/W0–4` Isolation & `R0–4` Rollback, `08.13/I0–4` Integration Levels, `08.15/E0–2` Attendance modes & `B0–4` Blocking scopes, `08.16/D0–3` Persistence criticality, `RC0–4` Recovery scope & `CR0–3` Context reconstruction, `08.17/CX0–4` Complexity, `RE0–4` Effort, `CT0–4` Context priority, `RP0–3` Pressure) |
| `V01–V90` | Mã kiểm chứng chức năng tương lai tái sử dụng cục bộ tại `08.09/V01–18`, `08.10/V01–20`, `08.11/V01–28`, `08.12/V01–30`, `08.13/V01–36`, `08.14/V01–44`, `08.15/V01–56`, `08.16/V01–68`, `08.17/V01–80`, `08.18/V01–90` |
| `U01–U68` | Mã ẩn số kỹ thuật (`UNVERIFIED`) tái sử dụng cục bộ tại `08.09/U01–12`, `08.10/U01–14`, `08.11/U01–18`, `08.12/U01–20`, `08.13/U01–25`, `08.14/U01–32`, `08.15/U01–38`, `08.16/U01–52`, `08.17/U01–60`, `08.18/U01–68` |

### 2.3. Bảng truy xuất hợp nhất các quy tắc/bất biến lặp lại (Consolidated Duplicates Traceability)

| Nhóm bất biến / Yêu cầu hợp nhất | Mã gốc được hợp nhất qua các tiểu mục `08.01`–`08.18` (giữ nguyên nguồn gốc) | Điểm quy chiếu hợp nhất tại `08.18` & Học phần I–VII |
|---|---|---|
| **Quyền User tối hậu, Không mở rộng quyền/yêu cầu tự động & Im lặng ≠ Đồng thuận** | `08.01/AEA-P02,P04,R03,R06,R11,R34`, `08.02/AEM-P01,R03,R28–31,R47`, `08.03/WAR-R08,R39,R63`, `08.04/AEL-R12,R51,R59–60`, `08.05/ATS-R44–46,R48`, `08.06/AAH-P28,R18,R67`, `08.07/ARS-R74`, `08.08/APO-R12,R17,R61–62`, `08.11/FAIL-28,29`, `08.12/ADAPT-25–27`, `08.13/INT-39–40`, `08.15/UE-02,03,11,37,38,61,63`, `08.17/ERM-02,04,61` | `08.18/UEC-01,03,05,06,63`, `III.3`, `VII.3`, `VII.12/UAM-R22–24` |
| **Codex Technical Authority, Bảo toàn cấu hình Codex & Mandatory Final Workflow Review (`DDS-P25`)** | `08.01/AEA-P05,P26,R07,R55,R56`, `08.02/AEM-P24,R55`, `08.04/AEL-P29,R11,R61,R71`, `08.05/ATS-R47,R69`, `08.06/AAH-P27,P29,R10,R12,R69–70`, `08.07/ARS-P08,P30,R07,R18,R58,R73,R75`, `08.08/APO-P06,R16,R79`, `08.10/RES-22`, `08.11/FAIL-30`, `08.16/PRC-73` | `08.18/UEC-04,82`, `VII.5/DDS-P25`, `VII.11/SDC-P01–28` |
| **Rust Deterministic-first, Tái sử dụng điều phối sẵn có, Không engine/AI polling thừa** | `08.01/AEA-P06–09,P28,R01–02,R08–09,R21–22,R59–60`, `08.02/AEM-R56,R58`, `08.03/WAR-R46–48,R64–65`, `08.04/AEL-R01–02,R05–09,R73`, `08.05/ATS-R01–02,R22–23,R59–61`, `08.06/AAH-R01–02,R11,R72`, `08.07/ARS-R01–02,R60–63,R76–78`, `08.08/APO-R01–03,R13,R81`, `08.09/MON-01–03,13`, `08.10/RES-01,22,25`, `08.11/FAIL-01,30,33–34`, `08.12/ADAPT-02–03,40`, `08.13/INT-03,41–42,46`, `08.14/WS-49–50,52,56`, `08.15/UE-64–65,70`, `08.16/PRC-72–73,76`, `08.17/ERM-05–06,81,83` | `08.18/UEC-23,26,88–90`, `DEC-054`, `DEC-055`, `IV.12`, `V.1`, `VI.16`, `VII.5`, `VII.16` |
| **Sequential Execution Baseline, Single Writer, Giữ khóa khi Runtime UNKNOWN** | `08.01/AEA-P13–14,R15–20`, `08.02/AEM-P16–17,R34–37`, `08.03/WAR-P23–24,R31–37`, `08.04/AEL-P09–10,R19–24`, `08.05/ATS-R30–33`, `08.06/AAH-P19–20,R49–54`, `08.07/ARS-P09–11,P14,R22–39`, `08.08/APO-P19–20,R49–54,R69`, `08.14/WS-20–21,37`, `08.15/UE-44` | `08.18/UEC-13,33–35`, `IV.4`, `VI.16`, `VII.11/SDC-R64` |
| **Ngân sách chia sẻ bất biến (`5 / 5 / 3 / 3 / 2`), Không reset/né giới hạn** | `08.01/AEA-P20,R35–37`, `08.02/AEM-P18,R41–42`, `08.03/WAR-P25,R50–51`, `08.04/AEL-P17,R43–45`, `08.05/ATS-R56–58`, `08.06/AAH-P21,R55–57`, `08.07/ARS-P22,R45,R67–69`, `08.08/APO-P29,R70–72`, `08.10/RES-15,23`, `08.11/FAIL-15–19`, `08.12/ADAPT-29–31`, `08.13/INT-36–37`, `08.14/WS-53–54`, `08.15/UE-67–68`, `08.16/PRC-55,59`, `08.17/ERM-54–62` | `08.18/UEC-48,74–75`, `III.10/12`, `IV.8`, `VI.12`, `VII.16` |
| **Tách Report/Evidence/Verification/Acceptance/Completion & Độc lập kiểm định** | `08.01/AEA-P21,P27,R24–25,R38–40,R57–58`, `08.02/AEM-R43–44,R54`, `08.04/AEL-R28–34,R69–72`, `08.05/ATS-R27–29,R55,R62`, `08.06/AAH-P14–16,R31,R37–42,R71`, `08.07/ARS-R43–44`, `08.09/MON-04–07,18`, `08.10/RES-05–09,16–18`, `08.11/FAIL-24–25`, `08.13/INT-05,17,20,34`, `08.15/UE-58` | `08.18/UEC-32,41–45,81`, `IV.6–9`, `VI.8–11`, `VI.15` |
| **VCP (Scoped Local Commit sau cổng, Cấm Push/Pull/Reset/Rollback/Ghi đè User)** | `08.01/AEA-P22,R31–32,R42–44,R54`, `08.02/AEM-P20,R40,R45–46`, `08.03/WAR-R12–14`, `08.04/AEL-P21,R40–42,R53–57`, `08.05/ATS-R38–39,R67–68`, `08.06/AAH-P23,R46–48,R61–63`, `08.07/ARS-P29,R49–53,R70–72`, `08.08/APO-P17–18,R38–39,R43–48,R73–74`, `08.10/RES-10`, `08.11/FAIL-10`, `08.12/ADAPT-14–15`, `08.13/INT-24`, `08.14/WS-01–07,26–35`, `08.16/PRC-34–36` | `08.18/UEC-53,56`, `DEC-068`, `VI.14`, `VCP-P01–26` |
| **Lưu Intent/Quyết định bền vững, Đối chiếu thực tế trước Replay (`No Blind Replay`)** | `08.01/AEA-P23–24,R45–49`, `08.02/AEM-P22–23,R49–53`, `08.03/WAR-P26–27,R56–61`, `08.04/AEL-P25–27,R25–27,R63–67`, `08.05/ATS-R63–65`, `08.06/AAH-P24–26,R27–30,R64–66`, `08.07/ARS-P27–28,R48–49,R64–66`, `08.08/APO-P27–28,R67–69,R78`, `08.09/MON-17`, `08.10/RES-19–20,24`, `08.11/FAIL-05–08,32`, `08.12/ADAPT-18,35,39`, `08.13/INT-45`, `08.14/WS-47,55`, `08.15/UE-53–55,69`, `08.16/PRC-16–24,30–33,50–51,75` | `08.18/UEC-14,27–30,67–70`, `IV.11`, `V.13`, `VII.14` |

### 2.4. Kiểm toán Truy xuất Trực tiếp 18 Tài liệu Gốc vs `08.00-requirement-traceability-matrix.md`
Thanh ghi bổ trợ `08.00-requirement-traceability-matrix.md` (`2,387` dòng `- Lxx:`) chủ yếu trích các quy tắc/kiểm định/ẩn số đã đánh dấu sẵn, nên khi đối chiếu trực tiếp toàn văn `08.01`–`08.18` đã phát hiện **339 dòng danh mục/điều kiện/bảng định nghĩa** bị bỏ sót khỏi bản `08.00` gốc và được bổ sung đầy đủ vào **Supplement Register** của [08-requirement-traceability-matrix.md](../specifications/08-requirement-traceability-matrix.md):
- **`08.01`:** Các catalog viết liền đoạn tại dòng `9–50` (`AEP01–06`, `CP01–12`, `IP01–12`, `EP01–12`, `OP01–12`, `PC01–14`, `AAC01–20`, `AEV01–20`, `DA0–4`, `AEC01–16`, `ALC01–18`, `AEI01–19`, 14 Outcomes).
- **`08.02`:** Danh mục dòng `9–37` (`AL0–4`, `PM01–03`, `APM01–04`, `EMP01–14`, `AEM-C01–12`).
- **`08.03`:** Bỏ sót toàn bộ **54 điều kiện sẵn sàng** (`PR01–08`, `WR01–12`, `TR01–12`, `AR01–12`, `OR01–10`), `RL0–4`, `RS01–08`, `RR01–10`, `RB01–18`, `BS0–5`, `RE01–10`, `WAP01–15`, `WAR-C01–16` (tại `L11–L187`).
- **`08.04`:** Danh mục viết liền đoạn tại dòng `11–73` (`ELP01–08`, `ELC01–18`, `EP0–7`, `DA0–4`, `ELPF01–18`, `AEL-C01–18`).
- **`08.05`:** Bỏ sót `TSC01–18`, `DRC01–08`, `TSE01–16`, `TP0–5`, `SPF01–10`, `TPG01–10`, `SSC01–08`, `TSP01–15`, `ATS-C01–16` (`L11–L20`); lưu ý `ATS-P01–30` (`L34`) đã có trong bản `08.00` dưới dạng 1 dòng gộp.
- **`08.06`:** Bỏ sót **7 catalog đầy đủ** tại dòng `16–145` (`ASC01–12`, `ASF01–24`, `ADC01–12`, `AHT01–12`, `AHP01–18`, `AAP01–17`, `AAH-C01–17`) và `SL01–05` (`L10`).
- **`08.07`:** Bỏ sót `SL01–05` (`L8`), `RIM01–10`, `RTC01–15`, `RRC01–14`, `ELC01–12`, `SRT01–10`, `RTO01–16`, `RFT01–12`, `RSP01–18`, `ARS-C01–18` (`L13–L22`); còn `ARS-P01–31` (`L46`), `ARS-R01–78`, `ARS-FC01–52` và `ARS-TU01–24` (`L96`) đã có trong bản `08.00` ở dạng **gộp nhiều mục trên một dòng**.
- **`08.08`:** Bỏ sót `OPT01–22`, `OPS01–18`, `PDR01–08`, `OPO01–12`, `APP01–18`, `APO-C01–18`, `DA0–4`, `DP0–4` (`L7–L33`); còn `APO-P01–31` (`L36`), `APO-R01–81`, `APO-FC01–48` (`L68`) và `APO-TU01–24` (`L71`) đã có trong bản `08.00` ở dạng **gộp nhiều mục trên một dòng**.
- **`08.09`–`08.11`:** Bao phủ 100% các dòng `MON`/`RES`/`FAIL`/`V*`/`U*`.
- **`08.12`–`08.18`:** Bao phủ đầy đủ `ADAPT`/`INT`/`WS`/`UE`/`PRC`/`ERM`/`UEC`/`V*`/`U*`; bổ sung các bảng/đoạn phân cấp viết inline bị bỏ sót (`08.12/L0–L4`, `08.14/W0–W4` & `R0–R4`, `08.15/E0–2`, `B0–4`, `P0–3`, `08.16/D0–D3` & `RC0–RC4`, `08.18/PH0–PH7`, `L0–4`, `B0–4`).

---

## 3. Đặc tả Hợp nhất Chi tiết 18 Tiểu mục (`VIII.1` – `VIII.18`)

### VIII.1 — Autonomous Execution Architecture (`08.01-autonomous-execution-architecture.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Event-driven Autonomous Execution* — bác bỏ tĩnh (A) vì thiếu thích ứng khi phát hiện tri thức mới; bác bỏ AI-orchestrated (B) vì tốn supervisor call không cần thiết; chọn Rust điều phối tất định + AI làm việc ngữ nghĩa theo ủy quyền + Codex quyết định kỹ thuật + User quyết định sản phẩm.
- **6 Mặt phẳng Logic (`AEP01–06`, trách nhiệm logic — không tách service):**
  1. `Control` (`08.01/CP01–12`): kích hoạt workflow; ép execution mode; hợp lệ task; hành động kế tiếp (`next action`); phụ thuộc; định tuyến (`routing`); phân quyền (`authorization`); khóa (`locks`); ngân sách (`budgets`); áp dụng quyết định; điều khiển người dùng; hoàn tất.
  2. `Intelligence` (`08.01/IP01–12`): giải thích yêu cầu; lập kế hoạch kỹ thuật; suy luận kiến trúc; đánh giá ngữ nghĩa; phân tích nguyên nhân gốc (`RCA`); suy luận triển khai; diễn giải bằng chứng; trọng tài; giải quyết thích ứng; replanning; đánh giá sản phẩm; review cuối.
  3. `Execution` (`08.01/EP01–12`): khảo sát; nghiên cứu; sửa source; sửa docs; lệnh được phép; test; build; kiểm chứng runtime; tích hợp; phụ thuộc được phép; scoped staging; verified local commit.
  4. `Observation` (`08.01/OP01–12`): kết nối; phiên native; assignment; runtime; yêu cầu quyền; hoạt động tool; kết quả thao tác; thay đổi workspace; Git; kiểm chứng; tài nguyên; điều khiển người dùng.
  5. `Feedback & Assurance`: đối chiếu kết quả thực tế với yêu cầu/nghĩa vụ qua Module VI & VII.
  6. `Persistence & Continuity` (`08.01/PC01–14`): workflow version; mode; task state; assignments/attempts; quyết định vật chất; authorizations; pending approvals; budgets; evidence; external intents; native session refs; preservation records; user control; checkpoints (không lưu hidden reasoning hay copy toàn bộ source vào SQLite).
- **Vòng điều phối, Tiền điều kiện & Kết quả Logic:**
  - `08.01/AAC01–20` (20 loại hành động từ kích hoạt workflow → chọn task → chuẩn bị assignment → dispatch → giải quyết quyền → quan sát → xử lý kết quả → thu thập bằng chứng → dispatch kiểm chứng → quyết định kỹ thuật → xin quyết định user → chẩn đoán → sửa → thích ứng → tích hợp → bảo toàn code → đối chiếu runtime → tiếp tục → xin final review → đánh giá hoàn tất).
  - `08.01/AEV01–20` (20 sự kiện thúc đẩy theo event-driven; polling có giới hạn khi cần, cấm AI polling/message broker riêng).
  - `08.01/AEC01–16` (16 tiền điều kiện trước hành động; đánh giá điều kiện áp dụng không lặp thừa).
  - 14 Outcomes logic (không phải lifecycle state mới): `PROGRESS_AVAILABLE`, `EXECUTION_ACTIVE`, `VERIFICATION_REQUIRED`, `CORRECTION_REQUIRED`, `DECISION_REQUIRED`, `REPLAN_REQUIRED`, `WAITING_PERMISSION`, `WAITING_USER`, `WAITING_RESOURCE`, `RECOVERY_REQUIRED`, `PAUSED`, `BLOCKED`, `FINAL_REVIEW_REQUIRED`, `COMPLETION_ELIGIBLE`.
- **Thành phần & Bất biến:** `08.01/ALC01–18` (18 thành phần logic), `08.01/AEI01–19` (19 bất biến), ưu tiên `P0`–`P2`, `AEA-P01–28`, `AEA-R01–60`, `08.01/AEA-FC01–40`, `08.01/AEA-TU01–20` (`UNVERIFIED`), 10 kịch bản minh họa VidiSub/VidiApp (hypothetical).

### VIII.2 — Autonomy Levels & Execution Modes (`08.02-autonomy-levels-execution-modes.md`)
- **Quyết định Option C (`APPROVED`):** *User-controlled Execution Modes with Bounded Adaptive Autonomy* — bác bỏ cố định (A) và tự chủ không giới hạn (B).
- **Tách bạch khái niệm:** Autonomy level (`AL0`–`AL4`: Observation, Assisted Planning, Delegated Execution, Adaptive Execution, Bounded Workflow Autonomy — mô tả năng lực nội bộ, không phải permission tier/UI mode) ≠ Planning Modes (`PM01` Plan Only, `PM02` Execute Existing, `PM03` Plan & Execute) ≠ Execution Modes (`APM01` Review Only, `APM02` Manual Task Execution, `APM03` Selected Task Execution, `APM04` Bounded Autonomous Execution) ≠ `Approve` vs `Activate` vs `Approve & Start`.
- **Chuyển mode & Ranh giới:** Người dùng chuyển giữa cả 4 `APM01–04`; Rust chặn dispatch xung đột, đánh giá lượt đang chạy, tới điểm an toàn, đối chiếu runtime/workspace, kiểm tra phạm vi mới, lưu bền vững và chạy phần hợp lệ. Không mở rộng mode khi restart; không bỏ qua QA ở bất kỳ mode nào; `Request Changes`/`Reject` không kích hoạt implementation.
- **Trường lưu bền vững & Thành phần:** `08.02/EMP01–14` (workflow ref, approved version, `PM`, `APM`, activated task refs, activation auth, delegation ref, user control state, pending mode transition, mode history, active assignment, shared budgets, checkpoint, pending approvals); `08.02/AEM-C01–12` (trách nhiệm logic); `AEM-P01–26`, `AEM-R01–58`, `08.02/AEM-FC01–42`, `08.02/AEM-TU01–18` (`UNVERIFIED`), 8 kịch bản minh họa.

### VIII.3 — Autonomous Workflow Activation & Readiness (`08.03-autonomous-workflow-activation-readiness.md`)
- **Quyết định Option C (`APPROVED`):** *Progressive Activation with Adaptive Readiness Validation* — thay cho kiểm tra toàn bộ trước khi chạy gây chậm (A) hoặc kích hoạt mù không đủ cổng (B).
- **5 Tầng sẵn sàng & 54 Điều kiện (`RL0–RL4`):**
  - `08.03/RL0` Project (`PR01–08`: identity, dir, access, mandatory rules, observable workspace, repo identity, ownership/lock, no global conflict).
  - `08.03/RL1` Workflow (`WR01–12`: approved workflow, valid version, valid objective/req, mode, scope, delegation, DAG, budgets, QA obligations, no global blocker, user control, persistence).
  - `08.03/RL2` Task (`TR01–12`: in activated scope, valid spec, eligible lifecycle, deps, acceptance criteria, mod scope, auth, governing decisions, context, capability, budget, no direct blocker).
  - `08.03/RL3` Assignment (`AR01–12`: role, agent, model, effort, native session, runtime idle, valid context/prompt, auth, sequential, single writer, resources, durable intent possible).
  - `08.03/RL4` Operation (`OR01–10`: operation ID, scope, permission, target, tool, dependency `DP0–DP4`, safe workspace/runtime, resources, mandatory gates, external intent persisted).
- **Trạng thái, Tài nguyên & Blocker:**
  - `08.03/RS01–08`: `NOT_EVALUATED`, `READY`, `NOT_READY`, `WAITING`, `BLOCKED`, `UNKNOWN`, `STALE`, `NOT_APPLICABLE` (tất cả điều kiện bắt buộc dùng `AND`; `UNKNOWN` ≠ `READY`; không đòi hỏi mọi task/agent đều sẵn sàng ngay khi kích hoạt; không kiểm tra tài nguyên không liên quan).
  - `08.03/RR01–10` (CPU, RAM, GPU, VRAM, Disk, Network, Quota, API, Toolchain, Deps); `08.03/RB01–18` (18 blocker gắn phạm vi `BS0–BS5`); chứng cứ sẵn sàng `RE01–10` tái thẩm định có mục tiêu (không có hạn sử dụng chung cố định); lưu bền vững `08.03/WAP01–15`; `08.03/WAR-C01–16`.
  - Policies & Rules: `WAR-P01–29`, `WAR-R01–65`, `08.03/WAR-FC01–46`, `08.03/WAR-TU01–20` (`UNVERIFIED`), 10 kịch bản minh họa.

### VIII.4 — Autonomous Execution Loop (`08.04-autonomous-execution-loop.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Event-driven Execution Loop*.
- **8 Pha Logic (`ELP01–08`, không phải 8 AI calls):** `Observe` → `Assess` → `Decide` → `Authorize` → `Act` → `Verify` → `Persist` → `Adapt`. Các bước tất định gộp chung trong Rust.
- **18 Nhóm ngữ cảnh (`08.04/ELC01–18`) & 8 Mức ưu tiên hành động (`08.04/EP0–EP7`):** Safety & User Control (`EP0`) → Recovery & Reconciliation (`EP1`) → Active Execution Handling (`EP2`) → Blocking Obligations (`EP3`) → Quality & Correction (`EP4`) → Preservation & Integration (`EP5`) → Eligible Task Progression (`EP6`) → Final Review & Completion (`EP7`). Áp dụng giữa các hành động hợp lệ (không phải pipeline cứng).
- **Lưu trữ & Điều phối:** Reuse `IV.6` outcomes (`SUCCESS..INCONCLUSIVE`) và `VIII.1` `AEV01–20`/`AAC01–20`; tách heartbeat/chat khỏi tiến độ thực; không tự tạo filler task; `08.04/ELPF01–18` persistent fields; `08.04/AEL-C01–18`; `AEL-P01–31`, `AEL-R01–73`, `08.04/AEL-FC01–50`, `08.04/AEL-TU01–22` (`UNVERIFIED`), 9 kịch bản thực tế.

### VIII.5 — Autonomous Task Scheduling & Progression (`08.05-autonomous-task-scheduling-progression.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Dependency-aware Task Scheduling*.
- **Catalogs & Trạng thái dẫn xuất:**
  - `08.05/TSC01–18` (scheduling context); `08.05/DRC01–08` (8 hợp đồng nhả phụ thuộc: `design`, `implementation`, `behavior verified`, `accepted`, `preserved`, `integration`, `decision`, `evidence` — phân biệt `HARD`/`CONDITIONAL`/`SOFT`; release theo **contract thực tế**, không dựa thuần nhãn `COMPLETED`); `08.05/TSE01–16` (16 cổng hợp lệ task).
  - Derived statuses (không phải lifecycle state mới): `ELIGIBLE`, `ACTIVE`, `WAITING_DEPENDENCY`, `WAITING_RESOURCE`, `WAITING_DECISION`, `WAITING_AUTHORIZATION`, `BLOCKED`, `INACTIVE`, `RESOLVED`, `REVALIDATION_REQUIRED`.
  - Priority: Eligibility đi trước priority (`08.05/TP0–5` tách biệt khỏi `08.04/EP0–7`; 10 yếu tố `SPF01–10`; tie-break ổn định theo task ID); `08.05/TPG01–10` cổng tiến triển; `08.05/SSC01–08` chuyển task an toàn (`safe switching`); `08.05/TSP01–15`; `08.05/ATS-C01–16`.
- **Tiến triển & Kết thúc hàng đợi:** Hàng đợi hết task hợp lệ **không** chứng minh hoàn tất — kiểm tra nghĩa vụ còn lại, chờ hoặc chuyển Product Verification + Mandatory Codex Final Review. Đồ thị UI chỉ đọc + inspector. Policies & Rules: `ATS-P01–30`, `ATS-R01–70`, `08.05/ATS-FC01–48`, `08.05/ATS-TU01–20` (`UNVERIFIED`), 9 kịch bản.

### VIII.6 — Autonomous Agent Assignment & Handoff (`08.06-autonomous-agent-assignment-handoff.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Agent Assignment & Context-aware Handoff*.
- **Slots & Định nghĩa thực thể:** `SL01` Codex (supervisor, arbitration, final review), `SL02` Neon (kiến trúc, kế hoạch, senior impl, diagnosis), `SL03` Hydrogen (nghiên cứu, khảo sát, triển khai, kiểm thử), `SL04` Carbon (review độc lập, audit), `SL05` Flexible (thay thế đủ năng lực hoặc hỗ trợ). Effort gợi ý theo độ phức tạp là tham chiếu, không cố định.
- **Catalogs:** `08.06/ASC01–12` (yếu tố chọn), `08.06/ASF01–24` (đặc tả assignment), `08.06/ADC01–12` (cổng dispatch), `08.06/AHT01–12` (12 loại handoff từ Explorer→Architect đến Coordinator→Codex Final Review), `08.06/AHP01–18` (gói bàn giao), `08.06/AAP01–17` (bền vững), `08.06/AAH-C01–17` (thành phần logic).
- **Độc lập, Ngữ cảnh & Thay thế:** M1 (Bridge memory), M2 (Native session memory), M3 (Assignment context); giao nhận qua `Full / Delta / Refresh / Reference / Recovery / Independent`. Blind-first review giữ nguyên trước tự đánh giá của Executor; reset (`/clear`) hoặc đổi model **không** xóa lịch sử tham gia (`II.10`, `VI.8`). Thay thế theo nguyên nhân thực, không làm lại toàn bộ khi chỉ thiếu báo cáo. Policies & Rules: `AAH-P01–30`, `AAH-R01–72`, `08.06/AAH-FC01–48`, `08.06/AAH-TU01–20` (`UNVERIFIED`), 8 kịch bản.

### VIII.7 — Autonomous Runtime & Session Orchestration (`08.07-autonomous-runtime-session-orchestration.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Persistent Runtime & Session Orchestration*.
- **Tách thực thể (`08.07/RIM01–10`) & Trạng thái:** Slot ≠ Process ≠ Connection ≠ Native Session ≠ Generation ≠ Model Config ≠ Assignment ≠ Attempt ≠ Execution Lock ≠ Participation History. 5 slot logic duy trì khi Bridge mở (không bắt buộc 5 process; đóng an toàn kèm checkpoint và khôi phục đúng session ID khi mở lại). Runtime states: `DISCONNECTED`, `IDLE`, `EXECUTING`, `WAITING_PERMISSION`, `WAITING_RESOURCE`, `STOPPING`, `SUSPENDED`, `UNKNOWN`.
- **Năng lực, Khóa & Permission Suspension:** `08.07/RTC01–15` (`SUPPORTED` / `UNSUPPORTED` / `UNVERIFIED` — cấm suy đoán capability chưa kiểm chứng), `08.07/RRC01–14` (sẵn sàng), `08.07/ELC01–12` (Execution Lock), `08.07/SRT01–10` (chuyển giao an toàn), `08.07/RTO01–16` (quan sát), `08.07/RFT01–12` (xử lý lỗi), `08.07/RSP01–18` (bền vững), `08.07/ARS-C01–18`. Tạm dừng an toàn AGY khi chuyển permission cho Codex: xác minh AGY & child processes dừng an toàn, giữ lock gốc, gọi Codex, xác nhận Codex idle rồi mới áp dụng phản hồi và tiếp tục AGY (không chạy song song).
- **Policies & Rules:** `ARS-P01–31`, `ARS-R01–78` (ánh xạ tuần tự 1-1 theo mệnh đề dấu `;` trong nguồn), `08.07/ARS-FC01–52`, `08.07/ARS-TU01–24` (`UNVERIFIED`), 9 kịch bản.

### VIII.8 — Autonomous Permission & Operation Handling (`08.08-autonomous-permission-operation-handling.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Policy-driven Permission & Operation Handling*.
- **Catalogs & Quyền hiệu lực:** `08.08/OPT01–22` (22 loại thao tác từ `Read File`, `Search Repository` đến `Git Mutation`, `System-level Operation`, `External Deployment`, `Unknown Operation`); `08.08/OPS01–18` (đặc tả thao tác gồm lệnh chính xác, đích, CWD, tác dụng phụ); `08.08/PDR01–08` (8 điều kiện tái sử dụng quyết định); `08.08/OPO01–12` (quan sát thực); `08.08/APP01–18` (bền vững).
- **Chính sách quyết định & Dependencies:** Phân loại `ALLOWED`, `CONDITIONAL`, `UNRESOLVED`, `DENIED`; thời hạn `Once` / `Assignment` / `Task` / `Workflow` (cấm unlimited `Allow Always`); kiểm tra lệnh nối Windows PowerShell/CMD, đường dẫn tương đối, junction/symlink, nội dung script và child process; giữ `DP0–DP4`. Khi thu hồi (`RevokePermission`): lưu bền vững, chặn thao tác mới, dừng/cô lập thao tác đang chạy nếu an toàn, đối chiếu thực tế, **không** rollback code tự động. VCP thực hiện tại Bridge theo 12 bước có gating.
- **Components, Policies & Rules:** `08.08/APO-C01–18`, `APO-P01–31`, `APO-R01–81`, `08.08/APO-FC01–48`, `08.08/APO-TU01–24` (`UNVERIFIED`), 9 kịch bản.

### VIII.9 — Autonomous Execution Monitoring & Progress Tracking (`08.09-autonomous-execution-monitoring-progress-tracking.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Evidence-driven Execution Monitoring*.
- **5 Tầng giám sát & 4 Mức tiến độ:** `Operation` → `Agent` → `Task` → `Workflow` → `Goal`. Phân biệt rạch ròi `Reported` vs `Observed` vs `Verified` vs `Accepted`. Cấm tính `%` hoàn thành giả theo thời gian, token hay số operation; báo cáo tiến độ đa chiều (`tasks`, `criteria`, `verifications`, `dependencies`, `milestones`, `blockers`).
- **Phát hiện bất thường & Đồng bộ:** Phân biệt `inactivity`, `slow execution`, `stall`, `blocker`, `repeated failure`, `execution loop` (nhiều activity nhưng 0 tiến triển), `state inconsistency`, `lost observability`, `false completion`. Không kết luận treo chỉ vì im lặng khi phân tích kiến trúc lâu. Tách `Planned State` / `Execution State` / `Verified State`; xử lý event trùng/lộn thứ tự; đối chiếu thực tế khi restart (trạng thái `Running` đã lưu không chứng minh tiến trình đang chạy).
- **Rules, Verification & Unknowns:** `MON-01–20`, `08.09/V01–18` (`NOT_EXECUTED`), `08.09/U01–12` (`UNVERIFIED`).

### VIII.10 — Autonomous Result Processing & Quality Control (`08.10-autonomous-result-processing-quality-control.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Evidence-driven Result Processing & Quality Control*.
- **Pipeline xử lý:** Result intake → normalization (không tự điền dữ liệu thiếu) → deterministic validation (IDs, attempt, version, schema, artifact existence, freshness, duplicates — kết quả trễ attempt 2 không ghi đè attempt 3) → evidence validation (`PASSED`, `FAILED`, `UNVERIFIED`, `NOT_APPLICABLE`, `INVALIDATED`; thiếu test = `UNVERIFIED`) → existing QA (`Q0–Q4` mức minh họa theo rủi ro/phạm vi) → semantic review khi cần → quality gate (`AND` logic) → phân loại kết quả (`Accepted`, `Partially Valid`, `Revision Required`, `Verification Required`, `Blocked`, `Invalid`, `Stale`, `Conflicting`, `Unauthorized`).
- **Bảo toàn phần đúng:** Sửa nhắm mục tiêu theo phạm vi hỏng, giữ nguyên 80% phần đúng đã xác thực, tái sử dụng bằng chứng hợp lệ và kiểm tra hồi quy vùng bị tác động.
- **Rules, Verification & Unknowns:** `RES-01–25`, `08.10/V01–20` (`NOT_EXECUTED`), `08.10/U01–14` (`UNVERIFIED`), 3 ví dụ minh họa.

### VIII.11 — Autonomous Failure Handling & Self-correction (`08.11-autonomous-failure-handling-self-correction.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Cause-driven Failure Handling*.
- **Chẩn đoán & Định tuyến theo nguyên nhân:** Tách `symptom` / `immediate cause` / `root cause`; độ tin cậy `CONFIRMED`, `SUPPORTED`, `SUSPECTED`, `UNKNOWN`. Kiểm tra chẩn đoán an toàn trước khi sửa mò. Phân biệt rõ: `retry` / `resume` / `revision` / `recovery` / `reconciliation` / `reassessment` / `reassignment` / `rollback` (có cổng) / `replanning` / `escalation`. Không tăng reasoning effort cho lỗi mạng, HTTP 429, thiếu quyền hay thiếu file.
- **Chống lặp & Ngân sách:** Chữ ký lỗi (`failure signature` gồm category + task + criterion + component + error type); phát hiện dao động code hoặc lặp không tiến triển để chuyển `reassessment (2)`. Giữ nguyên `5` revisions, `3` retries, `2` reassessments qua mọi lần đổi agent/model/attempt; không relabel revision thành retry. Khi mất kết nối: đánh dấu uncertain, đối chiếu runtime/workspace/external side-effects trước mọi thao tác lại.
- **Rules, Verification & Unknowns:** `FAIL-01–34`, `08.11/V01–28` (`NOT_EXECUTED`), `08.11/U01–18` (`UNVERIFIED`), 5 kịch bản minh họa.

### VIII.12 — Autonomous Adaptation & Dynamic Replanning (`08.12-autonomous-adaptation-dynamic-replanning.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Evidence-driven Dynamic Replanning*.
- **5 Cấp thích ứng (`08.12/L0–L4`):** `L0 Continue`, `L1 Execution Adaptation`, `L2 Task Adaptation`, `L3 Partial Replanning`, `L4 Global Replanning` (cấp phạm vi logic chọn theo tối thiểu cần thiết, không đi tuần tự cứng).
- **Versioning, Delta & Tác động:** Phân biệt `ACTIVE` / `PROPOSED` / `SUPERSEDED`; ưu tiên thao tác delta (`ADD_TASK`..`UPDATE_VERIFICATION_REQUIREMENT`); phân tích tác động qua cả đồ thị lẫn quan hệ artifact/interface thực (`PRESERVED`, `REVALIDATION_REQUIRED`, `PARTIALLY_PRESERVED`, `REVISION_REQUIRED`, `SUPERSEDED`, `INVALIDATED`); đối chiếu thực thi đang chạy (không dừng bừa task độc lập; phối hợp safe point; đánh giá kết quả trễ theo tính tương thích).
- **Cổng, Đồng thời & Ngân sách:** `PlanRevisionAllowed` kiểm tra cấu trúc, DAG không chu trình, yêu cầu/tiêu chí bảo toàn, quyền, ngân sách, điều phối thực thi và phê duyệt; chống ghi đè khi hai proposal cùng xuất phát từ `V3`; chống dao động kế hoạch; tính toán chi phí điều chỉnh có điều kiện (chỉ số token minh họa không phải benchmark). **Làm rõ ngân sách (`VIII.12 §10`):** `VIII.12` **không** giới thiệu ngân sách tái lập kế hoạch mới và **kế thừa đầy đủ 5 ngân sách chia sẻ đã phê duyệt** trước đó (`Planning Revision = 5`, `Implementation Revision = 5`, `Dynamic Replanning = 3`, `Transport Retry = 3`, `Reassessment = 2`).
- **Rules, Verification & Unknowns:** `ADAPT-01–40`, `08.12/V01–30` (`NOT_EXECUTED`), `08.12/U01–20` (`UNVERIFIED`), 6 ví dụ minh họa.

### VIII.13 — Cross-task Integration & Product Assembly (`08.13-cross-task-integration-product-assembly.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Contract-driven Incremental Integration & Product Assembly*.
- **5 Mức tích hợp (`08.13/I0–I4`) & Hợp đồng:** `I0` Artifact Readiness → `I1` Component Integration → `I2` Feature Integration → `I3` Subsystem Integration → `I4` Product Assembly (chỉ áp dụng mức cần thiết). Hợp đồng giao diện (`integration contract`) có phiên bản, phân loại tiến hóa `compatible` / `conditionally compatible` / `breaking` / `unknown`, cấm sửa đơn phương contract dùng chung.
- **Truy xuất, Tích hợp tạm & Hội tụ Sản phẩm:** Đăng ký artifact theo ID/version/hash/contract/evidence/consumers; `IntegrationEligible`; tách `Provisional` / `Verified` / `Accepted` (**mock hay provisional không thay tích hợp thật**); báo cáo đa chiều tích hợp (`tasks` vs `component/feature/cross-feature integration` vs `product verification`). `ProductAcceptanceAllowed` bắt buộc qua kiểm định sản phẩm, hồi quy, phủ yêu cầu người dùng và không còn blocker; tách `assembly` / `acceptance` khỏi `packaging` / `delivery` / `deployment` / `release`.
- **Rules, Verification & Unknowns:** `INT-01–46`, `08.13/V01–36` (`NOT_EXECUTED`), `08.13/U01–25` (`UNVERIFIED`), 7 kịch bản minh họa.

### VIII.14 — Code Preservation & Workspace Management (`08.14-code-preservation-workspace-management.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Scope-aware Workspace Management & Verified Code Preservation*.
- **5 Mức cô lập (`08.14/W0–W4`) & Baseline:** `W0 Read-only`, `W1 Controlled shared workspace`, `W2 Task isolation`, `W3 Integration isolation`, `W4 Environment isolation` — là **cấp logic**, **không** bắt buộc Git Worktree (`WS-14`, `WS-15`: worktree không phải security sandbox và hỗ trợ Windows/Codex chưa kiểm chứng). Luôn ghi nhận `workspace_baseline` (staged/unstaged/untracked, user/agent/unknown ownership); dirty workspace vẫn hợp lệ nếu bảo vệ được thay đổi user; cấm tự động `reset`/`clean`/`stash`.
- **Phạm vi, Bảo vệ, Checkpoint & Rollback (`08.14/R0–R4`):** Ràng buộc file/thư mục/module/symbol và bảo vệ test thất bại (cấm xóa/sửa kỳ vọng test chỉ để pass); checkpoint rủi ro (`baseline`, `execution`, `verified`, `pre-integration`, `pre-risk`, `recovery` — nhớ Git checkpoint không hoàn tác được DB/API ngoài); `R0–R4` rollback có cổng bảo vệ user changes và đối chiếu trước khi ghi đè. Hợp nhất có kiểm soát (`Controlled merge`), kiểm tra target ngay trước lúc áp dụng (clean merge ≠ tương thích ngữ nghĩa), vòng đời dọn dẹp workspace an toàn. Thực thi VCP local commit theo cổng `VCP-P01–26`.
- **Rules, Verification & Unknowns:** `WS-01–56`, `08.14/V01–44` (`NOT_EXECUTED`), `08.14/U01–32` (`UNVERIFIED`), 8 kịch bản minh họa.

### VIII.15 — Unattended Execution & Human Intervention (`08.15-unattended-execution-human-intervention.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Unattended Execution & Selective Human Intervention* — chạy trọn workflow đã duyệt mà không hỏi xác nhận từng task, trong khi sự vắng mặt của người dùng **không bao giờ** mở rộng quyền hoặc ngân sách.
- **Hiện diện & Chế độ (`08.15/E0–E2`):** Tách Attendance (`AVAILABLE` / `UNAVAILABLE` / `UNKNOWN`; `RESPONSE_PENDING` chỉ theo từng request) khỏi `E0 Attended` / `E1 Unattended` / `E2 Restricted Execution`. Chặn phạm vi tối thiểu `08.15/B0–B4` (`nonblocking`, `operation`, `task`, `dependency group`, `entire workflow`), tiếp tục công việc độc lập an toàn qua Continuation Gate, cho phép việc có điều kiện (không chốt lựa chọn sản phẩm hay nghiệm thu sớm).
- **Can thiệp, Thông báo & An toàn Phản hồi:** 10 loại `CLARIFICATION..RECOVERY_DECISION`; ưu tiên `08.15/P0–P3` độc lập với `B0–B4`; khử trùng lặp theo quyết định/phạm vi/thẩm quyền/hiệu lực/nguyên nhân; im lặng ≠ đồng ý; không có timeout mặc định tự chấp thuận (chỉ áp dụng default đã duyệt trước nếu còn hợp lệ); xác thực responder, phạm vi yêu cầu, chống replay (`nonce`), chống mơ hồ (`YES` chung chung cho 3 request không hợp lệ). Kênh thông báo từ xa chưa chốt/chưa kiểm chứng (`UNVERIFIED`). `ReturnReport` dựa trên bằng chứng thật.
- **Rules, Verification & Unknowns:** `UE-01–70`, `08.15/V01–56` (`NOT_EXECUTED`), `08.15/U01–38` (`UNVERIFIED`), 9 kịch bản + mô phỏng 30 task (minh họa).

### VIII.16 — Persistence, Recovery & Continuity (`08.16-persistence-recovery-continuity.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Hybrid Persistence & Reconciliation-driven Continuity*.
- **Phân lớp dữ liệu (`08.16/D0–D3`) & Ý định ngoài:** `D0 ephemeral`, `D1 reconstructable`, `D2 durable`, `D3 recovery-critical` (không buộc 4 hệ lưu trữ). Lưu critical intent (`PREPARED` → `DISPATCHED` → `RUNNING` → `SUCCEEDED` / `FAILED` / `OUTCOME_UNKNOWN` → `RECONCILED` / `CANCELLED`) trước khi gửi lệnh ngoài; thiếu phản hồi ≠ chưa chạy; không hứa universal exactly-once cho thao tác ngoài; chống blind replay bằng đối chiếu trạng thái thực (`runtime`, `workspace`, `Git`, `external API`).
- **Phạm vi phục hồi (`08.16/RC0–RC4`) & Ngữ cảnh độc lập phiên (`08.16/CR0–CR3`):** `RC0` UI reconnect → `RC4` full workflow recovery (nhưng không re-execute task đã accepted & còn bằng chứng hợp lệ). Mất phiên vẫn tái tạo ngữ cảnh `CR0–CR3` (tóm tắt không thắng quyết định chính thức hay workspace thật). Bảo toàn worker lease/fencing & xác thực process ngoài vượt quá PID; khôi phục từng phần nếu DB hỏng nhẹ (cấm tự xóa sạch state); giữ nguyên Pause/Cancel/Revocation/Budgets; kiểm định lại workflow tạm nghỉ nhiều ngày (`long-term continuity`); Windows startup/sleep runtime giữ trạng thái `UNVERIFIED`.
- **Rules, Verification & Unknowns:** `PRC-01–76`, `08.16/V01–68` (`NOT_EXECUTED`), `08.16/U01–52` (`UNVERIFIED`), 12 kịch bản + mô phỏng 100 task (minh họa).

### VIII.17 — Execution Efficiency & Resource Management (`08.17-execution-efficiency-resource-management.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive Deterministic-first Resource Optimization* — tối ưu **tổng chi phí để đạt sản phẩm được chấp nhận** (kể cả rework, kiểm định, phục hồi), đặt sau các ràng buộc cứng về quyền, an toàn, mục tiêu, tiêu chí và bảo toàn code (`P1–P8`).
- **Phân loại & Hồ sơ:** Tài nguyên `AVAILABLE/CONSTRAINED/SATURATED/UNAVAILABLE/UNKNOWN`; Độ phức tạp `08.17/CX0–CX4` (tách khỏi Risk `RK0–5`); Nỗ lực logic `RE0–RE4` (không mặc định leo thang vì lỗi mạng); Ngữ cảnh `CT0–CT4` (từ irrelevant đến mandatory); Áp lực `08.17/RP0–RP3` (`normal..critical`); Hồ sơ `08.17/EP1–EP4` (`Economy/Balanced/Performance/Custom`, chưa chốt mặc định).
- **Đặt chỗ, Hạch toán & Trung thực số liệu:** Đặt chỗ tài nguyên trước dispatch, giải phóng khi xong/hủy (chờ không tự trừ vĩnh viễn, nhưng `UNKNOWN usage` giữ phần dự phòng tới khi đối chiếu), phân cấp hạch toán `operation → global` không đếm trùng; phân biệt soft threshold (cảnh báo/tối ưu) vs hard threshold (chặn, cấm tự mua gói/đổi provider trái phép); xác thực GPU/driver/CUDA thật (GPU tích hợp ≠ CUDA). Mọi con số mô phỏng (`710k -> 530k`, `88.75%` ngữ cảnh ban đầu) là **minh họa giả định**, tuyệt đối không coi là kết quả đo hay benchmark (`DEC-039`, `ERM-82`).
- **Rules, Verification & Unknowns:** `ERM-01–83`, `08.17/V01–80` (`NOT_EXECUTED`), `08.17/U01–60` (`UNVERIFIED`), 14 kịch bản + mô phỏng 100 task.

### VIII.18 — Unified Autonomous Execution Coordination (`08.18-unified-autonomous-execution-coordination.md`)
- **Quyết định Option C (`APPROVED`):** *Bounded Adaptive State-driven Unified Autonomous Execution Coordination*.
- **7 Tầng logic, 14 Bất biến, `PH0–PH7` & 15 Miền trạng thái:**
  - 7 tầng logic (trách nhiệm, không phải 7 service): Objective & Authority; State & Policy; Planning & Coordination; Execution; Assurance; Adaptation & Recovery; Product Completion.
  - Thứ tự đánh giá chính sách `PH0` (Runtime safety & mandatory restrictions) → `PH1` (User authority & permission) → `PH2` (Approved product reqs) → `PH3` (Acceptance & quality) → `PH4` (Execution mode & delegation) → `PH5` (Resource & failure budgets) → `PH6` (Workflow & scheduling) → `PH7` (Efficiency preferences) — đánh giá tuần tự, mọi điều kiện bắt buộc đều phải thỏa.
  - 15 miền ủy quyền (`objective..product`) có **Single Writer per domain** qua transition tuần tự/nguyên tử; tách `Command` / `Event` / `Evidence` / `Decision` / `Transition`.
- **Vòng đời hợp nhất, An ninh & Hoàn tất (`UCC01–14`):**
  - Vòng đời logic `DRAFT → ASSESSING → AWAITING_APPROVAL → APPROVED → ACTIVATING → ACTIVE → WAITING → PAUSING → PAUSED → RECOVERING → FINALIZING → COMPLETED / FAILED / CANCELLED` ánh xạ vào lifecycle sẵn có (Module IV), không dựng state machine cạnh tranh.
  - Bảo vệ chống tiêm lệnh (`UEC-87`: comment source, README, tool output, API response, web, log, plan sinh ra bởi model không có thẩm quyền cấp quyền).
  - Ràng buộc cứng **Mandatory Codex Final Workflow Review (`UEC-82`, `DDS-P25`)** & cổng hoàn tất workflow (`UEC-81` + `VII.16:UCC01–14`), tách rạch ròi `Completed` khỏi `Deploy`/`Publish`/`Release`.
- **Rules, Verification & Unknowns:** `UEC-01–90`, `08.18/V01–90` (`NOT_EXECUTED`), `08.18/U01–68` (`UNVERIFIED`), 15 kịch bản + mô phỏng tổng hợp VidiApp 150 task (minh họa).

---

## 4. Đối chiếu Xuyên Học phần (`I–VII + VCP`), Mâu thuẫn & Yêu cầu Migration

### 4.1. Độ nhất quán với Modules I–VII & VCP Addendum
- **Modules I & II (Roles & Routing):** Tương thích chặt chẽ — giữ nguyên 14 roles, 5 slot (`SL01–05`), `Sol Low` cố định, cấm tự chứng nhận độc lập qua `/clear`/đổi model (`VI.8`, `08.06`), không xây benchmark model nội bộ (`DEC-039`, `08.17`).
- **Module III (Planning System):** Tương thích với planning depth, DAG có phiên bản, `Technical Approval ≠ User Approval ≠ Activation ≠ Readiness` (`08.02`, `08.03`), bảo vệ baseline và `Planning Revision = 5`, `Dynamic Replan = 3` (`III.10`, `III.12`), kết hợp logical commit boundaries.
- **Modules IV & V (Lifecycle & Context):** Tương thích mô hình 4 thực thể (`Task/Assignment/Attempt/Runtime`), tách trạng thái kết thúc, chia sẻ 1 coordinator duy nhất (không tách context scheduler hay lifecycle engine riêng), reference-first context + targeted invalidation (`V.12`, `08.10`, `08.16`).
- **Modules VI & VII (QA, Decision & Escalation):** Tương thích `MSQA`, `Cross-task Coordinated Modification` (`BAA-P27` / `VI.16:CTM`), `DDS-P25` Final Workflow Review bắt buộc, `UAM-P29` điều kiện gợi ý từ Codex, `P ∩ W ∩ T ∩ R ∩ A ∩ E`, `DP0–DP4`, Chat/UI chung bản ghi tin cậy, và đồ thị UI read-only.

### 4.2. Điểm khác biệt & Mâu thuẫn ghi nhận (Không tự ý quyết định kiến trúc mới)

| Vấn đề | Tham chiếu chính xác | Phân loại & Đề xuất xử lý chờ User/Codex chốt |
|---|---|---|
| **1. Ngân sách `VIII.12` vs 5 Ngân sách chia sẻ (`III–VII + VIII.1–8`)** | `08.12 §10` dòng 57 (*"No new numeric replanning budget is approved"*) đối chiếu với `III.10`, `III.12`, `IV.8`, `VII.16` và `08.01–08.08` (*5 ngân sách: Planning 5, Impl 5, Replan 3, Retry 3, Reassess 2*) | **Đã làm rõ nhất quán (không phải mâu thuẫn mới):** `VIII.12` không tạo ngân sách mới riêng cho `VIII.12` và **kế thừa trọn vẹn cả 5 ngân sách chia sẻ đã duyệt** (`5 / 5 / 3 / 3 / 2`). |
| **2. Quy tắc Git Live vs V2 VCP Handler** | Live `AGENTS.md` (Mục 2.2–2.3) & `ANTIGRAVITY.md` (Mục 1–2) giao `git add`/`git commit` thủ công cho Codex khi User cho phép vs `VCP-P01–26`, `VI.14`, `08.08/APO-R43–48`, `08.14` (giao scoped local staging/commit cho **Bridge Rust Handler** sau đủ cổng VCP) | Bảo toàn nguyên vẹn `AGENTS.md`/`ANTIGRAVITY.md` hiện hành; ghi nhận thành **nghĩa vụ migration cho Module IX / V2** (chưa áp dụng). |
| **3. Concurrency có điều kiện vs Chuẩn nền tuần tự** | `08.01/AEA-R15`, `08.05/ATS-R30`, `08.07/ARS-R22` (Sequential baseline) vs `08.17/ERM-37–39`, `08.18/UEC-34–35` (Bounded adaptive concurrency) | Khác biệt phạm vi, không mâu thuẫn: tuần tự là chuẩn nền; chồng lấn có điều kiện chỉ hợp lệ khi chính sách, cô lập, tài nguyên, ownership và runtime thực tế đều xác nhận an toàn (`UNVERIFIED`). |
| **4. Các điểm mở kế thừa từ I–VII & VIII.17** | `DECISION_LOG.md` (mục Proposed/Unresolved): hòa giải `R0` delegated acceptance với quyền nghiệm thu Codex; ngoại lệ đổi session ID khi `/clear`; giá trị số cụ thể cho `EP1–EP4`, ngưỡng tài nguyên/lưu trữ (`08.17 §14,18`, `08.14 §11`) | **Giữ nguyên trạng thái mở (`UNDECIDED` / `UNVERIFIED`)**, không tự bịa giá trị mặc định. |

### 4.3. Yêu cầu Migration cho Tương lai (Module IX — Chưa áp dụng lên Rule Live)
1. **Cập nhật `AGENTS.md` & `ANTIGRAVITY.md` trong Module IX khi kích hoạt Bridge V2:** Bổ sung vai trò **Rust Bridge Coordinator** và 4 AGY slots (`Neon`, `Hydrogen`, `Carbon`, `Flexible`) thay cho luồng thủ công `Codex–Carbon` đơn lẻ khi vận hành qua Bridge; cấp quyền scoped local staging/commit chỉ cho Bridge VCP handler dưới 12/20 cổng VCP (giữ nguyên cấm Executor tự stage/commit và cấm auto push/pull/reset/clean/history rewrite).
2. **Đồng bộ Module IX (`Agent Rules`) & Module X (`Application Design`):** Chuẩn hóa hợp đồng schema/SQLite thực tế sau khi thực hiện V1 Audit riêng và kiểm chứng các ẩn số kỹ thuật runtime (`POC-01`..`POC-60`). Quy tắc live hiện hành tuyệt đối không bị chỉnh sửa trong đợt tích hợp tài liệu này.

### 4.4. Ghi nhận hiện trạng thay đổi mã nguồn trước `18:54:16` (Read-Only Inspection)
- Trong lượt thực thi trước đó (`18:33`–`18:48` cùng ngày, theo yêu cầu triển khai trước khi nhận chỉ thị `DOCUMENTATION ONLY` lúc `18:54:16`), đã phát sinh thay đổi trên **10 file Rust** tại `crates/bridge-core/src/` (5 module mới: `execution_modes.rs`, `verification.rs`, `vcp.rs`, `intervention.rs`, `resources.rs`; 5 module sửa: `lib.rs`, `tool_permissions.rs`, `storage.rs`, `state_machine.rs`, `orchestrator.rs`).
- Toàn bộ 10 file trên được giữ nguyên trên đĩa (không revert, xóa, stage, commit hay chỉnh sửa thêm); các file đó **không** được coi là kết quả audit V1 hay bằng chứng xác nhận cho nhiệm vụ tài liệu Module VIII này.

---

## 5. Truy xuất Nguồn gốc (21 File Nguồn & SHA-256)

| File (`C:\Users\ADMIN\Downloads\`) | Bytes | SHA-256 |
|---|---:|---|
| `08.00-autonomous-execution-unified-specification.md` | 337,992 | `03fd13b909b37b890b0123797ea8b724d6888922a3e794050ad1fd78fa1de136` |
| `08.00-hydrogen-integration-prompt.md` | 5,148 | `b9d6ea6feaff2dab1d9dd0c23aa373359a88dac83d0129105e86abc8e6a24aae` |
| `08.00-requirement-traceability-matrix.md` | 139,432 | `e5f57fd1390fb74f910c86cefd3a181bbb97e9e6f27d6d072f0c235cf5a4415d` |
| `08.01-autonomous-execution-architecture.md` | 17,258 | `f7495b56dc15c38145ddf93ff16f64cd16f1105fef518d93c3b6b57ebc359136` |
| `08.02-autonomy-levels-execution-modes.md` | 14,552 | `e66aad1273b7c2ed1193f413675d82d1e02ddb0107a30227fe5f649a043edcab` |
| `08.03-autonomous-workflow-activation-readiness.md` | 19,715 | `a59fa1f2ef7f42c9875774380bf7009fc79e0d3051f2073f72b1fdf363deeae3` |
| `08.04-autonomous-execution-loop.md` | 21,813 | `4a1fcabf74c12522e7990454b95694bebd00a35b7c5bb45ef9c4ef91e98255c9` |
| `08.05-autonomous-task-scheduling-progression.md` | 15,113 | `1045acb99515f1fe92a6d66119e2bf0a6b6ed423f2ef42c32f1d82de69190832` |
| `08.06-autonomous-agent-assignment-handoff.md` | 18,359 | `0ef2feeba5ddb4437f2374415961cf2d3e7ca4fd0722acb005b7a758140ca865` |
| `08.07-autonomous-runtime-session-orchestration.md` | 16,874 | `f02915fea6aa50eeb66ab48f6f0e6a888713975512ad772e7f2c1db7fe922441` |
| `08.08-autonomous-permission-operation-handling.md` | 14,314 | `bd5d25230a4753d72f26a687e080836113656a9fc374dd7754dec80d7a0db0d7` |
| `08.09-autonomous-execution-monitoring-progress-tracking.md` | 9,284 | `b82be232effdb2190c38692f47c7ec8d13c86fd6b12d166a4e2c28fe9006c188` |
| `08.10-autonomous-result-processing-quality-control.md` | 9,982 | `f4267f1ee7404d0304d7c2f3ce8db3423ec3565802c2299ee1e7bc931d308178` |
| `08.11-autonomous-failure-handling-self-correction.md` | 12,735 | `7f7aae6d5d0d24fb4d9863310adf3badfc3476a8744c0addb1eea7176d6140cb` |
| `08.12-autonomous-adaptation-dynamic-replanning.md` | 19,017 | `f475fa2f4b6a2fae094cd5c1700da569d1ac3b31144d517ae7a7a2f944dd369a` |
| `08.13-cross-task-integration-product-assembly.md` | 25,325 | `dfdc85e7b74bd4263bf9e35eb4e721d935e32042629f69b482c20bdaab5133eb` |
| `08.14-code-preservation-workspace-management.md` | 22,570 | `22546bc1e87cda90d762426b91181a630ba90fd03a50f97f56bc09c6a3f75b65` |
| `08.15-unattended-execution-human-intervention.md` | 21,987 | `66397549c83f1b95f5ed38f1e67a92627a193782a4bf976135e1574cc4d9d85f` |
| `08.16-persistence-recovery-continuity.md` | 25,201 | `e967e31e1914ebfa56a942a7ad17401304b1bdb5a850c9d25f238e5ca63682a4` |
| `08.17-execution-efficiency-resource-management.md` | 22,307 | `01018f157f3f79cece4eaa119896f631a92d2eec1d90f1c00675474cd21a6919` |
| `08.18-unified-autonomous-execution-coordination.md` | 28,304 | `439a1a90bdec3ac09fc7893d23a7d3fa5d6471eb34f861fc0e44a4a7c8c5bcba` |
