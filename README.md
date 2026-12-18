# Bridge V2 PC (Windows 11 x64)

**Bridge V2** là ứng dụng desktop gốc dành cho Windows 11 x64 được viết bằng **Rust** + **Slint `1.19.1`** + **Tokio** + **SQLite (`rusqlite`, WAL)** để điều phối quy trình làm việc giữa **Codex (`codex app-server`)** và **Antigravity (`agy acp`)**, kèm máy chủ đồng bộ cục bộ cho ứng dụng iOS đồng hành.

## Cấu trúc thư mục

- `src/` — Mã nguồn Rust (giao diện điều phối `main.rs`, governance, orchestration, runtime, adapters Codex/AGY, SQLite storage, mobile sync server & DTO).
- `ui/` — Giao diện Slint Light Theme (`app.slint`, các trang trong `ui/pages/`, component trong `ui/components/`, và biểu tượng ứng dụng `ui/assets/`).
- `scripts/` — Script đóng gói bản portable Windows (`build-portable-release.ps1`).
- `docs/` — Tài liệu thiết kế, kiến trúc, quyết định (`DECISION_LOG.md`), bàn giao phát triển (`DEVELOPMENT_HANDOVER.md`), và tài liệu redesign UI/UX + thông báo cho PC (`docs/ui-redesign/`).
- `Cargo.toml`, `Cargo.lock`, `build.rs` — Khai báo Cargo workspace/dependencies và biên dịch giao diện Slint + resource `.rc`.

## Yêu cầu môi trường build

- **Rust toolchain** bản `stable` (Windows MSVC).
- **Windows 10/11 SDK** có sẵn `rc.exe` trong `PATH` hoặc `Windows Kits\10\bin\*\x64` (dùng bởi `build.rs` để nhúng icon ứng dụng).
- Khi chạy thực tế: đã đăng nhập sẵn CLI **`codex`** và **`agy`** trên máy Windows.

## Lệnh kiểm thử, build & đóng gói

Mở PowerShell tại thư mục gốc của repository:

```powershell
# Chạy toàn bộ bộ kiểm thử tự động
cargo test -- --test-threads=1

# Build bản phát hành tối ưu
cargo build --release

# Đóng gói bản portable Windows 11 x64 (tạo ra trong dist/, đã được .gitignore bỏ qua)
powershell -ExecutionPolicy Bypass -File .\scripts\build-portable-release.ps1
```

## Dữ liệu và thành phần đồng hành

- Toàn bộ cấu hình và cơ sở dữ liệu runtime được lưu tách biệt tại `%LOCALAPPDATA%\BridgeV2\` (không lưu trong thư mục mã nguồn).
- Dự án iOS đồng hành: [HoViet0107/bridge-v2-mobile](https://github.com/HoViet0107/bridge-v2-mobile)
- Tài liệu chi tiết: xem thêm tại [docs/README.md](docs/README.md) và [docs/DEVELOPMENT_HANDOVER.md](docs/DEVELOPMENT_HANDOVER.md).
