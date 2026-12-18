# VI — Quality Assurance (Option C: Unified Specification)

**Trạng thái:** APPROVED — **16/16 tiểu mục (`VI.1`–`VI.16`)**, phương án **Option C** (`Bounded Adaptive Evidence-driven Quality Assurance`).  
**Kiến trúc hợp nhất (`VI.16`):** **Bounded Adaptive Lifecycle-integrated Quality Assurance Coordination** — Rust Bridge điều phối tất định toàn bộ `VI.1`–`VI.15` thông qua kiến trúc vòng đời, định tuyến, kế hoạch và ngữ cảnh sẵn có (Modules I–V) cùng phụ lục **Verified Incremental Code Preservation (VCP)**.  
**Phạm vi tài liệu:** Đặc tả nghiên cứu định hướng triển khai (implementation-oriented research specification). **Không phải** báo cáo kiểm chứng runtime, kết quả audit V1 hay quyền sửa source code. Toàn bộ các `TU` (Technical Unknowns) giữ trạng thái **UNVERIFIED**; toàn bộ `FC` (Functional Checks) là yêu cầu kiểm chứng triển khai tương lai, không phải bộ test chạy lặp lại cho mọi task.

---

## 1. Mục tiêu, Ranh giới Thực thể & 15 Bất biến Kiến trúc

### 1.1. Tách biệt khái niệm bắt buộc
Phân biệt nghiêm ngặt các tầng sau (tuyệt đối không gộp hay đánh đồng):
- **QA vs QC vs Verification vs Validation vs Testing vs Review:** QA quản trị quy trình chất lượng; QC kiểm soát đầu ra cụ thể; Verification kiểm tra theo đặc tả/tiêu chí đã duyệt; Validation kiểm tra đáp ứng nhu cầu thực tế của người dùng; Testing thực thi kiểm thử hành vi; Review đánh giá code/thiết kế/bằng chứng.
- **5 Trạng thái kết thúc / phê duyệt độc lập (`VI.1`, `VI.11`, `VI.15`):**
  1. **Verification `PASS`** (bằng chứng kỹ thuật đạt cho ứng viên/tiêu chí) ≠
  2. **Technical Acceptance (`ACCEPTED`)** (quyết định kỹ thuật hợp lệ của Codex hoặc chính sách ủy quyền tất định) ≠
  3. **User Acceptance** (quyền phê duyệt sản phẩm/mục tiêu tối hậu của Người dùng) ≠
  4. **Code Preservation (`VCP`)** (local commit có kiểm chứng tại ranh giới logic) ≠
  5. **Completion (`COMPLETED`)** (hoàn tất nghĩa vụ vòng đời, phụ thuộc, persistence và đối chiếu runtime).

### 1.2. 15 Bất biến Kiến trúc Bắt buộc & Triết lý Thực dụng (Personal-Use)
1. **Deterministic-first Rust Bridge coordination:** Rust kiểm tra tất định tham chiếu, hash, schema, diff, exit code, participation history, scope, authorization, budgets, gates và reconciliation; chỉ gọi AI khi cần đánh giá ngữ nghĩa, chẩn đoán phức tạp hoặc trọng tài.
2. **Adaptive, risk-driven verification:** Chọn độ sâu (`VD0–VD4`) và phạm vi (`VSL0–VSL5`) trực tiếp theo rủi ro và tác động; không dùng thang leo cố định hay bắt mọi task chạy full verification.
3. **Requirement-driven quality obligations:** Mọi nghĩa vụ chất lượng xuất phát từ yêu cầu gốc, quy tắc bắt buộc và tiêu chí đã duyệt (`VI.4`); không tự ý hạ tiêu chí hoặc biến sở thích cá nhân của reviewer thành chuẩn bắt buộc.
4. **Evidence-first & candidate-bound evidence:** Báo cáo của Executor (`Agent Report` / `Claim`) không phải bằng chứng xác thực (`VI.9`). Mọi bằng chứng gắn chặt `candidate_ref`, `environment` (`STATIC`, `MOCK`, `SIMULATED`, `LOCAL_REAL`, `INTEGRATION_REAL`, `EXTERNAL_REAL`), và `requirement@version`. `PASS` của ứng viên A không tự động áp cho ứng viên B (`V.12`).
5. **Participation-aware independent verification (`VI.8`):** Kiểm tra lịch sử tham gia (`PT01–16`, `PL0–5`); reset phiên (`/clear`), `compact` hay đổi model/role **không** xóa lịch sử tham gia; Executor tuyệt đối không tự kiểm định/tự nghiệm thu/tự commit.
6. **Mandatory cross-validation khi kích hoạt (`MCT01–10`):** Thay đổi về bảo mật, xác thực/phân quyền, license/subscription, cơ chế tự nghiệm thu, lock/concurrency, mất dữ liệu hoặc mức rủi ro bắt buộc đều phải có xác minh chéo độc lập (Secondary Review) và quyết định kỹ thuật theo chính sách.
7. **Minimum Sufficient Quality Assurance (`MSQA`):** Phối hợp đồng bộ `MSQ` (`VI.2`), `MSV` (`VI.3`), `MSE` (`VI.9`), `MSA` (`VI.11`), `MSPQ`/`MSPV` (`VI.15`), `MSRP` (`VI.13`) — dừng kiểm chứng thừa ngay khi mọi nghĩa vụ bắt buộc, tính độc lập, bằng chứng, hồi quy và hòa giải xung đột đều đạt bằng **logical AND** (cấm tính điểm trung bình trọng số để bù trừ lỗi chặn).
8. **Shared lifecycle & revision budgets (`IV.8`, `VI.12`, `VI.16`):** Planning revision (`5`), Shared implementation revision (`5` cho mỗi root task + execution cycle, không tính lần triển khai đầu), Dynamic structural replanning (`3`), Transport retry (`3`). Đánh giá lại bắt buộc (`Mandatory Reassessment`) sau **2 lần sửa tương tự thất bại** (hoặc sớm hơn nếu rủi ro cao). Không tách ngân sách QA riêng; không reset ngân sách khi đổi agent, model, tách task hay sửa xuyên task.
9. **Technical acceptance authority separation (`VI.11`):** Tách `AA01` (Delegated Deterministic Policy có điều kiện `AAE01–12`), `AA02` (Codex Technical Authority cho `CAT01–12`), và `AA03` (User Product Authority cho `UAT01–08`).
10. **User product authority preservation:** Mục tiêu sản phẩm, mở rộng scope/budget ngoài ủy quyền và `User Acceptance` luôn thuộc quyền Người dùng.
11. **Verified Incremental Code Preservation (`VI.14`):** Commit cục bộ theo ranh giới logic sau Technical Acceptance + đủ cổng VCP; tuyệt đối không `push`/`pull`/rollback tự động.
12. **Workflow-level & product-level quality verification (`VI.15`):** Tất cả task đạt `PASS` vẫn **không** đồng nghĩa sản phẩm đạt — phải kiểm chứng hợp đồng tích hợp (`ID01–16`), kịch bản end-to-end (`E2E01–16`), tính sẵn sàng thực tế (`PRD01–14`) và tác động tích lũy.
13. **Sequential Agent Execution & Single Writer:** Mọi agent (kể cả read-only reviewer và Codex) chạy tuần tự; giữ khóa Single Writer cho đến khi tiến trình/child process đã đối chiếu an toàn.
14. **Durable operation intent & reconciled recovery:** Lưu ý định thao tác bền vững trước khi chạy lệnh ngoài (test, commit); khi khởi động lại phải đối chiếu `HEAD`/index/tree/tiến trình con trước khi thử lại — **không blind replay**.
15. **Practical-first Personal Application Constraints:** Không tạo QA AI Agent riêng, không tạo QA scheduler/lifecycle/state machine/database/budget riêng, không tạo hệ thống benchmark/weighted scoring nội bộ hay hạ tầng QA enterprise. Các thành phần logic dưới đây là *trách nhiệm trong Rust Bridge*, không yêu cầu tách service vật lý.

