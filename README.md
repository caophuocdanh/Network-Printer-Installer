# Network Printer Installer

Ứng dụng desktop Windows viết bằng **Rust + Win32 Native UI** (phong cách Windows 7, Common Controls v6) giúp cấu hình, cài đặt hàng loạt máy in mạng qua địa chỉ IP và xuất gói cài đặt di động sang máy khác.

## Tính năng
- **Tự động kiểm tra quyền Administrator:** Tự động yêu cầu nâng quyền UAC ngay khi khởi động (hỗ trợ `--no-elevate` để debug).
- **Nạp driver `.inf`:** Chọn thư mục driver, tự động quét đệ quy các tệp `.inf` (hỗ trợ UTF-16LE, UTF-16BE, UTF-8, ANSI) và trích xuất danh sách tùy chọn model/phiên bản driver.
- **Quản lý danh sách máy in:** Thêm nhiều máy in vào hàng đợi, hỗ trợ chọn nhiều dòng (`Ctrl`/`Shift + Click`), xóa mục đang chọn hoặc xóa toàn bộ.
- **Cài đặt tự động:** Cài đặt các máy in đang chọn (`Install Selected`) hoặc toàn bộ (`Install All`) qua `pnputil.exe` và PowerShell `PrintManagement` (`Add-PrinterDriver`, `Add-PrinterPort`, `Add-Printer`).
- **Xuất gói cài đặt di động (`Export`):** Đóng gói thư mục `drivers/` (chống copy trùng) kèm `install-printers.ps1` và `install-printers.cmd` sử dụng đường dẫn tương đối để chạy trên máy khác không cần nhập lại thông tin.
- **Lưu cấu hình realtime:** Tự động lưu và khôi phục thông tin đang nhập cùng danh sách máy in vào `printer-installer.config.json`.

## Yêu cầu build
- Rust toolchain (`x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools (MSVC `link.exe` và Windows SDK `rc.exe`)

## Build & Test
Chạy trong **x64 Native Tools Command Prompt for VS 2022** (hoặc sau khi gọi `vcvars64.bat`):

```bat
cargo test --offline
cargo build --release --offline
```

File thực thi sau khi build nằm tại `target\release\printer-installer.exe`.
