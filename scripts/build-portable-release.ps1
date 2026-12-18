#Requires -Version 5.1
<#
.SYNOPSIS
    Deterministic Portable Windows 11 x64 Release Packager for Bridge V2 (Phase 10 / X.19).
.DESCRIPTION
    1. Safely rotates any locked `v2/target/release/bridge-v2.exe` (NEVER calls Stop-Process on a user window).
    2. Compiles optimized release binary (`cargo build --release`) with Slint 1.19.1 UI natively embedded.
    3. Assembles standalone portable directory `v2/dist/Bridge-V2-0.2.0-windows-x64/`:
         - bridge-v2.exe
         - release-manifest.json
         - HUONG_DAN_SU_DUNG.md
         - THIRD_PARTY_NOTICES.txt
         - SHA256SUMS.txt
       (Strictly excludes dev caches, source code, research docs, SQLite DBs, credentials, and V1 artifacts.)
    4. Creates `v2/dist/Bridge-V2-0.2.0-windows-x64.zip` and verifies every file against SHA256SUMS.txt.
#>
param(
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$V2Root = (Resolve-Path (Join-Path $ScriptDir '..')).Path
$CargoExe = if (Test-Path 'C:\Users\ADMIN\.cargo\bin\cargo.exe') {
    'C:\Users\ADMIN\.cargo\bin\cargo.exe'
} else {
    'cargo'
}

$PackageVersion = '0.2.0'
$PackageName = "Bridge-V2-$PackageVersion-windows-x64"
$DistRoot = Join-Path $V2Root 'dist'
$StageDir = Join-Path $DistRoot $PackageName
$ZipPath = Join-Path $DistRoot "$PackageName.zip"
$ReleaseExe = Join-Path $V2Root 'target\release\bridge-v2.exe'

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Content
    )
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content.Replace("`r`n", "`n").Replace("`n", "`r`n"), $utf8NoBom)
}

function Test-FileLocked {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path $Path)) { return $false }
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
        $fs.Close()
        return $false
    } catch {
        return $true
    }
}

if (-not $SkipCargoBuild) {
    if (Test-FileLocked -Path $ReleaseExe) {
        $stamp = (Get-Date).ToUniversalTime().ToString('yyyyMMdd-HHmmss')
        $rotated = Join-Path $V2Root "target\release\bridge-v2.prev-running-$stamp.exe"
        Write-Host "[Bridge V2 Packager] Rotating active running binary without terminating user window -> $rotated"
        Move-Item -LiteralPath $ReleaseExe -Destination $rotated -Force
    }

    Push-Location $V2Root
    try {
        Write-Host "[Bridge V2 Packager] Building optimized Windows x64 release binary..."
        & $CargoExe build --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path $ReleaseExe)) {
    throw "Release binary not found at: $ReleaseExe"
}