---

## 2. Quy chuẩn Namespace (Qualifying Cross-Section IDs)

Mỗi tiểu mục `VI.1`–`VI.16` sở hữu bộ `FC01..` và `TU01..` cục bộ riêng. Ngoài ra, một số tiền tố catalog được tái sử dụng giữa các tiểu mục và **bắt buộc phải định danh theo dạng `VI.x:<ID>`** khi trích dẫn chéo trong đặc tả/code:

| Tiền tố trùng | Ý nghĩa theo tiểu mục |
|---|---|
| `CAT` | `VI.11:CAT01–12` (Codex Decision Triggers) vs `VI.13:CAT01–07` (Change Attribution Types) |
| `CIF` | `VI.9:CIF01–16` (Candidate Identity Fields) vs `VI.14:CIF01–14` (Commit Intent Fields) |
| `DRF` | `VI.12:DRF01–36` (Defect Resolution Fields) vs `VI.15:DRF01–14` (Delivery Report Fields) |
| `ERG` | `VI.3:ERG01–10` (Evidence Reuse Gates) vs `VI.9:ERG01–12` (Canonical Reuse Gates) vs `VI.12:ERG01–10` (Local Reuse Gates) |
| `ID` | `VI.8:ID01–12` (Independence Dimensions) vs `VI.15:ID01–16` (Integration Dimensions) |
| `PET` | `VI.9:PET01–12` (Preservation Evidence Traceability) vs `VI.15:PET01–14` (Product Evidence Types) |
| `PRC` | `VI.13:PRC01–10` (Protected Context Fields) vs `VI.15:PRC01–10` (Product Requirement Coverage) |
| `PVF` | `VI.15:PVF01–12` (Product Verification Factors) vs `VI.15:PVF01–32` (Product Verification Record Fields) |
| `RCE` | `VI.4:RCE01–10` (Requirement Compliance Evidence) vs `VI.12:RCE01–10` (Root Cause Evidence) |
| `RCG` | `VI.4:RCG01–14` (Requirement Compliance Gates) vs `VI.13:RCG01–10` (Regression Comparison Gates) |
| `RFT` | `VI.3:RFT01–12` (Risk Floor Triggers) vs `VI.6:RFT01–08` (Refactoring Types) |
| `PRD` / `CHT` | `VI.15:PRD01–14` (Readiness Dimensions ≠ `III` planning depth); `VI.13:CHT01–16` (Change Types ≠ `V.11:CHT01–16` Context Handoff Types) |

---

## 3. Đặc tả Chi tiết 16 Tiểu mục (`VI.1` – `VI.16`)

### VI.1 — Quality Assurance Architecture (`06.01-quality-assurance-architecture.md`)
- **Kiến trúc:** Bounded Adaptive Evidence-driven QA Architecture; gắn chặt vào vòng đời Task (Module IV) với 5 cấp phạm vi `QAL0–QAL4` (Assignment → Product) và 10 miền chất lượng `QAD01–QAD10`.
- **Mô hình vận hành:** Kích hoạt theo sự kiện `QAT01–QAT16` → phân giải hành động `QAA01–QAA18` dựa trên 14 yếu tố `QSF01–QSF14` → đánh giá 16 cổng `QAG01–QAG16` → kết quả `QAO01–QAO10` (`ACCEPTANCE_READY`, `REVISION_REQUIRED`, `VERIFICATION_REQUIRED`, `EVIDENCE_INSUFFICIENT`, `INDEPENDENCE_CONFLICT`, `REVALIDATION_REQUIRED`, `TECHNICAL_DECISION_REQUIRED`, `AUTHORIZATION_REQUIRED`, `BLOCKED`, `UNKNOWN`). Lưu trữ tham chiếu bản ghi `QRF01–QRF20`.
- **Trách nhiệm logic (10 vai trò trong Rust):** Quality Assurance Coordinator, Quality Requirements Resolver, Verification Strategy Resolver, Verification Coordinator, Quality Evidence Manager, Finding Manager, Quality Gate Coordinator, Correction Coordinator, Acceptance & Preservation Adapter, Quality Trace Recorder.
- **Policies & Rules:** `QAA-P01–P26`, `QAA-R01–R56`, `VI.1:FC01–24`, `VI.1:TU01–12`.

