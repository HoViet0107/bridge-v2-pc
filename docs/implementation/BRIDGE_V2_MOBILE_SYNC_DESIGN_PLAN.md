# BRIDGE V2 — BẢN THIẾT KẾ & KẾ HOẠCH TRIỂN KHAI BRIDGE MOBILE (`PC <-> iPhone` NATIVE SWIFTUI `.ipa` ĐỒNG BỘ 2 CHIỀU THỜI GIAN THỰC)

- **Trạng thái:** Đã chốt phương án kiến trúc & lưu trữ bản thiết kế — **Chờ chủ dự án (`Product Authority`) ra lệnh triển khai sau** (chưa đụng vào mã nguồn đang chạy ổn định của `v2/`).
- **Phương án kỹ thuật đã chốt cùng Chủ dự án (`2026-12-14`):**
  1. **Tái sử dụng `100%` lõi `v2/` trên Windows (`~95%` toàn bộ hệ thống):** Không tách/nhân đôi lõi sang repo `v2-mobile` riêng để tránh lệch dữ liệu và phá khóa `Single-Writer`. Mọi logic `RuntimeManager`, 5 Slot (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible` + Sidecar dịch Tiếng Việt), `Governance` 3 tầng (`DA0 -> DA2 -> DA3`), `Orchestration`, `VCP SHA-256`, `SQLite WAL (schema v9)` và các hằng số tùy chỉnh bền vững (`3600 B`, `5/5/3/3/2`...) đều dùng chung **1 nguồn sự thật duy nhất** trên máy tính Windows.
  2. **Giao diện iPhone Native thật `100%` bằng `SwiftUI` (`v2-mobile-ios/` -> xuất file `BridgeMobile.ipa`):** Tách riêng thư mục giao diện iOS `v2-mobile-ios/` viết bằng **SwiftUI thuần** (cuộn chat 120Hz mượt như Messenger, quản lý bàn phím iOS chuẩn, lưu cache tin nhắn cục bộ trên iPhone, mở khóa màn hình tự nối lại & kéo bù `last_seq_id` trong `< 0,1s`), tự động biên dịch ra file `BridgeMobile.ipa` miễn phí qua **GitHub Actions (`macos-latest`)** với đúng icon `square.jpg`.
  3. **Cài đặt & Tự bấm `Refresh` gia hạn 7 ngày trực tiếp ngay trên iPhone qua `SideStore` (`+ StosVPN`):**
     - Chỉ cắm cáp vào Windows **1 lần duy nhất lúc đầu** để cài **SideStore** + nạp `pairing file`.
     - Từ đó về sau cài file `.ipa` và **bấm nút `Refresh All` gia hạn 7 ngày trực tiếp ngay trên màn hình iPhone** (mất 3–5 giây, không cần bật hay kết nối máy tính Windows), kèm **Phím tắt iOS (`iOS Shortcut` 1 chạm)**: *Bật StosVPN -> Refresh SideStore -> Tự động bật trả lại VPN Tailscale*. *(File `.ipa` này cũng tương thích 100% nếu muốn cài qua Sideloadly hoặc chứng chỉ Apple Developer trả phí về sau).*
  4. **Thông báo tức thì không độ trễ (`< 0,5 giây`, chuẩn Messenger) ngay cả khi khóa màn hình iPhone:**
     - **Khi đang mở app trên tay:** WebSocket qua Tailscale báo trực tiếp + rung `Haptic` độ trễ **`0ms`**.
     - **Khi khóa màn hình bỏ túi (vượt giới hạn Apple chặn APNs trên Apple ID miễn phí $0):** Lõi Rust trên PC bắn thông báo đẩy qua **`ntfy` (APNs chính chủ trên App Store, độ trễ `0,2 – 0,5s`)** kèm **Deep Link `bridgemobile://open?...`** — màn hình khóa iPhone sáng lên tức khắc, **chạm tay vào thông báo là iOS mở thẳng vào đúng khung chat `Kênh Chung` hoặc bước `Quy trình` đang chờ duyệt bên trong app `BridgeMobile.ipa`!**

---

## 1. Kiến trúc Tổng thể (`1 Bộ Não Rust trên PC — 2 Giao Diện Native: Slint PC & SwiftUI iPhone`)

```text
┌────────────────────────────────────────────────────────────────────────────────┐
│                      MÁY TÍNH WINDOWS 11 (HOST CHÍNH)                          │
│                                                                                │
│  ┌─────────────────────────┐          ┌─────────────────────────────────────┐  │
│  │ Giao diện Desktop PC    │◄────────►│       LÕI BRIDGE V2 (`v2/src/`)     │  │
│  │ (Native Slint 1.19.1)   │  Trực    │  • RuntimeManager (5 Slots + Group) │  │
│  │ 3 cột Light Theme       │  tiếp    │  • Governance (3-Tier DA0/DA2/DA3)  │  │
│  └─────────────────────────┘  0ms     │  • Orchestration & VCP SHA-256      │  │
│                                       │  • StateStore (SQLite WAL + seq_id) │  │
│                                       │  • Tunable Constants (3600B, v.v.)  │  │
│                                       └─────────┬───────────────────┬───────┘  │
│                                                 │                   │          │
│                              Event Bus (`seq_id` + Delta)     Khi có sự kiện   │
│                                                 ▼             xong bước / chờ  │
│                               ┌───────────────────────────┐   duyệt / AI trả   │
│                               │ Cổng Đồng bộ Mobile (Rust)│   lời xong         │
│                               │ Bind chặt IP Tailscale    │         │          │
│                               │ `100.x.y.z` + Bearer Token│         ▼          │
│                               └─────────────┬─────────────┘  ┌──────────────┐  │
└─────────────────────────────────────────────┼────────────────┤ Push Webhook │──┘
                                              │                │ (`ntfy` APNs)│
             Đường hầm mã hóa WireGuard của Tailscale          └──────┬───────┘
            (Xuyên NAT tự động: Wi-Fi nhà <-> 4G/5G ngoài đường)      │ < 0,3s
                                              │                       │ APNs
                                              ▼                       ▼
┌────────────────────────────────────────────────────────────────────────────────┐
│                           ĐIỆN THOẠI iPHONE (iOS)                              │
│                                                                                │
│  • App Native `BridgeMobile.ipa` (SwiftUI thuần — thư mục `v2-mobile-ios/`)    │
│    - Build tự động bằng GitHub Actions (`macos-latest`), gắn icon `square.jpg` │
│    - Cài bằng `SideStore`: Bấm `Refresh` gia hạn 7 ngày ngay trên điện thoại!  │
│    - Cache SQLite/JSON cục bộ trên iPhone + tự kéo bù `last_seq_id` (< 0,1s)   │
│    - Nhận Deep Link `bridgemobile://task/...` từ thông báo khóa màn hình `ntfy`│
└────────────────────────────────────────────────────────────────────────────────┘
```

---

## 2. Quy trình Cài `.ipa` & Bấm `Refresh` Gia hạn Ngay Trên Điện thoại (`SideStore + Tailscale`)

1. **Build file `.ipa` tự động không cần máy Mac:**
   - Thư mục `v2-mobile-ios/` kèm workflow `.github/workflows/build-bridge-mobile-ios.yml` chạy trên máy ảo `macos-latest` của GitHub Actions (miễn phí 2.000 phút/tháng) -> xuất ra artifact **`BridgeMobile.ipa`**.
2. **Cài lần đầu (chỉ làm 1 lần duy nhất):**
   - Cài **SideStore** lên iPhone từ máy Windows lần đầu + nạp file ghép đôi (`pairing file`), cài thêm app miễn phí **StosVPN** và **ntfy** từ App Store.
   - Mở `BridgeMobile.ipa` trực tiếp trên iPhone bằng **SideStore** -> App **Bridge V2** xuất hiện trên màn hình chính iPhone như app thật 100%.
3. **Bấm `Refresh` gia hạn 7 ngày ngay trên iPhone (ở bất cứ đâu, không cần mở PC):**
   - Tạo sẵn 1 **Phím tắt iOS (`iOS Shortcut` — "Gia hạn Bridge")** gồm 3 bước tự động trong 5 giây:
     1. Bật `StosVPN` (VPN cục bộ trên máy iPhone để nói chuyện với máy chủ ký chứng chỉ Apple).
     2. Chạy lệnh `SideStore -> Refresh All Apps` (hạn sử dụng của `BridgeMobile` quay về đủ **7 ngày**).
     3. Tự động tắt `StosVPN` và **bật lại VPN `Tailscale`** để kết nối xuyên 5G về PC như bình thường.

---

## 3. Cơ chế Đồng bộ 2 Chiều Kiểu Messenger (`Zero-Desync Protocol`)

### 3.1. Đồng bộ Trạng thái & Tin nhắn theo Số thứ tự (`monotonic seq_id`)
Mọi sự kiện phát ra từ `RuntimeManager` trên Windows đều được gắn số thứ tự tăng dần `seq_id`:

1. **Khi cả PC và iPhone cùng đang mở:**
   - Gõ tin nhắn trên iPhone rồi bấm **Gửi** (kèm `client_msg_uuid` chống gửi trùng khi mạng 5G chập chờn):
     - Lõi `RuntimeManager` trên Windows gọi đúng hàm `send_message` y hệt như khi gõ trên PC.
     - Bong bóng tin nhắn màu xanh căn phải xuất hiện đồng thời trên **cả màn hình Slint PC lẫn màn hình SwiftUI iPhone**.
     - Khi `Codex` / `Neon` / `Carbon` stream từng chữ (`TextDelta`), sự kiện đẩy đồng thời ra Slint PC và WebSocket iPhone (gom nhịp `40–60ms` để cuộn 120Hz trên iPhone cực mượt).
2. **Khi khóa màn hình iPhone / chuyển sang app khác / mất sóng 5G trong thang máy:**
   - iOS tạm đóng băng `BridgeMobile.ipa`, nhưng **lõi Rust trên PC vẫn chạy tiếp 100%** và lưu vào `SQLite WAL`.
   - Nếu xong bước / có tin trả lời mới / dừng chờ duyệt: PC bắn gói tin `ntfy` (kèm tiêu đề Tiếng Việt rõ ràng + URL `bridgemobile://...`) -> màn hình khóa iPhone rung & sáng lên trong **`< 0,5 giây`**.
   - Ngay khoảnh khắc bạn chạm vào thông báo (hoặc mở lại app, `scenePhase == .active`):
     - App SwiftUI hiện ngay dữ liệu cache sẵn trên máy (`0ms` trắng màn hình), đồng thời nối lại WebSocket Tailscale và gửi `last_seq_id` -> nhận bù toàn bộ phần chênh lệch trong **`< 100–200ms`**.

### 3.2. Danh sách Tính năng Đồng bộ `1:1` giữa PC và iPhone

| Khu vực | Hành động trên iPhone (`SwiftUI`) hoặc PC (`Slint`) | Kết quả đồng bộ tức thì ở thiết bị còn lại |
|---|---|---|
| **1. Tương tác (`Interaction`)** | Chọn **`Kênh Chung`** hoặc từng Slot riêng (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`); gửi tin nhắn; bật/tắt **`✦ Yêu cầu Codex lập Kế hoạch`**; bấm **`Chép`**, **`🌐 Dịch TV`**, **`✓ Duyệt & Bắt đầu Quy trình`**, **`Chỉ tạo Kế hoạch`**, **`Hủy lượt`**. | Bong bóng chat (tin của bạn bên phải, 5 Agent bên trái), trạng thái nút lập kế hoạch, bản dịch Tiếng Việt đã cache và thẻ kế hoạch khớp `1:1`. |
| **2. Quy trình (`Workflows`)** | Chọn Task; đổi chế độ chạy; bấm **`▶ Chạy Bước`**, **`⏸ Tạm dừng`**, **`⏹ Hủy`**; bấm **`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`**, **`Ghi nhận tái đánh giá`**, hoặc 3 nút gỡ chặn quyền (`Codex DA2` / `Cấp quyền DA3` / `Giữ tệp hiện có`); bấm nghiệm thu & **`VCP Commit`**. | Sơ đồ các bước (hiển thị nguyên nhân gốc `REVISE / FAIL` đầy đủ), thanh tiến độ `X / Y bước` và chi tiết `Bảng thông tin` cập nhật đồng thời trên cả 2 máy. |
| **3. Đặc vụ (`Agents`)** | Xem kết nối 5 Slot, bấm **`Kết nối` / `Kết nối lại`**, **`+ Tạo phiên mới`** (gắn nhãn `[Neon · Gemini 4]`), mở **Bộ chọn phiên (`Session Picker`)** & đánh dấu sao **Yêu thích (`★`)**, xem/duyệt quyền Governance. | Danh sách phiên, nhãn phiên, dấu sao yêu thích và trạng thái kết nối đồng bộ thẳng vào SQLite chung. |
| **4. Thành phẩm (`Artifacts`)** | Lọc theo Task / Loại thành phẩm, đọc báo cáo Kế hoạch / Thực thi / Kiểm chứng (`3.600 B+`) / VCP Commit, sao chép nội dung. | Cùng đọc chung bảng `artifacts_registry` và thư mục `.bridge/plans/...` trên PC. |
| **5. Cài đặt & Quota (`Settings` & `5h/Weekly`)** | Đổi dự án đang mở (`Dự án ▾`), bấm làm mới **`↻` Quota 5h & Tuần** của `Codex Pro` và `AGY Ultra`, chỉnh các hằng số vận hành bền vững (`3600 B`, ngưỡng tái đánh giá `2`, trần ngân sách `5/5/3/3/2` kèm cảnh báo cam) hoặc dọn dẹp task cũ. | Đổi dự án hay chỉnh hằng số trên iPhone thì PC cập nhật vào SQLite và nhảy giao diện theo ngay lập tức (giữ nguyên các hằng số an toàn bắt buộc khóa cứng). |

---

## 4. Thiết kế Giao diện SwiftUI trên iPhone (`Mobile Light Theme UI`)

Giữ nguyên 100% tông **Light Theme**, màu nhận diện 5 Agent và thuật ngữ Tiếng Việt của bản PC, tối ưu riêng cho màn hình dọc iOS:
1. **Header gọn chuẩn iOS:** Bộ chọn **`Dự án ▾`**, huy hiệu trạng thái (`SẴN SÀNG` / `ĐANG CHẠY` / `TẠM DỪNG`), cụm 2 vòng tròn **`Codex 5h/W`** & **`AGY 5h/W`** và nút mở **`Bảng thông tin` (`Sheet`)**.
2. **Tab Bar đáy 5 mục chuẩn Native iOS (`TabView`):** `Tương tác` · `Quy trình` · `Đặc vụ` · `Thành phẩm` · `Cài đặt` (có badge số lượng yêu cầu chờ duyệt).
3. **Khung Chat `Tương tác` (`SwiftUI ScrollViewReader` + Native Keyboard Avoidance):**
   - Bong bóng của bạn căn phải (`#DBEAFE`), thẻ 5 Agent căn trái, hỗ trợ Markdown + bảng + code cuộn ngang mượt, nút **`Chép`** & **`🌐 Dịch TV`** có phản hồi rung nhẹ (`UIImpactFeedbackGenerator`), thanh gõ tin nhắn trượt êm theo bàn phím iOS.
4. **Sơ đồ `Quy trình` Dọc (`Vertical Pipeline Cards` + `Bottom Sheet Inspector`):**
   - Xếp các thẻ bước theo trục dọc dễ vuốt 1 tay; hiện rõ thẻ cảnh báo nguyên nhân gốc + nút xanh **`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`**; chạm vào bước nào trượt mở `Sheet` chi tiết bước đó.

---

## 5. Bảo mật Riêng tư 4 Lớp (`Personal Zero-Exposure Security`)

1. **Mặc định TẮT (`Off by Default`):** Chỉ mở khi bạn bật **`Đồng bộ iPhone qua Tailscale`** trong `Cài đặt -> Kết nối` trên PC.
2. **Chỉ bind trên IP Tailscale (`100.64.0.0/10`) & `127.0.0.1`:** Tuyệt đối không mở cổng `0.0.0.0` ra Wi-Fi công cộng hay Internet.
3. **Ghép đôi 1 lần bằng Mã QR / Mã PIN 6 số:** Mở app `BridgeMobile` trên iPhone quét QR trên màn hình `Cài đặt` của PC để nhận khóa phiên dài hạn lưu trong **iOS Keychain** (có nút **`Thu hồi thiết bị`** ngay trên PC).
4. **Bảo toàn 100% Hàng rào Quản trị `DA0..DA4`:** Mọi hằng số khóa cứng (`Single-Writer = 1`, `SoD`, `NTFS Containment`, `DA4`, `DEC-144`, `SHA-256 VCP`) luôn do lõi Rust trên Windows kiểm tra và cưỡng chế.

---

## 6. Lộ trình Triển khai 4 Chặng Gọn (Khi Bạn Ra Lệnh Bắt Đầu)

| Chặng | Nội dung thực hiện | Sản phẩm bàn giao |
|---|---|---|
| **Chặng M0 — Vẽ Ảnh Thiết kế UI iPhone trước** | Tạo bộ ảnh mẫu giao diện iPhone Light Theme (`Kênh Chung`, `Quy trình dọc + Sheet`, `Đặc vụ & Quota`, `Màn hình Quét QR Tailscale & Cài đặt Push ntfy` trên PC) để bạn duyệt mắt nhìn trước khi code. | Bộ ảnh thiết kế UI Mobile được bạn chốt. |
| **Chặng M1 — Cổng Đồng bộ Tailscale `seq_id` & Push `ntfy` trong `v2/`** | Bổ sung module đồng bộ nhẹ vào `v2/` (WebSocket `seq_id` + REST/JSON Command API + QR Pairing + bắn Push `ntfy` kèm Deep Link `bridgemobile://` khi có thông báo mới). Giữ nguyên 100% giao diện Slint PC hiện tại. | `bridge-v2.exe` có sẵn cổng đồng bộ Mobile + Test tự động kéo bù `last_seq_id`. |
| **Chặng M2 — Ứng dụng SwiftUI `v2-mobile-ios/` & GitHub Actions `.ipa`** | Xây dựng project SwiftUI thuần trong `v2-mobile-ios/` (đủ 5 tab, đồng bộ 1:1 với PC, lưu Keychain + cache cục bộ, xử lý Deep Link `bridgemobile://`, icon `square.jpg`) + file workflow GitHub Actions tự xuất **`BridgeMobile.ipa`**. | Tải `BridgeMobile.ipa` cài qua **SideStore** trên iPhone. |
| **Chặng M3 — Hướng dẫn Cài SideStore + Phím tắt iOS 1 Chạm `Refresh` & Nghiệm thu 5G** | Hướng dẫn từng bước cài SideStore lần đầu, tạo Phím tắt iOS 1 chạm (*StosVPN -> Refresh SideStore -> Bật lại Tailscale*) và cấu hình Topic `ntfy` riêng tư `< 0,5s`. | Hệ thống `PC <-> iPhone` hoàn chỉnh, đồng bộ tức thì như Messenger. |
