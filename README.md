# Farm iOS Rust 🇻🇳

Hệ thống quản lý **iPhone Farm** và **Tự động hóa TikTok** được viết lại hoàn toàn bằng **Rust**, chuyển đổi từ dự án gốc [prod-FARM-IOS-Core](https://github.com/annayal-consumerxai/prod-FARM-IOS-Core) (Apache-2.0) với **giao diện Tiếng Việt thân thiện**, chạy gọn nhẹ trong **1 tệp thực thi duy nhất** (không cần Node.js hay Docker PostgreSQL).

## ✨ Tính năng chính

- **Quản lý nhiều iPhone thật qua USB / WebDriverAgent (WDA):**
  - Tự động quét thiết bị qua `idevice_id` / `xcrun xctrace` hoặc thêm nhanh bằng UDID.
  - Quy trình thêm thiết bị mới có hướng dẫn từng bước (kiểm tra kết nối, cấu hình tọa độ, cổng WDA/MJPEG, tài khoản TikTok và mã khóa màn hình).
  - Ngắt kết nối tạm thời / kết nối lại từng thiết bị an toàn.
- **Điều khiển màn hình iPhone trực tiếp trên trình duyệt:**
  - Xem trực tiếp luồng hình ảnh MJPEG thời gian thực.
  - Click để chạm, kéo chuột để vuốt, kèm bảng nút điều hướng (Lên/Xuống/Trái/Phải) và nút hệ thống (Màn hình chính, Đánh thức, Mở khóa tự động bằng Passcode, Tắt màn hình, Tăng/Giảm âm lượng).
- **Tự động hóa TikTok với Humanizer (giả lập người thật):**
  - **Lướt TikTok tự động (Doomscroll):** 3 chế độ hành vi (*Lướt nhanh / Tự nhiên / Tương tác cao*), tự động thả tim, lưu video, độ trễ phân phối chuẩn (70%–130%), lệch điểm chạm Gaussian (≤ 6px), quỹ đạo vuốt cong Bezier bậc 2.
  - **Đăng bài TikTok (Video / Slideshow 1–3 ảnh):** Tự động đẩy media sang iPhone qua WDA, kiểm tra trạng thái ô chọn bằng phân tích pixel thực, gõ mô tả theo từng cụm tự nhiên, hỗ trợ link nhạc TikTok, **Lưu nháp (Drafts)** hoặc **Đăng công khai** (có xác nhận an toàn và không tự chạy lại để tránh đăng trùng).
- **Bộ lập lịch bền vững (SQLite):**
  - Hỗ trợ chạy ngay, hẹn giờ 1 lần, lặp lại hàng ngày hoặc hàng tuần theo múi giờ (mặc định `Asia/Ho_Chi_Minh`).
  - Theo dõi nhật ký trực tiếp, tạm dừng / tiếp tục / hủy lịch, dừng khẩn cấp hoặc chạy lại tác vụ lỗi.
- **Hiệu chỉnh điểm chạm trực quan (Touch Points):**
  - Click trực tiếp lên ảnh màn hình iPhone để căn chỉnh tọa độ cho từng dòng máy khác nhau.
- **Trang Hướng dẫn sử dụng tích hợp sẵn:** Truy cập ngay tại `/guide` trên giao diện web.

---

## 🚀 Hướng dẫn cài đặt & chạy nhanh (3 bước)

### Yêu cầu
- [Rust & Cargo](https://rustup.rs/) (phiên bản 1.80+ khuyến nghị)
- iPhone thật đã bật **Chế độ nhà phát triển (Developer Mode)** và chạy **WebDriverAgent (WDA)** (xem thư mục `Patches/` nếu cần vá WDA).

### Bước 1: Tải mã nguồn và cấu hình
```bash
git clone https://github.com/chieunh2008/farm-ios-rust.git
cd farm-ios-rust
cp .env.example .env
```

### Bước 2: Biên dịch và khởi chạy
```bash
cargo run --release
```
> Hệ thống tự động tạo cơ sở dữ liệu SQLite tại `.scheduler-data/farm.db` và khởi động cùng lúc **Giao diện Web + Worker lập lịch + Trình giám sát WDA**.

### Bước 3: Mở giao diện Tiếng Việt trên trình duyệt
- **Bảng điều khiển thiết bị:** http://127.0.0.1:3000
- **Tác vụ & Lịch chạy:** http://127.0.0.1:3000/tasks
- **Hướng dẫn sử dụng đơn giản:** http://127.0.0.1:3000/guide

---

## ⚙️ Các chế độ chạy CLI

```bash
farm-ios all          # Mặc định: chạy Web + Worker + Giám sát WDA
farm-ios web          # Chỉ chạy máy chủ Web & REST API
farm-ios worker       # Chỉ chạy Worker xử lý lịch trình nền
farm-ios wda-service  # Chỉ chạy trình giám sát kết nối WDA
farm-ios migrate      # Chỉ khởi tạo / cập nhật bảng SQLite
```

## 🔒 Bảo mật

- Mặc định máy chủ chỉ lắng nghe trên `127.0.0.1:3000` (nội bộ).
- Nếu bạn đổi `WEB_HOST` sang `0.0.0.0` để truy cập từ máy khác, hệ thống **bắt buộc** phải cấu hình `PHONE_FARM_API_TOKEN` trong `.env`.
- Bảo vệ chống tấn công CSRF cho mọi yêu cầu ghi (`POST`, `PATCH`, `DELETE`).
- Mã khóa màn hình (`passcode`) chỉ lưu trong `devices.json` (quyền `0600`, bị git-ignore) và không bao giờ trả về qua API.

## 🧪 Chạy kiểm thử

```bash
cargo test
```

## 📄 Giấy phép & Ghi nhận

Phát hành theo giấy phép **Apache-2.0** (xem `LICENSE` và `NOTICE`).  
Chuyển đổi sang Rust và Việt hóa giao diện từ dự án mã nguồn mở [annayal-consumerxai/prod-FARM-IOS-Core](https://github.com/annayal-consumerxai/prod-FARM-IOS-Core) (Agniverse / An Nayal).