### VI.2 — Quality Dimensions & Standards (`06.02-quality-dimensions-standards.md`)
- **Kiến trúc:** Bounded Adaptive Requirement-driven Quality Standards (`QD01–QD18`, Code Quality Catalog `CQS01–CQS12`). Áp dụng thực dụng KISS/YAGNI/DRY — không ép độ dài hàm, % coverage, pattern thừa hoặc sửa technical debt ngoài phạm vi.
- **Phân loại & Áp dụng:** Phân biệt Classification (`QSC01–05`: MANDATORY / CONDITIONAL / RECOMMENDED / OPTIONAL / INFORMATIONAL) khỏi Applicability (`QSA01–05`: APPLICABLE / NOT_APPLICABLE / CONDITION_PENDING / UNKNOWN / CONFLICTED); `UNKNOWN` ≠ `NOT_APPLICABLE`. Nguồn chuẩn `QSS01–10`, 6 cấp phạm vi `QSL00–05`, 12 chuẩn nền bắt buộc `MQB01–12`.
- **Minimum Sufficient Quality (`MSQ`):** Trạng thái đủ (`QSO01–08`); `IMPROVEMENT_AVAILABLE` (`QSO05`) có thể đồng thời tồn tại với `SUFFICIENT` (`QSO01`) mà không chặn nghiệm thu. Chỉ số thụ động `QM01–10`, thao tác `QOP01–10`, cổng bộ chuẩn `QSG01–12`, bản ghi `QSR01–18`.
- **Policies & Rules:** `QDS-P01–P26`, `QDS-R01–R56`, `VI.2:FC01–24`, `VI.2:TU01–12`.

### VI.3 — Quality Risk & Verification Strategy (`06.03-quality-risk-verification-strategy.md`)
- **Kiến trúc:** Bounded Adaptive Risk-driven Verification Strategy. Rủi ro (`QR01–16`), yếu tố rủi ro (`QRF01–16`), nguồn đánh giá (`QRS01–10`), và 12 nhóm kích hoạt sàn rủi ro (`RFT01–12`: Auth/Authorization/Security/DataLoss/Dependencies/Permission/AutoAccept/Locks/Persistence/MandatoryRules/CriticalInvariants/HighSideEffects).
- **Chọn chiến lược trực tiếp:** Ánh xạ tham khảo từ `RK0–RK5` → `VD0–VD4` trên 6 phạm vi `VSL0–5` và 8 phương pháp `VM01–08` (`STATIC`, `MOCK`, `SIMULATED`, `LOCAL_REAL`, `INTEGRATION_REAL`, `EXTERNAL_REAL`). Profile `VSP01–06`, yếu tố chọn `VSF01–14`, 10 chiều bao phủ `VC01–10`, 10 kỹ thuật tối ưu `VCO01–10`.
- **Thích ứng & MSV:** Kích hoạt thích ứng `VAT01–12` → hành động `VAA01–10`. Dừng tại `MSV` (`VSG01–12` đạt hết) với kết quả `VSO01–10`. Ghi nhận bản ghi `QRR01–14`, `VSR01–24`, thao tác `VSOP01–12`, cổng `VVG01–14`. Phân biệt lỗi công cụ/môi trường kiểm định khỏi lỗi triển khai.
- **Policies & Rules:** `QVS-P01–P26`, `QVS-R01–R56`, `VI.3:FC01–24`, `VI.3:TU01–12`.

### VI.4 — Requirement Compliance Verification (`06.04-requirement-compliance-verification.md`)
- **Kiến trúc:** Bounded Adaptive Traceability-driven Requirement Compliance. Truy xuất hai chiều có giới hạn `UR → REQ → DES → TASK → AC → IMP → EV → DEC → VCP` (không ép truy xuất từng dòng code hay graph DB riêng).
- **Danh mục & Kiểm tra:** 10 nguồn `RCS01–10`, tính áp dụng `RAO01–06`, 12 quan hệ `RTR01–12`, độ mịn `RTG0–5`, 12 chiều tuân thủ `RCD01–12`, 14 loại vi phạm `RVT01–14`, 10 điểm phát hiện trôi yêu cầu `RDP01–10`, 10 bước kiểm tra `RVM01–10`, 8 cổng độ đầy đủ tiêu chí `AAG01–08`.
- **Đánh giá & Kết quả:** Trạng thái tuân thủ `RCS-V01–10`, chế độ tổng hợp `RAM01–05` (tuyệt đối không tự đổi `AND` thành `OR`), kết quả scope `SCO01–07`, biến động yêu cầu `RCT01–10` → tác động `RCI-V01–06`, ngữ cảnh kiểm định `RVCF01–14`, bằng chứng `RCE01–10`, cổng `REG01–10` & `RCG01–14`, kết quả thao tác `RCO01–10`, hành động `RCA01–10`, bản ghi `RCFR01–24`, thao tác `RCOP01–12`, chỉ số `RCM01–08`.
- **Policies & Rules:** `RCV-P01–P26`, `RCV-R01–R56`, `VI.4:FC01–24`, `VI.4:TU01–12`.

