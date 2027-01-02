# BatteryHub Add-on: Antigravity Quota

Tiện ích mở rộng (add-on) viết bằng **Rust** dành cho [BatteryHub](https://github.com/ferloom/Wireless-Device-Battery-Monitor), giúp theo dõi trực tiếp hạn mức (**quota**) các nhóm model Google Antigravity ngay trên thanh tác vụ Windows.

<p align="center">
  <img src="docs/preview.png" alt="Hover Card của Quota Antigravity trên BatteryHub" width="360">
</p>

## Tính năng

- **Hiển thị trực tiếp trên Taskbar** theo phong cách gốc của BatteryHub (vòng tròn tiến độ + phần trăm còn lại), hỗ trợ 4 chế độ hiển thị:
  - *Mức thấp nhất* (`Lowest quota`)
  - *Gemini 5 giờ* (`Gemini 5h`)
  - *Gemini theo tuần* (`Gemini weekly`)
  - *Từng nhóm model* (`Each group`, ví dụ `98% · 100%`)
- **Hover Card vẽ gốc (native GDI ClearType)** giống hệt `BatteryHub-Ping`:
  - Tự động theo theme Sáng/Tối, màu nhấn (Accent) và độ phân giải DPI của Windows/BatteryHub.
  - Hiển thị từng nhóm model (*Gemini Models*, *Claude and GPT models*, ...) cùng thanh tiến độ và thời gian làm mới (reset countdown) cho từng cửa sổ (`5-hour`, `Weekly`).
  - Nút **Nhấn để làm mới** ngay trên hover card, kèm click widget hoặc menu chuột phải / phím tắt để cập nhật tức thì.
- **Cảnh báo màu thông minh**: màu nhấn khi ổn định, màu vàng khi giảm thấp, chuyển đỏ khi xuống dưới ngưỡng cài đặt (`10%`, `20%`, `30%`, `50%`).
- **Hỗ trợ tiếng Việt & tiếng Anh** (`lang/vi.txt`, `lang/en.txt`).
- **Không bật cửa sổ console** (`windows_subsystem = "windows"` + `CREATE_NO_WINDOW`), chạy nền bằng luồng riêng không gây đứng giao diện.

## Yêu cầu

1. Đã cài đặt **Antigravity CLI (`agy`)** và đăng nhập tài khoản Google (chạy `agy` trong terminal nếu chưa đăng nhập).
2. Đã cài **BatteryHub 3.0+** trên Windows 10/11.
3. **Rust toolchain** (`stable-x86_64-pc-windows-gnu` hoặc `msvc`) để biên dịch file `.exe` từ mã nguồn.

## Hướng dẫn biên dịch (Build)

Mở PowerShell trong thư mục dự án và chạy:

```powershell
# Chạy unit test (kiểm tra bộ parse JSON của agy & logic hiển thị)
cargo test

# Biên dịch bản release nhỏ gọn
cargo build --release
```

Sau khi biên dịch xong, copy file `.exe` ra cùng thư mục với `addon.json`:

```powershell
Copy-Item .\target\release\batteryhub-antigravity-quota.exe .\batteryhub-antigravity-quota.exe -Force
```

## Hướng dẫn thêm vào BatteryHub

1. Mở **BatteryHub** → mục **Add-ons** → tab **Unofficial**.
2. Chọn **From a file...** và chọn file `addon.json` trong thư mục dự án.
3. Xác nhận cảnh báo bảo mật của BatteryHub để cài đặt và bật add-on.
4. Vào tab **Antigravity Quota** mới xuất hiện để tùy chỉnh chế độ hiển thị, chu kỳ làm mới (**Thời gian thực 5 giây** – 5 phút), ngưỡng cảnh báo và vị trí trên taskbar.

> **Lưu ý khi cập nhật bản build mới:** Hãy tắt công tắc add-on trong BatteryHub trước khi chọn lại **From a file...**, vì Windows sẽ khóa file `.exe` đang chạy.

## Cơ chế hoạt động

Add-on giao tiếp với BatteryHub qua giao thức JSON chuẩn `stdin`/`stdout` (tài liệu `docs/ADDONS.md` của BatteryHub) và gọi lệnh chính thức của Antigravity CLI:

```powershell
agy -p "/usage" --output-format json
```

(Tự động dự phòng sang `agy usage --json` với các phiên bản `agy` mới hơn.)

## Giấy phép

GPL-3.0-or-later, tương thích với BatteryHub.
