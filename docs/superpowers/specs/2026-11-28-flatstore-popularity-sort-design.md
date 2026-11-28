# Flat Store — Thiết kế bổ sung: Sắp xếp mặc định theo lượt tải về (`installs_last_month`)

**Ngày:** 2026-11-28  
**Tham chiếu:** [2026-11-27-flatstore-phase1-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-27-flatstore-phase1-design.md)

---

## 1. Mục tiêu & Lý do

Giúp người dùng cuối dễ nhận biết các ứng dụng phổ biến, đáng tin cậy ngay khi mở trang chủ (`Browse`) và khi tìm kiếm, bằng cách sắp xếp theo **số lượt cài đặt/tải về hàng tháng (`installs_last_month`)** từ Flathub kết hợp dấu xác minh chính chủ (`verified`).

## 2. Phương án đã chốt (Cách 1)

* **Cách 1 (Đã chọn):** Mở app vẫn đọc AppStream cache cục bộ ngay lập tức (không chặn UI chờ mạng) + đọc file cache lượt tải cục bộ (`$XDG_CACHE_HOME/flatstore/popularity.json` hoặc `~/.cache/flatstore/popularity.json`). Nếu cache chưa có hoặc cũ hơn **24 giờ**, `flatstore-worker` tự động tải dữ liệu mới từ Flathub API v2 (`GET https://flathub.org/api/v2/collection/popular?page=N&per_page=1000`, tổng 4 trang cho ~3.400 app) ở luồng nền rồi phát sự kiện cập nhật danh sách.
* **Cách 2 (Loại):** Thuần offline với bảng tĩnh đóng gói sẵn — không cập nhật được app mới và không phản ánh lượt tải thực tế.

## 3. Ràng buộc & Phi mục tiêu

* **Không chặn UI:** Lỗi mạng, timeout hoặc offline không được làm hỏng hoặc treo ứng dụng; vẫn giữ danh mục AppStream + xếp theo `verified` → tên A–Z.
* **Không tự làm khi không có trong scope:** Chưa tải icon/screenshot hay thêm biểu đồ lịch sử lượt tải.
* **Phạm vi dữ liệu:** Áp dụng số liệu từ Flathub API cho các entry thuộc remote `flathub` (hoặc khớp `app_id`); các remote khác không có trong bảng sẽ có `monthly_downloads = None`.

## 4. Chi tiết thiết kế (Các quyết định kỹ thuật)

* **Dependencies mới (`flatstore-core`):** `ureq` (blocking HTTP + TLS nhẹ, không cần Tokio), `serde` (derive) + `serde_json`. *(Call: dùng `ureq` v2/v3 với timeout ngắn 10s/request để giữ binary gọn và đồng bộ với `std::thread` worker.)*
* **Mô hình (`model.rs` & `appstream.rs`):**
  * Thêm `pub monthly_downloads: Option<u64>` và `pub verified: bool` vào `AppEntry`.
  * `appstream.rs`: đọc `<custom><value key="flathub::verification::verified">true</value></custom>` để điền `verified` ngay khi parse XML cục bộ.
* **Cache & Flathub Sync (`popularity.rs`):**
  * Lưu JSON tại `$XDG_CACHE_HOME/flatstore/popularity.json` (fallback `~/.cache/flatstore/popularity.json`) gồm `fetched_at_unix: u64` và `counts: HashMap<String, u64>`.
  * Khi `LoadCatalog` chạy: đọc cache đĩa ngay (nếu có) để gán `monthly_downloads` cho catalog lập tức. Nếu cache thiếu hoặc hết hạn 24h, sau khi phát `CatalogLoaded`, worker tải nền từ `https://flathub.org/api/v2/collection/popular?page=1..totalPages&per_page=1000`, ghi nguyên tử ra cache (write temp + rename), rồi phát `WorkerEvent::PopularityUpdated(HashMap<String, u64>)` (lỗi mạng ghi vào warning nhẹ hoặc bỏ qua êm, không làm mất danh mục đang xem).
* **Thuật toán sắp xếp (`search.rs`):**
  * **Trang chủ (`query` rỗng):** Sắp xếp theo `(monthly_downloads DESC, verified DESC, name ASC, id ASC)`.
  * **Tìm kiếm (`query` có từ khóa):** Giữ nguyên tầng khớp độ liên quan (`0`: prefix tên → `1`: chứa trong tên → `2`: khớp ID → `3`: khớp mô tả), và **trong cùng một tầng** xếp theo `(monthly_downloads DESC, verified DESC, name ASC, id ASC)`. *(Call: ưu tiên tầng khớp trước lượt tải để tìm từ khóa cụ thể không bị app phổ biến khác chen lên trước.)*
* **Hiển thị TUI (`ui.rs`):**
  * Danh sách `Browse`: hiển thị thêm badge gọn khi có số liệu (ví dụ `★ 232k/mo` hoặc `✓` xanh cho `verified`) ở tag bên phải để người dùng thấy rõ độ phổ biến.
  * Màn hình `Detail`: hiển thị thêm dòng `Monthly installs` và trạng thái `Verified: Yes/No`.
  * Khi nhận `WorkerEvent::PopularityUpdated` trong `TuiApp`, cập nhật `monthly_downloads` trên `apps` và gọi `refilter()` (giữ `selected` ở đầu hoặc cố gắng giữ đúng `AppKey` đang chọn nếu đang duyệt).

## 5. Tiêu chí kiểm chứng

* Unit test cho `popularity.rs` (đọc/ghi cache, TTL 24h, parse JSON Flathub popular response), `appstream.rs` (`flathub::verification::verified`), `search.rs` (sort mặc định theo lượt tải + sort trong từng tầng tìm kiếm), và `TuiApp` (`PopularityUpdated`).
* Chạy thực tế `flatstore --tui`: khi khởi động thấy danh sách sắp xếp theo lượt tải từ Flathub (ví dụ Sober, Firefox, OBS, v.v. ở top đầu) và tìm kiếm giữ app phổ biến đứng đầu mỗi nhóm khớp.