### VI.5 — Functional & Behavioral Verification (`06.05-functional-behavioral-verification.md`)
- **Kiến trúc:** Bounded Adaptive Behavior-driven Verification. Kỳ vọng hành vi lấy từ nguồn chuẩn `FBS01–10` (không lấy hành vi đang chạy làm chuẩn), mô hình hóa qua `BCF01–16`.
- **Chiều kiểm chứng & Sai lệch:** 10 chiều chức năng `FVD01–10`, 16 chiều hành vi `BVD01–16`, 8 bất biến `BIT01–08`, 10 phương pháp so sánh `BCM01–10`, bản ghi quan sát `BOR01–15`, 14 loại sai lệch `BMT01–14`.
- **Kịch bản & Hành vi đặc thù:** 18 loại kịch bản `FVS01–18` (`SDF01–14`, `SSF01–12`), kiểm tra chuyển trạng thái `STV01–12`, cổng môi trường `REG-F01–12`, trigger runtime `RRT01–12`, phương pháp quan sát `ROM01–12`, kiểm tra UI `UBD01–10` / `UVM01–08`, tích hợp `IVD01–10`, bất đồng bộ `ABV01–10`, hủy bỏ `CVO01–08`, phục hồi `RVO01–08`. Ngữ cảnh `BVCF01–14`, bằng chứng `FBE01–12`, cổng `FBG01–16`, hành động `BRA01–10`, bản ghi `FBFR01–24`, thao tác `FBOP01–14`, chỉ số `FBM01–08`, tối ưu `VOM01–10`.
- **Policies & Rules:** `FBV-P01–P26`, `FBV-R01–R56`, `VI.5:FC01–28`, `VI.5:TU01–14`.

### VI.6 — Code Quality & Architecture Review (`06.06-code-quality-architecture-review.md`)
- **Kiến trúc:** Bounded Adaptive Scope-aware Code & Architecture Review. Dùng `R0–R4` chọn trực tiếp độ sâu review theo rủi ro/tác động, tách khỏi `VD0–4`.
- **Kiểm tra Code, Kiến trúc & Bảo mật:** Nguồn `CRS01–10`, 16 chiều code `CQD01–16`, độ phức tạp `CCF01–10`, 10 phạm vi review `RSC01–10` (`RSF01–12`), 14 chiều kiến trúc `ARD01–14` (`ACS-A01–08`, invariants `BAI01–14`, vi phạm `AVT01–12`), kiểm tra state `SMR01–10`, lỗi `EHR01–10`, tài nguyên `RMR01–10`, dependency `DRD01–10` (tuân thủ chính sách `DP0–DP4`), interface `IRC01–10`, bảo mật `SRD01–10`, nợ kỹ thuật `TDC01–08` (`TDF01–12`).
- **Findings & Refactoring:** `CRF01–16`, chặn `FBF01–10`, bằng chứng `CFE01–10`, phương pháp `CRM01–10`, ngữ cảnh `RCF01–16`, refactoring `RFT01–08` / an toàn `RSR01–10`, dừng review `RST01–08`, bằng chứng `CRE01–10`, cổng `CRG01–16`, hành động `CRA01–12`, bản ghi `CRR01–24`, thao tác `CROP01–14`, chỉ số `CRM-M01–08`.
- **Policies & Rules:** `CQA-P01–P26`, `CQA-R01–R56`, `VI.6:FC01–28`, `VI.6:TU01–14`.

### VI.7 — Test Strategy & Execution (`06.07-test-strategy-execution.md`)
- **Kiến trúc:** Bounded Adaptive Evidence-driven Testing. Oracle phải bắt nguồn từ kỳ vọng chuẩn (`TOS01–08`), Executor không được hạ ngưỡng assertion để giấu lỗi (`TSE-R12`). Không ép % code coverage phổ quát (`TSE-R07`).
- **Phân loại & Thực thi:** 6 cấp kiểm thử `TL01–06`, 18 loại test `TT01–18`, chế độ `TEM01–06`, yếu tố chọn `TSF01–16`, kế hoạch `TPF01–18`, test case `TCF01–18`, kịch bản `TSC01–18`, kiểm tra chất lượng test `TQC01–12`, tái sử dụng test sẵn có `ETD01–08` (`TRC01–08`), môi trường `TER01–12` / `TEG01–12`, bảo vệ dữ liệu `TDP01–08`, quan sát `TEO01–14`, kết quả `TRF01–20`, phân loại lỗi test `TFC01–12` (tách lỗi implementation / lỗi test / lỗi môi trường), bao phủ `TCD01–10`, yếu tố hồi quy `RTF01–10`, bằng chứng `TET01–12`, gián đoạn `TIT01–08` → phục hồi/dọn dẹp `TCR01–08`, cổng `TG01–16`, điều kiện dừng `TST01–08`, thao tác `TOP01–16`, chỉ số `TM01–08`.
- **Policies & Rules:** `TSE-P01–P26`, `TSE-R01–R56`, `VI.7:FC01–30`, `VI.7:TU01–16`.

### VI.8 — Independent Verification & Cross-validation (`06.08-independent-verification-cross-validation.md`)
- **Kiến trúc:** Bounded Adaptive Participation-aware Independent Verification. Bảo vệ tính độc lập xuyên suốt qua `ID01–12`, lịch sử tham gia (`PT01–16`, `PS01–08`, `PHF01–18`), kiểm tra hợp lệ `IEC01–16` (`ELIGIBLE`..`NOT_APPLICABLE`; thiếu lịch sử = không xác nhận hợp lệ).
- **Blind-first & Cross-validation:** Profile `IVP01–07` (`IVF01–16`). Review độc lập nhận nguyên yêu cầu/tiêu chí/candidate (`IVCF01–18`, hạn chế `VAR01–12`) và ẩn trước tự đánh giá của Executor; chống 12 thiên kiến `VBT01–12` bằng `BMM01–12` (cấm reviewer shopping `IVC-R37`). Kiểm tra chéo qua `CVM01–10` khi kích hoạt `MCT01–10` (bắt buộc) hoặc `CCT01–12` (có điều kiện).
- **Xung đột & Trọng tài:** Ghi nhận `IVRF01–24`, kiểm chứng bằng chứng `IEC-E01–12`, phân giải xung đột `VCT01–12` qua `CRM01–10` (cấm bỏ phiếu đa số). Trọng tài `AR0–AR4`, quyết định Codex `CAD01–08`, kết quả `ARO01–10`, điều kiện kiểm định lại `REC01–10`, cổng `IVG01–16`, điều kiện dừng `IVST01–10`, điều kiện VCP `ICPC01–12`, thao tác `IVO01–16`, tối ưu `VOM01–10`, chỉ số `IVM01–08`.
- **Policies & Rules:** `IVC-P01–P26`, `IVC-R01–R56`, `VI.8:FC01–30`, `VI.8:TU01–16`.