New-Item -ItemType Directory -Path $DistRoot -Force | Out-Null
$DistPackagedExe = Join-Path $StageDir 'bridge-v2.exe'
if (Test-Path -LiteralPath $StageDir) {
    if (Test-FileLocked -Path $DistPackagedExe) {
        $stamp = (Get-Date).ToUniversalTime().ToString('yyyyMMdd-HHmmss')
        $rotatedDist = Join-Path $DistRoot "bridge-v2.prev-dist-running-$stamp.exe"
        Write-Host "[Bridge V2 Packager] Rotating active dist running binary without terminating user window -> $rotatedDist"
        Move-Item -LiteralPath $DistPackagedExe -Destination $rotatedDist -Force
        Get-ChildItem -LiteralPath $StageDir -Force | ForEach-Object {
            if (-not (Test-FileLocked -Path $_.FullName)) {
                Remove-Item -LiteralPath $_.FullName -Recurse -Force
            }
        }
    } else {
        Remove-Item -LiteralPath $StageDir -Recurse -Force
    }
}
if (Test-Path -LiteralPath $ZipPath) {
    Remove-Item -LiteralPath $ZipPath -Force
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

# 1. Copy standalone optimized executable
$PackagedExe = Join-Path $StageDir 'bridge-v2.exe'
Copy-Item -LiteralPath $ReleaseExe -Destination $PackagedExe -Force
$ExeBytes = (Get-Item -LiteralPath $PackagedExe).Length
$ExeSha256 = (Get-FileHash -LiteralPath $PackagedExe -Algorithm SHA256).Hash.ToLowerInvariant()
$BuildUtc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')

# 2. Generate HUONG_DAN_SU_DUNG.md (Vietnamese Personal User Guide)
$GuidePath = Join-Path $StageDir 'HUONG_DAN_SU_DUNG.md'
$GuideContent = @"
# HƯỚNG DẪN SỬ DỤNG BRIDGE V2 (BẢN PORTABLE WINDOWS 11 x64)

Phiên bản: **Bridge V2 $PackageVersion** (`windows-x86_64` · Giao diện gốc Rust + Slint · SQLite Schema `v9`)

---

## 1. Khởi chạy Ứng dụng Portable (Không cần cài đặt)

- Giải nén thư mục `$PackageName` vào bất kỳ vị trí thuận tiện nào trên máy (ví dụ: `D:\Apps\$PackageName`).
- Chạy trực tiếp tệp **`bridge-v2.exe`**.
- Bridge V2 là ứng dụng desktop gốc độc lập (không phụ thuộc WebView2, Node runtime nội bộ hay Bridge V1).
- **Yêu cầu công cụ CLI gốc trên máy:** Đảm bảo bạn đã đăng nhập sẵn `codex` (`codex app-server`) và `agy` (`agy acp`) trên Windows. Bridge V2 sử dụng trực tiếp phiên xác thực gốc của CLI và không bao giờ lưu khóa bí mật hay mật khẩu của bạn.

---

## 2. Nơi Lưu Trữ Dữ Liệu Bền Vững

Toàn bộ cấu hình, dự án đã đăng ký, lịch sử hội thoại, quy trình điều phối, kho sản phẩm (`artifacts_registry`) và bộ nhớ đệm dịch thuật được lưu tách biệt hoàn toàn khỏi thư mục chương trình tại:

- `%LOCALAPPDATA%\BridgeV2\state.sqlite3` (chế độ `WAL` an toàn chống hỏng dữ liệu).

Nhờ vậy, khi cập nhật bản `bridge-v2.exe` mới, bạn chỉ cần ghi đè thư mục ứng dụng mà **không mất bất kỳ phiên làm việc hay dữ liệu nào**.

---

## 3. Kết Nối 5 Agent Slot (Chỉ cần gắn 1 lần)

Mở trang **Agent** ở thanh điều hướng bên trái để kiểm tra và gắn phiên cho 5 Slot chuẩn:
1. **Slot 1 · Codex** (`OpenAI Codex CLI` — Giám sát trưởng & Duyệt kỹ thuật cuối, chỉ đọc mã nguồn `CSG10`).
2. **Slot 2 · Hydrogen** (`AGY ACP` — Khảo sát & Nghiên cứu nhanh).
3. **Slot 3 · Neon** (`AGY ACP` — Thực thi chính).
4. **Slot 4 · Carbon** (`AGY ACP` — Kiểm chứng viên độc lập theo chế độ *Blind-First*).
5. **Slot 5 · Flexible** (`AGY ACP` — Linh hoạt có kiểm soát, bắt buộc xóa ngữ cảnh trước khi đổi vai trò).

> **Định tuyến Model & Mức suy luận Tự động:** Bạn không cần chỉnh tay Model hay Effort. Bridge V2 tự động chọn mức suy luận tối thiểu đủ dùng (`CX1 -> Thấp`, `CX2 -> Trung bình`, `CX3/CX4 -> Cao`) và tự nâng bậc suy luận có nguyên nhân nếu bước sửa đổi lặp lại lỗi.

---

## 4. Quy Trình Làm Việc Hằng Ngày

1. **Chọn Dự án:** Chọn dự án ở góc trên bên trái (hoặc nhấn **`+ Thêm Dự án`** để đăng ký thư mục mã nguồn thực trên máy).
2. **Trao đổi & Lập kế hoạch với Codex (`Tương tác`):**
   - Chọn **Slot 1 · Codex**, bật nút **`✦ Hỏi Codex Lập Kế hoạch`**, nhập yêu cầu của bạn và nhấn **Gửi**.
   - Codex sẽ phân tích mã nguồn và đề xuất **Thẻ Kế hoạch Quy trình** ngay trong khung chat (hỗ trợ cả kế hoạch đơn tác vụ hoặc chuỗi `2..5` tác vụ tuần tự phụ thuộc).
3. **1-Click Duyệt & Thực thi (`Quy trình`):**
   - Nhấn **`✓ Duyệt & Bắt đầu Quy trình`** ngay trên Thẻ Kế hoạch.
   - Bridge V2 tự động cấp quyền ghi có phạm vi đúng danh sách tệp mục tiêu (`target_paths`), chuyển tiếp tuần tự qua **Thực thi (Neon) -> Kiểm chứng Độc lập Mù trước (Carbon) -> Duyệt Kỹ thuật Cuối (Codex)** trong giới hạn ngân sách `5 / 5 / 3 / 3 / 2`.
   - Nhấp vào từng thẻ bước trên sơ đồ để xem ngay **`Nhiệm vụ bước này:`**, **`Kết quả thực hiện:`**, và mở mục thu gọn **`▸ Xem Prompt kỹ thuật đã gửi`** (`PAM01` / `PAM02`) khi cần kiểm tra chi tiết.
4. **Nghiệm thu & Bảo toàn Mã VCP (`Commit cục bộ`):**
   - Sau khi Codex duyệt kỹ thuật (`VERDICT: APPROVE`), nhấn **`Nghiệm thu Cuối (Người dùng)`** để hoàn tất tác vụ.
   - Nếu dự án là kho Git và bạn bật **`Cho phép Commit cục bộ VCP`** trong `Cài đặt -> Bảo mật`, bạn có thể nhấn **`Bảo toàn Mã (Commit cục bộ VCP)`**: Bridge V2 đối chiếu mã băm `SHA-256` từng tệp mục tiêu với bản đã duyệt rồi mới commit cục bộ (tuyệt đối **không bao giờ** chạy `git push`).

---

## 5. Đa Ngôn Ngữ & Dịch Thuật Tức Thì (`🌐 Dịch sang Tiếng Việt`)

- Mặc định toàn bộ giao diện và yêu cầu đầu ra Agent sử dụng **Tiếng Việt** (có thể chuyển tức thì sang **English** tại `Cài đặt -> Chung`).
- Với các phản hồi hoặc bằng chứng bằng tiếng Anh, nhấn nút **`🌐 Dịch sang Tiếng Việt`** ngay trên thẻ tin nhắn hoặc `Bảng thông tin`: hệ thống dịch qua luồng dịch độc lập siêu nhẹ và lưu đệm vào SQLite để ẩn/hiện tức thì mà không ảnh hưởng tới 5 Slot hay ngân sách `5/5/3/3/2`.

---

## 6. Hồ Sơ Đa Kế Hoạch `.bridge/`, Thông Báo Âm Thanh & Theo Dõi Hạn Mức 5 Giờ / Hàng Tuần

- **Kho hồ sơ đa kế hoạch (`.bridge/` & `.gitignore`):**
  - Mỗi kế hoạch/quy trình điều phối được lưu tự động thành thư mục riêng biệt tại `<thư_mục_dự_án>\.bridge\plans\<YYYY-MM-DD>_<TASK-ID>_<slug>\` (`01-ke-hoach.md`, `02-thuc-thi.md`, `03-kiem-chung-doc-lap.md`, `04-nghiem-thu-vcp.md`) kèm danh mục tổng `<thư_mục_dự_án>\.bridge\INDEX.md` — **không bao giờ ghi đè kế hoạch cũ** và **không làm bẩn thư mục `docs/` chính thức** của dự án.
  - Tự động thêm `.bridge/` vào `.gitignore` của dự án (có thể tùy chỉnh tên thư mục, đồng bộ `INDEX.md` hoặc mở nhanh trong Explorer tại `Cài đặt -> Thành phẩm` và `Không gian làm việc`).
- **Âm thanh báo hiệu (Windows Chime) & Thẻ thông báo góc dưới phải:**
  - Khi Agent trả lời xong lượt chat trực tiếp hoặc khi quy trình hoàn tất / dừng chờ cổng phê duyệt, Bridge V2 phát âm báo nhẹ không chặn giao diện và hiện thẻ thông báo gọn ở góc dưới phải (nhấn vào thẻ để mở ngay trang/Slot liên quan; bật/tắt hoặc bấm **`🔔 Thử âm thanh & thông báo`** tại `Cài đặt -> Tổng quan`).
- **Đồng hồ Hạn mức Trực tiếp `5 giờ` & `Tuần` (`Codex Pro` + `AGY Ultra`):**
  - Khung **`Hạn mức gói`** ở thanh bên trái hiển thị trực tiếp `% còn lại` cho cả **Codex Pro** (`5h` & `Tuần`) và **AGY Ultra** (`5h` & `Tuần`, đọc từ `agy usage --json`) với biểu tượng vòng cung kép và viên kim cương trung tâm; rê chuột vào từng ô để xem thời điểm làm mới chi tiết hoặc nhấn **`↻`** để cập nhật ngay (không tiêu tốn token AI).

---

## 7. Bảo Dưỡng, Dọn Dẹp & Cập Nhật An Toàn

- **Dọn tác vụ cũ/nháp:** Vào `Cài đặt -> Nâng cao -> Dọn dẹp Quy trình & Bảo dưỡng Kho dữ liệu` khi hệ thống đang ở trạng thái **Nghỉ (Idle)** để xóa gọn các quy trình đã xong/hủy hoặc bản nháp chưa chạy (vẫn giữ nguyên 100% phiên kết nối 5 Slot, mục yêu thích và bộ đếm ngân sách).
- **Cập nhật phiên bản mới:** Gói đóng gói tự động xoay tên tệp `.exe` đang mở mà không bao giờ tắt ngang cửa sổ của bạn; kiểm tra toàn vẹn tệp bất cứ lúc nào bằng `SHA256SUMS.txt`.
"@
Write-Utf8NoBom -Path $GuidePath -Content $GuideContent

# 3. Generate THIRD_PARTY_NOTICES.txt (X.19 §33)
$NoticesPath = Join-Path $StageDir 'THIRD_PARTY_NOTICES.txt'
$NoticesContent = @"
BRIDGE V2 — THIRD-PARTY OPEN-SOURCE SOFTWARE NOTICES
====================================================

Bridge V2 ($PackageVersion) is built with the Rust programming language and incorporates
the following open-source components under their respective permissive licenses:

1. Rust Standard Library & Runtime
   License: MIT OR Apache-2.0
   https://www.rust-lang.org/policies/licenses

2. Slint UI Framework (slint / slint-build 1.19.1)
   License: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0
   https://slint.dev/

3. Tokio Asynchronous Runtime (tokio 1.43)
   License: MIT
   https://github.com/tokio-rs/tokio

4. Rusqlite & Bundled SQLite Engine (rusqlite 0.32 / SQLite Public Domain)
   License: MIT (rusqlite) / Public Domain (SQLite C engine)
   https://github.com/rusqlite/rusqlite
   https://www.sqlite.org/copyright.html

5. Pulldown-Cmark CommonMark Parser (pulldown-cmark 0.13)
   License: MIT
   https://github.com/pulldown-cmark/pulldown-cmark

6. Serde & Serde JSON Serialization (serde 1.0 / serde_json 1.0)
   License: MIT OR Apache-2.0
   https://github.com/serde-rs/serde

7. Chrono Date & Time Library (chrono 0.4)
   License: MIT OR Apache-2.0
   https://github.com/chronotope/chrono

8. Arboard Cross-Platform Clipboard (arboard 3.7)
   License: MIT OR Apache-2.0
   https://github.com/1Password/arboard

9. Uuid Identifier Generator (uuid 1.12)
   License: MIT OR Apache-2.0
   https://github.com/uuid-rs/uuid

Note: Candidate file SHA-256 verification inside Bridge V2 is implemented natively
in pure Rust (FIPS 180-4) with zero external cryptographic DLL dependencies.
External native AI CLIs (`codex` and `agy`) are invoked out-of-process from the
user's host system and are not bundled or redistributed inside this package.
"@
Write-Utf8NoBom -Path $NoticesPath -Content $NoticesContent

# 4. Generate release-manifest.json (X.19 §23)
$ManifestPath = Join-Path $StageDir 'release-manifest.json'
$ManifestObj = [ordered]@{
    application_name          = 'Bridge V2'
    package_name              = $PackageName
    version                   = $PackageVersion
    crate_package_version     = '0.1.0'
    target                    = 'windows-x86_64'
    os_minimum                = 'Windows 11 x64'
    distribution_format       = 'portable-standalone'
    ui_engine                 = 'Slint 1.19.1 Native Embedded'
    sqlite_schema_version     = 9
    persistent_data_directory = '%LOCALAPPDATA%\BridgeV2'
    persistent_database_file  = '%LOCALAPPDATA%\BridgeV2\state.sqlite3'
    v1_runtime_dependency     = 'none'
    webview_node_dependency   = 'none'
    external_prerequisites    = @(
        [ordered]@{
            id       = 'codex'
            protocol = 'codex app-server (JSON-RPC over stdio)'
            role     = 'Slot 1 Chief Supervisor & Final Technical Review (Read-Only CSG10)'
        },
        [ordered]@{
            id       = 'agy'
            protocol = 'agy acp (Agent Client Protocol JSON-RPC over stdio)'
            role     = 'Slots 2..5 Scoped Survey, Implementation & Blind-First Independent Verification'
        }
    )
    executable                = [ordered]@{
        file_name  = 'bridge-v2.exe'
        size_bytes = $ExeBytes
        sha256     = $ExeSha256
    }
    built_at_utc              = $BuildUtc
}
$ManifestJson = $ManifestObj | ConvertTo-Json -Depth 6
Write-Utf8NoBom -Path $ManifestPath -Content ($ManifestJson + "`n")

# 5. Generate SHA256SUMS.txt (X.19 §24) in deterministic filename order
$ShaSumsPath = Join-Path $StageDir 'SHA256SUMS.txt'
$PayloadFiles = @('bridge-v2.exe', 'HUONG_DAN_SU_DUNG.md', 'release-manifest.json', 'THIRD_PARTY_NOTICES.txt')
$ShaLines = foreach ($fname in $PayloadFiles) {
    $fpath = Join-Path $StageDir $fname
    if (-not (Test-Path -LiteralPath $fpath)) {
        throw "Expected packaged file missing: $fpath"
    }
    $hash = (Get-FileHash -LiteralPath $fpath -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $fname"
}
Write-Utf8NoBom -Path $ShaSumsPath -Content (($ShaLines -join "`n") + "`n")

# 6. Verify strict package hygiene (exactly 5 approved files; zero DB/cache/source/secrets)
$ActualFiles = @(Get-ChildItem -LiteralPath $StageDir -Force | Select-Object -ExpandProperty Name | Sort-Object)
$ExpectedFiles = @('bridge-v2.exe', 'HUONG_DAN_SU_DUNG.md', 'release-manifest.json', 'SHA256SUMS.txt', 'THIRD_PARTY_NOTICES.txt') | Sort-Object
if (($ActualFiles -join ',') -ne ($ExpectedFiles -join ',')) {
    throw "Package hygiene check failed! Expected [$($ExpectedFiles -join ', ')], found [$($ActualFiles -join ', ')]"
}

foreach ($line in (Get-Content -LiteralPath $ShaSumsPath)) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $parts = $line -split '  ', 2
    $expectedHash = $parts[0].Trim()
    $relFile = $parts[1].Trim()
    $actualHash = (Get-FileHash -LiteralPath (Join-Path $StageDir $relFile) -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expectedHash -ne $actualHash) {
        throw "SHA-256 verification failed for $relFile (expected $expectedHash, got $actualHash)"
    }
}

# 7. Create standalone ZIP archive
Compress-Archive -Path $StageDir -DestinationPath $ZipPath -CompressionLevel Optimal -Force
$ZipBytes = (Get-Item -LiteralPath $ZipPath).Length
$ZipSha256 = (Get-FileHash -LiteralPath $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()

Write-Host "[Bridge V2 Packager] Portable release assembled & verified successfully:"
Write-Host "  Directory : $StageDir"
Write-Host "  ZIP       : $ZipPath ($ZipBytes bytes)"
Write-Host "  ZIP SHA256: $ZipSha256"
Write-Host "  EXE SHA256: $ExeSha256"
