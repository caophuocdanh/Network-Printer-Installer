# Network Printer Installer

Ứng dụng desktop Windows viết bằng **Rust + Win32 Native UI** (Common Controls v6) giúp cấu hình, cài đặt hàng loạt máy in mạng theo địa chỉ IPv4 và đóng gói thành bộ cài di động (`.cmd`/`.ps1` hoặc một file `.exe` độc lập).

## Tính năng chính
- **Tự động nâng quyền UAC:** Kiểm tra quyền Administrator khi khởi động và tự yêu cầu nâng quyền (hỗ trợ `--no-elevate` để chạy không nâng quyền).
- **Quét & trích xuất driver `.inf`:** Quét đệ quy thư mục driver (hỗ trợ `UTF-16LE`, `UTF-16BE`, `UTF-8 BOM`, `UTF-8/ANSI`), tự động đọc `[Manufacturer]`, `[Strings]` và `DriverVer`.
- **Quản lý hàng đợi máy in:** Kiểm tra hợp lệ IPv4, hỗ trợ chọn nhiều dòng (`Ctrl`/`Shift + Click`), `Install Selected`, `Install All`, `Remove Selected`, `Clear All`.
- **Cài đặt tự động:** Nạp driver vào Windows Driver Store bằng `pnputil.exe /add-driver ... /install`, sau đó tạo driver, TCP/IP port (`IP_<ip>`) và máy in qua PowerShell `PrintManagement` (`Add-PrinterDriver`, `Add-PrinterPort`, `Add-Printer` / `Set-Printer`).
- **Export (.cmd / .ps1):** Tạo thư mục `drivers/` (khử trùng lặp theo thư mục chứa từng file `.inf`) kèm `install-printers.ps1` và `install-printers.cmd` dùng đường dẫn tương đối.
- **Export (.exe):** Đóng gói toàn bộ driver đã chọn (nén `gzip`) vào **một file `.exe` duy nhất** tự giải nén vào `%TEMP%`, tự cài đặt và tự dọn dẹp sau khi chạy; mặc định gợi ý tên file theo **Display Name** của máy in.
- **Lưu cấu hình realtime:** Tự động lưu và khôi phục input + hàng đợi vào `printer-installer.config.json`.

## Yêu cầu hệ thống
- **Khi chạy ứng dụng / gói cài đặt:**
  - Windows 10/11 (x64) với quyền **Administrator**.
  - Có sẵn `pnputil.exe` và PowerShell 5.1+ kèm module `PrintManagement`.
- **Khi build từ mã nguồn:**
  - Rust toolchain (`x86_64-pc-windows-msvc`).
  - Visual Studio 2022 Build Tools (`link.exe`) và Windows SDK (`rc.exe`).

## Cấu hình & Lưu trữ
Ứng dụng lưu trạng thái tại `printer-installer.config.json` theo thứ tự ưu tiên:
1. Cùng thư mục với `printer-installer.exe` (nếu có quyền ghi).
2. `%APPDATA%\PrinterInstaller\printer-installer.config.json`.

## Build, Test & Chạy

Mở **x64 Native Tools Command Prompt for VS 2022** (hoặc nạp `vcvars64.bat` trước khi chạy `cargo`):

```bat
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
cargo test --offline
cargo build --release --offline
```

File thực thi sau khi build nằm tại `target\release\printer-installer.exe`.

### Tham số dòng lệnh
- `--no-elevate`: Không tự yêu cầu nâng quyền UAC khi khởi động.
- `--dry-run`: (Dùng cho file `.exe` đã đóng gói) Chỉ giải nén và in các lệnh sẽ thực thi, không cài đặt thật.
- `--silent`: (Dùng cho file `.exe` đã đóng gói) Chạy không mở console và tự thoát ngay sau khi xong.

## Cấu trúc dự án

```text
├── Cargo.toml        # Khai báo dependencies và profile release (LTO, strip)
├── build.rs          # Nhúng app.manifest và biên dịch app.rc qua rc.exe
├── app.manifest      # Khai báo Common Controls v6 và DPI awareness
├── app.rc            # Resource icon ứng dụng
├── assets/app.ico    # Icon ứng dụng
└── src/
    ├── main.rs       # Giao diện Win32 API, luồng nền, và chế độ tự chạy .exe đóng gói
    └── core.rs       # Đọc .inf, cài đặt máy in, export .cmd/.ps1, đóng gói & giải nén .exe
```

## Xử lý sự cố thường gặp
- **`rc.exe` hoặc `link.exe` not found khi build:** Chưa nạp môi trường MSVC. Hãy chạy lệnh build trong *x64 Native Tools Command Prompt for VS 2022* hoặc gọi `vcvars64.bat` trước.
- **`Access is denied (os error 5)` khi `cargo build --release`:** File `target\release\printer-installer.exe` đang mở (thường ở quyền Administrator). Hãy đóng cửa sổ ứng dụng đang chạy rồi build lại.