### VI.9 — Verification Evidence & Traceability (`06.09-verification-evidence-traceability.md`)
- **Kiến trúc:** Bounded Adaptive Candidate-bound Evidence & Traceability. Tách Report/Claim (`CLS01–07`, trạng thái `UNVERIFIED`..`INVALIDATED`) khỏi Evidence (`ET01–18`, nguồn `ES01–12`, chất lượng `EQD01–12`, độ mạnh `AES0–4`, phương pháp `EAM01–12`).
- **Định danh Candidate & Truy xuất:** Hồ sơ ứng viên `CIF01–16`, nguồn gốc `EPF01–12`, toàn vẹn `EIC01–12`, môi trường `EEF01–10`, quan hệ truy xuất `TRT01–16`, yếu tố/kích hoạt vô hiệu hóa `EVF01–12` & `EIT01–14`, mức tác động `EIL0–5`, cổng tái sử dụng `ERG01–12`, cổng đầy đủ `ESG01–14` (`MSE`), tổng hợp `EAG01–06`, xung đột `ECT01–12`, hành động `ERA01–12`, bản ghi `ERF01–28`, lưu giữ `ERC01–06` & `ECC01–08`, truy xuất VCP `PET01–12`, thao tác `EOP01–16`, chỉ số `EM01–08`. Lưu metadata ở SQLite, artifact lớn ở filesystem, source đã bảo toàn ở Git.
- **Policies & Rules:** `VET-P01–P26`, `VET-R01–R56`, `VI.9:FC01–30`, `VI.9:TU01–16`.

### VI.10 — Defect Classification & Finding Management (`06.10-defect-classification-finding-management.md`)
- **Kiến trúc:** Bounded Adaptive Evidence-driven Finding Management. Tách `Finding` khỏi `Confirmed Defect`, `Root Cause`, `Symptom`, `Risk`, `Evidence Gap`, `Technical Debt`, `Improvement`.
- **Phân loại & Vòng đời Finding:** 20 loại `FT01–20`, 12 nguồn `FS01–12`, 8 bản chất `FN01–08`, điều kiện xác nhận `DCC01–08`, yếu tố nghiêm trọng `SAF01–12` (`SV0–SV5`, độ tin cậy `FCL0–3`, ưu tiên `FP0–5`), phân loại chặn `BC01–04` + điều kiện chặn bắt buộc `MBC01–12` + phạm vi chặn `BS0–5`. Phạm vi `FA01–08`, quy kết `FAT01–10`, tác động `FID01–12`, cổng thẩm định `FVG01–12`, mô tả lỗi `DDF01–08`, quan hệ `FRT01–10`.
- **Xử lý, Tạm hoãn & Đóng Finding:** Vòng đời `OPEN → CONFIRMED → RESOLUTION_PROPOSED → FIX_REPORTED → REVERIFIED → CLOSED` (+ ngoại lệ `DISPUTED/DISMISSED/DEFERRED/DUPLICATE/STALE/REOPENED`). Quyết định xử lý `FD01–12`, cổng tạm hoãn `DFG01–10`, rủi ro tồn dư `RRF01–10`, xung đột `FCT01–12`, cổng đóng `FCG01–12`, kích hoạt mở lại `FRO01–10`, gói sửa `ROF01–12`, chỉ dấu lặp lỗi `RLI01–08`, dừng `FMSC01–10`, bản ghi `FRF01–36`, thao tác `FOP01–16`, chỉ số `FM01–08`.
- **Policies & Rules:** `DFM-P01–P26`, `DFM-R01–R56`, `VI.10:FC01–30`, `VI.10:TU01–16`.

### VI.11 — Quality Gates & Acceptance (`06.11-quality-gates-acceptance.md`)
- **Kiến trúc:** Bounded Adaptive Evidence-driven Quality Gates & Acceptance. Dùng phép **logical AND** trên mọi cổng bắt buộc (`TAG01–28`, 14 nhóm `QGC01–14`, 6 phạm vi `QGS0–5`, `QGA01–04`, trạng thái `QGE01–09`); điều kiện `MSA01–10`.
- **Phân quyền Nghiệm thu:** `AA01` (Delegated Deterministic Policy khi thỏa đủ 12 điều kiện `AAE01–12`), `AA02` (Codex Technical Authority cho `CAT01–12`), `AA03` (User Product Authority cho `UAT01–08`). Profile `ADP01–05`, yếu tố chọn `ASF01–12`, tối ưu `GEO01–10`, kết quả `ADO01–12`.
- **Hiệu lực, Bảo toàn & Hoàn tất:** Kích hoạt tái thẩm định `ART01–12` → kết quả `ARO01–08`. Ngữ cảnh quyết định `ACF01–16`, bản ghi cổng `QGR01–16`, bản ghi nghiệm thu `ARF01–28`. Tách hoàn toàn Acceptance khỏi 12 cổng Preservation (`PEG01–12`) và 10 cổng Completion (`TCG01–10`), thao tác `QAO01–16`, chỉ số `QAM01–08`.
- **Policies & Rules:** `QGA-P01–P26`, `QGA-R01–R56`, `VI.11:FC01–30`, `VI.11:TU01–16`.

