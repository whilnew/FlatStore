# Flat Store — Thiết kế bổ sung: Đa chế độ hiển thị & Icon Grid trên Kitty

**Ngày:** 2026-11-28  
**Tham chiếu:** [2026-11-27-flatstore-phase1-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-27-flatstore-phase1-design.md)

---

## 1. Mục tiêu

Bổ sung nhiều kiểu hiển thị danh mục trong `flatstore-tui` kèm bảng tùy chọn chuyển kiểu (`v`), đồng thời tự nhận diện terminal **Kitty** để kích hoạt giao diện lưới ô có **Icon render trực tiếp qua Kitty Graphics Protocol nằm ở trên và tên ứng dụng ở dưới** (kiểu bảng tuần hoàn / Microsoft Store).

## 2. Chốt thiết kế từ trao đổi

* **3 kiểu hiển thị (`ViewMode`):**
  1. **`List`:** Hiển thị mỗi ứng dụng trên 1 dòng nằm ngang như hiện tại (mặc định ngoài Kitty).
  2. **`CardGrid`:** Lưới nhiều ô dạng thẻ chữ (tên app, badge `[✓]`/`Verified`, lượt tải, remote) — hoạt động trên mọi terminal.
  3. **`IconGrid` (Kitty-only):** Lưới nhiều ô, mỗi ô gồm vùng **Icon PNG render qua Kitty nằm phía trên** và **tên app + badge gọn nằm phía dưới** — **tự chọn làm mặc định khi chạy trong Kitty, và ẩn hoàn toàn khỏi bảng tùy chọn hiển thị khi không detect được Kitty**.
* **Cách render Icon (Hướng A):** Dùng **Kitty Graphics Protocol thuần (`f=100` — PNG gốc)** đọc trực tiếp PNG `64x64` (fallback `128x128`) từ thư mục `icons/` cục bộ của AppStream cache, không kéo thêm crate `image`.

## 3. Chi tiết kiến trúc

### 3.1. Phân giải đường dẫn icon (`flatstore-core`)
* `AppEntry` (`model.rs`) thêm trường `pub icons_dir: Option<PathBuf>`.
* `load_appstream_catalog` (`appstream.rs`) gán `icons_dir = source.path.parent().map(|p| p.join("icons"))` (và `merge_catalog` giữ nguyên khi nhân bản metadata khác scope).
* Thêm `AppEntry::resolve_icon_path(&self) -> Option<PathBuf>` kiểm tra `icons/64x64/<icon_name>` rồi `icons/128x128/<icon_name>` theo yêu cầu (lazy, chỉ kiểm tra file đĩa cho các ô đang hiển thị trên màn hình).

### 3.2. Nhận diện Kitty & Truyền ảnh (`flatstore-tui/src/kitty.rs`)
* `detect_kitty()`: trả về `true` nếu `KITTY_WINDOW_ID` khác rỗng, hoặc `TERM` là `xterm-kitty` / bắt đầu bằng `xterm-kitty-`, hoặc `TERM_PROGRAM` là `kitty` (không phân biệt hoa thường).
* **Giao thức Kitty Graphics Protocol:**
  * Truyền PNG qua chunk base64 4096 byte với `a=t,f=100,t=d,i=<id>,q=2` (`q=2` tắt phản hồi APC để không nhiễu stdin `crossterm`).
  * Mỗi khung vẽ `IconGrid`: gửi `\x1b_Ga=d,d=a,q=2\x1b\\` xóa các placement cũ trên màn hình (nhưng giữ ảnh đã truyền trong bộ nhớ Kitty qua cache LRU tối đa 256 ảnh), rồi đặt lại từng ô đang hiển thị bằng `SetCursorPosition` + `\x1b_Ga=p,i=<id>,p=1,c=<cols>,r=<rows>,C=1,q=2\x1b\\` (`C=1` giữ nguyên vị trí con trỏ).
  * Khi chuyển sang `Detail`, mở popup chọn kiểu hiển thị, chuyển sang `List`/`CardGrid`, hoặc thoát/panic (`TerminalGuard::drop`), gửi `\x1b_Ga=d,d=a,q=2\x1b\\` (hoặc `d=A` khi thoát app) để dọn sạch toàn bộ ảnh khỏi màn hình & RAM Kitty.

### 3.3. Bảng chọn kiểu hiển thị & Điều hướng lưới (`flatstore-tui/src/app.rs`, `ui.rs`)
* Phím `v` (khi đang ở `Browse` và không gõ tìm kiếm) mở popup **Display Mode** liệt kê các kiểu hợp lệ cho terminal hiện tại (`available_view_modes()`). `j`/`k`/`↑`/`↓` chọn dòng, `Enter` áp dụng, `Esc`/`v`/`q` đóng popup.
* Trong `CardGrid` / `IconGrid`:
  * Tự chia số cột (`grid_cols`) và số hàng (`grid_rows`) vừa khít chiều rộng/cao cửa sổ terminal.
  * Điều hướng 4 hướng: `h`/`←` (trái), `l`/`→` (phải), `j`/`↓` (xuống 1 hàng = `+grid_cols`), `k`/`↑` (lên 1 hàng = `-grid_cols`), `PgUp`/`PgDn` (cuộn theo trang lưới), `g`/`G` (đầu/cuối).
  * Tự động cuộn cửa sổ hiển thị (viewport row offset) theo hàng của ô đang chọn.
  * Ô không có file icon cục bộ vẫn hiển thị khung placeholder gọn ở phần ảnh để lưới đều hàng.

## 4. Tiêu chí kiểm chứng

* Unit test cho `resolve_icon_path`, `detect_kitty_from_env`, ẩn `IconGrid` khỏi `available_view_modes()` khi không phải Kitty, hiển thị & mặc định `IconGrid` khi là Kitty, điều hướng lưới 4 hướng, popup chọn `v`, mã hóa escape sequence Kitty (`a=t`/`a=p`/`d=a`/`d=A`, chunking 4096 byte, `q=2`), và render `TestBackend` cho cả 3 chế độ + popup.
* `cargo test --workspace --offline` và `cargo clippy --workspace --all-targets --offline -- -D warnings` sạch lỗi/cảnh báo.
* Kiểm tra trực tiếp trong chế độ giả lập Kitty (`KITTY_WINDOW_ID=1`, `TERM=xterm-kitty`) xác nhận các chuỗi Kitty Graphics Protocol được xuất đúng tọa độ ô icon và tự dọn sạch khi thoát/chuyển màn hình.