### VI.12 — Defect Resolution & Reverification (`06.12-defect-resolution-reverification.md`)
- **Kiến trúc:** Bounded Adaptive Evidence-driven Defect Resolution & Reverification. Phân biệt 14 loại xử lý `DRT01–14`, cổng hợp lệ `DREG01–12`, 16 nhóm nguyên nhân gốc `RCCA01–16` (`RCC0–RCC3`), bằng chứng chẩn đoán `RCE01–10`, hồ sơ chẩn đoán `DGF01–12`.
- **Sửa lỗi & Bảo vệ code sẵn có:** Profile `DRP01–06` (`DRSF01–14`), 12 cổng sửa trực tiếp `DRE01–12` (không cần gọi Codex soạn prompt mới khi nguyên nhân/scope rõ và trong quyền), ngữ cảnh sửa `RAC01–20`, chế độ gom nhóm `RAM01–05` (`FBG01–06`). Bảo vệ hành vi/thay đổi cũ `PIC01–10` (`RPG01–10`), kết quả thực thi `REO01–10`, độ sâu sửa `RD0–4`.
- **Kiểm định lại & Ngân sách chia sẻ:** Nghĩa vụ `RVO01–12`, profile `RVP01–06`, cổng tái sử dụng `ERG01–10` (+ `VI.9:ERG01–12`), ngữ cảnh `RVC01–16`, cổng đóng `DCG01–12`, kết quả `RVO-V01–10`, mở lại `DRTG01–08`. Yếu tố tương đồng `SFF01–08`, kích hoạt đánh giá lại `MRT01–10` (sau **2 lần sửa tương tự thất bại**) → kết quả `RAO01–10`. Ngữ nghĩa ngân sách chia sẻ (`5` lần sửa/root task/cycle): **reserve trước dispatch → consume khi quan sát thấy bắt đầu chạy → release chỉ khi xác thực chưa chạy → giữ reservation nếu trạng thái chưa rõ → resume cùng lượt sửa không trừ thêm**. Bản ghi `DRF01–36`, thao tác `DRO01–16`, chỉ số `DRM01–08`.
- **Policies & Rules:** `DRV-P01–P26`, `DRV-R01–R56`, `VI.12:FC01–30`, `VI.12:TU01–16`.

### VI.13 — Regression Protection & Impact Analysis (`06.13-regression-protection-impact-analysis.md`)
- **Kiến trúc:** Bounded Adaptive Dependency-aware Regression Protection & Impact Analysis. Bảo vệ **nghĩa vụ/hành vi được duyệt** (`PBC01–16`, `PBS01–10`, `PBF01–14`, `PCL01–06`), không đóng băng từng dòng source. Phân biệt `BLT01–08` (`BEG01–10`), thay đổi `CHT01–16`, nguồn đối chiếu `CDS01–10`, quy kết `CAT01–07`.
- **Phân tích Tác động & Hồi quy:** Phụ thuộc `DPT01–16` (`DDM01–10`, độ tin cậy `DPC01–05`, bản ghi `DPF01–12`). Tác động `IMC01–06` trên 14 chiều `IMD01–14` (`IMF01–14`, `IAP01–06`). Hồi quy `RGT01–16`, cổng so sánh baseline `RCG01–10`, kết quả `RGO01–10` (tách regression mới vs lỗi sẵn có vs thay đổi hợp lệ), nghĩa vụ `RGVO01–12`, profile `RGVP01–06`, cổng bảo vệ `RPGT01–16`, kết quả `RPO01–10`, điều kiện dừng `MSRP` (8 điều kiện), ngữ cảnh `PRC01–10`, bản ghi `IAF01–32`, thao tác `RGOP01–16`, chỉ số `RGM01–08`.
- **Policies & Rules:** `RPI-P01–P26`, `RPI-R01–R56`, `VI.13:FC01–30`, `VI.13:TU01–16`.

---

## 4. VI.14 — Verified Incremental Code Preservation (`06.14-verified-incremental-code-preservation.md`)

Thực thi trực tiếp phụ lục **VCP Addendum (`VCP-P01`..`VCP-P26`, `VCP-R01`..`VCP-R56`)** ở cấp đặc tả:
- **Quyền Git & Tách vai:** Chỉ thao tác đọc Git và 2 mutation có điều kiện do **Bridge Rust Handler** thực hiện là **scoped `git add`** và **local `git commit`**. Cấm Executor tự stage/commit (`VCP-R05`); cấm tự động `push`, `pull`, `fetch`, `reset`, `clean`, `amend`, `rebase`, tạo empty commit hay rollback source tự động; cấm `git add .`, rộng `git add -A`, `git commit -a`. Khi workspace có thay đổi ngoài phạm vi hoặc thay đổi user trộn lẫn không thể tách sạch → **chặn commit** (`WORKSPACE_CONFLICT`), không tự `unstage` thay đổi của user (`VCP-R31`).
- **Ranh giới Logical Commit & Phân loại:** Chế độ ủy quyền `PAM01–04` (`PAG01–08`), loại boundary `CBT01–08` (task đơn, component, nhóm task liên quan, sửa lỗi, sửa hồi quy, refactor bảo toàn hành vi, hoàn tất tích hợp, tài liệu được duyệt), yếu tố `CBF01–10`. **Không ép 1 commit/task.** Các task không phải ranh giới đóng (ví dụ task đọc/nghiên cứu hoặc giữa nhóm task) có thể hoàn tất vòng đời mà không cần commit riêng; task đóng boundary bắt buộc hoàn tất preservation trước `COMPLETED` (`VCP-R50`).
- **20 Cổng VCP (`VPG01–20`) & 12 Cổng Staged Content (`SVG01–12`):** Xác thực authorization, repo identity, boundary completeness, candidate identity, compliance, functional/behavioral correctness, required independence, cross-validation, regression protection, evidence sufficiency & applicability, zero blocking findings, valid technical acceptance, scope, user change protection (`WCC01–10`, `WBF01–10`), runtime & workspace safety, expected parent, exact staged content equivalence (`SVS01–06`, *Working tree PASS ≠ Staged tree PASS*), và an toàn hooks/filters/signing (không tự ý bypass hook bắt buộc; kiểm soát tác dụng phụ ngoài).
- **Ý định Bền vững & Phục hồi (`CIF01–14`, `PCR01–12`, `VPF01–32`, `VPO01–12`):** Lưu staging/commit intent (expected `HEAD`, parent, tree/manifest, scope, message) trước lệnh Git ngoài; sau commit đối chiếu commit hash, parent, tree, scope, index & workspace (`PCR01–12`). Khi lỗi hoặc crash lúc commit: **giữ nguyên code đã nghiệm thu** (`VCP-R46`), **không trừ Implementation Revision Budget** nếu chỉ lỗi Git (`VCP-R47`), đối chiếu `HEAD`/index/history với intent trước khi thử lại để **chống duplicate commit**; nếu tạo nhầm commit → dừng và xin quyết định người dùng, cấm tự sửa lịch sử (`VCP-R45`).
- **Ghi chú Migration Rule Live:** `AGENTS.md` (Mục 2.2) và `ANTIGRAVITY.md` (Mục 1 & 5) hiện hành giao `git add`/`git commit` cho Codex; V2 chuyển quyền thực thi commit cục bộ sang Bridge (`VI.14:TU16`). Tài liệu nghiên cứu này **không** sửa rule live hiện hành.

---

## 5. VI.15 — Workflow & Product Quality Assurance (`06.15-workflow-product-quality-assurance.md`)

- **Mục tiêu & Tách phạm vi:** Đáp ứng kết quả thực tế cho người dùng cuối ở 5 cấp `QL0–4`, 12 loại workflow `WOT01–12` (`WOF01–14`). **Mọi task `PASS` ≠ Sản phẩm `PASS`.**
- **Tích hợp & End-to-End:** 16 chiều tích hợp `ID01–16` trên 10 ranh giới `IB01–10` (`ICF01–12`, chiến lược `IVS01–08`). 16 loại kịch bản E2E `E2E01–16` (`ESF01–16`). Đánh giá sản phẩm cá nhân theo `PRC01–10`, sẵn sàng thực tế `PRD01–14`, profile `PRP01–06` (tuyệt đối không áp chuẩn enterprise lên app cá nhân `WPQ-R18`).
- **MSPQ / MSPV & Giao hàng:** `MSPQ01–10` và `MSPV01–08` (`PVF01–12`, `PVS0–5`, `PVP01–05`, `PVO01–10`). Tác động tích lũy `WRO01–10`, lỗi cấp sản phẩm `PFC01–12` → xử lý `WCS01–10`. 20 cổng sản phẩm `PQG01–20`, kết quả `PQO01–14`, chế độ nghiệm thu người dùng `UAM01–04` (thông báo bàn giao vs bắt buộc user acceptance), 12 cổng hoàn tất workflow `WCG01–12` (`WCG06` chỉ bắt buộc khi policy/task yêu cầu; `WCG07` bắt buộc hoàn tất VCP tại các boundary cần bảo toàn). Hoàn tất workflow không phải quyền `deploy`/`publish`/`release`. Báo cáo bàn giao `DRF01–14`, bằng chứng `PET01–14`, bản ghi `PVF01–32`, thao tác `PQOP01–16`, chỉ số `PQM01–08`.
- **Policies & Rules:** `WPQ-P01–P26`, `WPQ-R01–R56`, `VI.15:FC01–30`, `VI.15:TU01–16`.

---

## 6. VI.16 — Unified Quality Assurance Coordination (`06.16-unified-quality-assurance-coordination.md`) & Cross-task Coordinated Modification

### 6.1. Điều phối Hợp nhất (`UQS0–5`, `UQP01–12`, `UQE01–16`, `UQCF01–20`)
- **6 Trách nhiệm logic cốt lõi hợp nhất trong Rust Bridge** (từ 10 vai trò logic: Quality Obligation Resolver, Verification Strategy Coordinator, Evidence & Finding Coordinator, Independence Coordinator, Impact & Correction Coordinator, Quality Gate Coordinator, Acceptance & Preservation Coordinator, Unified Quality Action Resolver, Quality Persistence & Recovery, Product Delivery Coordinator — **không phải 6 hay 10 service/process độc lập**):
  1. Hợp nhất nghĩa vụ & đối chiếu candidate (`UQO01–18`, `QP0–7`).
  2. Điều phối kiểm chứng thích ứng & tính độc lập (`UVF01–12`, `UVP01–06`, `VAP01–12`).
  3. Tổng hợp finding, phân tích tác động & sửa lỗi có kiểm soát (gồm Cross-task Coordinated Modification).
  4. Kiểm định lại có mục tiêu & điều phối 16 nhóm cổng (`UQG01–16`).
  5. **Unified Quality Action Resolver** (`UQCO01–18` → `UQCA01–20`, `TDC01–08`) kết hợp `MSQA01–10`, Technical Acceptance, VCP & Dependency/Workflow Completion.
  6. Lưu trữ & phục hồi đối chiếu (`UQRF01–32`, `UQOP01–24`, `UQOPT01–16`, `UQM01–10`).

### 6.2. Yêu cầu Bắt buộc: Cross-task Coordinated Modification (`CTM`)
- **Nguyên tắc nền:** Ranh giới task **không** phải ranh giới source code bất biến (`UQA-R17`). Hệ thống được phép sửa mã nguồn của task đã `COMPLETED`/đã commit trước đó (ví dụ Task A cung cấp interface chung cho B và C; đến Task B phát hiện A cần điều chỉnh) khi nằm trong phạm vi ủy quyền và cần cho tính đúng tích hợp (`CTM-P01–10`).
- **Tách 4 phạm vi độc lập:** `Modification Scope` (file/hàm được phép sửa) ≠ `Impact Scope` (caller trực tiếp & bắc cầu bị ảnh hưởng) ≠ `Verification Scope` (test/review cần kiểm định lại) ≠ `Preservation Scope` (các file thuộc logical commit phối hợp).
- **Quy trình 9 bước bắt buộc:**
  1. Xác định nhu cầu sửa ở Task A từ kích hoạt `CTM01–10`.
  2. Phân tích phụ thuộc trực tiếp và bắc cầu (cả Plan DAG lẫn actual source dependencies trên B, C, D...).
  3. Đánh giá tác động trên B, C và thành phần phụ thuộc.
  4. Xác định phạm vi sửa được ủy quyền và chiến lược `CCS01–08`.
  5. Thực hiện sửa đổi phối hợp khi cần (không tự ý mở rộng scope/budget hay thêm tương thích thừa).
  6. Bảo toàn các hành vi đúng đang chạy tốt.
  7. Tái thẩm định bằng chứng và quyết định nghiệm thu bị ảnh hưởng (giữ nguyên kết quả lịch sử ở hồ sơ cũ, chỉ vô hiệu hóa `current validity` của phần bị tác động).
  8. Kiểm chứng độc lập hành vi đã sửa và các hợp đồng tích hợp bị ảnh hưởng (`RVS01–08`).
  9. Tạo một logical commit mới đã kiểm chứng (`coordinated logical commit`) gồm A/B/C khi đạt đủ cổng VCP — **không** tự động mở lại mọi task lịch sử nếu sửa phối hợp + kiểm định mục tiêu đã đủ, **không** rollback code cũ tự động, và **dùng chung** authorization, lifecycle, correction objective và `Shared Implementation Revision Budget (5)` (không reset ngân sách).
- **Policies & Rules:** `UQA-P01–P26`, `UQA-R01–R64`, `VI.16:FC01–38`, `VI.16:TU01–20`.

---

## 7. Liên kết Xuyên Học phần, Điểm chưa chốt & Migration

- **Modules I–V & VCP:** Phù hợp chặt chẽ với vai trò Codex/AGY/Bridge (Module I), định tuyến/rủi ro/độc lập (Module II), yêu cầu/tiêu chí/DAG/commit boundaries (Module III), vòng đời 4 thực thể/ngân sách/recovery (Module IV), ngữ cảnh/invalidation/persistence (Module V), và VCP addendum.
- **Điểm chưa chốt giữ nguyên (không tự ý sửa quyết định):**
  1. Quy tắc live `AGENTS.md`/`ANTIGRAVITY.md` (Codex giữ quyền commit) vs V2 (`Bridge` thực hiện scoped local commit sau Technical Acceptance + VCP gates) — ghi nhận làm yêu cầu migration cho giai đoạn triển khai V2 (`VI.14:TU16`).
  2. Chính sách `R0` delegated acceptance vs quyền nghiệm thu Codex (`POC-14` / `DECISION_LOG.md` + `VI.11 AAE01–12`) — giữ nguyên trạng thái cần đối chiếu thống nhất ở cấp quy tắc triển khai.
  3. Các ngưỡng số học mặc định tối ưu cho `Planning Revision Budget` và `Dynamic Replanning Budget` (`POC-24` — giữ nguyên phân tích `5`/`3` ở tài liệu hiện hành nhưng đánh dấu cần khóa contract cấu hình).

---

## 8. Truy xuất Nguồn gốc (16 File Nguồn & SHA-256)

| Tiểu mục | File nguồn (`C:\Users\ADMIN\Downloads\`) | Bytes | SHA-256 |
|---|---|---:|---|
| **VI.1** | `06.01-quality-assurance-architecture.md` | 18,531 | `A723BAD48806543F77ECD29F6A4F09A2ECBD1A25216DF614B1C5CA6D026DBB28` |
| **VI.2** | `06.02-quality-dimensions-standards.md` | 20,063 | `E7D2D9E744D5EE68BFA7367C73A46CDCF440D2396A79ED2A3B6930D04DDBE0D6` |
| **VI.3** | `06.03-quality-risk-verification-strategy.md` | 20,654 | `361CCE1F8ACD2B9565E4A71AB65EA743EFE4825AEA3D554359DABC11AFB09814` |
| **VI.4** | `06.04-requirement-compliance-verification.md` | 23,099 | `8DD590AFA1F396064DAE6D9D3445C519DB3EF27F65C8A6DE88B22D308FE0E848` |
| **VI.5** | `06.05-functional-behavioral-verification.md` | 27,709 | `58C5BFE201F8EDDE8A2A109DF1053873403B4024E6691177AC4756A6C8EB0816` |
| **VI.6** | `06.06-code-quality-architecture-review.md` | 29,302 | `2CE3ABC04B4D8E5245DDC41428AC3EB2ED69A1BC15384AC3BB27207E3CD623B1` |
| **VI.7** | `06.07-test-strategy-execution.md` | 21,306 | `9382336F8C5E657A9848113757562D788C54CF190160A8C7C7AF0947E1796234` |
| **VI.8** | `06.08-independent-verification-cross-validation.md` | 32,214 | `4DC43BE98241538C6CF91B6C9C9AC539D22F07ABDAB91751F45C770FB8EDA1FA` |
| **VI.9** | `06.09-verification-evidence-traceability.md` | 22,335 | `8A58B35E7F745D2271823ACC5D7717B6953921085AF5596AD9A47DD7A66BF0D7` |
| **VI.10** | `06.10-defect-classification-finding-management.md` | 23,704 | `1A1B662E2A7281B262B831C1BAD4E767D7AD4C47A52D606A137DAEB92AC243DF` |
| **VI.11** | `06.11-quality-gates-acceptance.md` | 24,819 | `4B560AFBB6E3EF2F19F33D3C8F9363EAA0A63378E836275D91CC3E9C2ECEEE43` |
| **VI.12** | `06.12-defect-resolution-reverification.md` | 23,020 | `218CD55D3FCBFC0ECDAB5616EDBE7B37FAF438B47D58CCF4712B74BE604A8C7C` |
| **VI.13** | `06.13-regression-protection-impact-analysis.md` | 25,335 | `B82447000F8935D0962EF0E0DE207BA36B536E3C434F49AA0A3C8B2DA3BBEAFA` |
| **VI.14** | `06.14-verified-incremental-code-preservation.md` | 19,097 | `48D2A08512890A199E263018DF221EB11C48FE15F10643B2085555F31635A2A5` |
| **VI.15** | `06.15-workflow-product-quality-assurance.md` | 28,181 | `0336AABA5192BD9FE5BBE00BF38F78E5C49DB45FF71FDF72C54D284E56E3E08D` |
| **VI.16** | `06.16-unified-quality-assurance-coordination.md` | 27,554 | `3DBED6C4AA624C12C476306E10BCC370108634326C53AADA7E1AB98159D06021` |
