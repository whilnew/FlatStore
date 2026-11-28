# Flat Store (`flatstore`) — Thiết kế Giai đoạn 2 (Sidebar `M`, Hàng đợi Cài đặt `I`, Vòng đời & Overrides)

**Ngày:** 2026-11-28  
**Tham chiếu:** [2026-11-27-flatstore-phase1-design.md](file:///home/whilnew/code/projects/fstore/docs/superpowers/specs/2026-11-27-flatstore-phase1-design.md)

---

## 1. Mục tiêu & Lý do (Intent & Why)

Biến `flatstore` từ trình duyệt/xem thông tin (Giai đoạn 1) thành một **trình quản lý ứng dụng Flatpak hoàn chỉnh trên TUI và Core**, bổ sung:
1. **Thanh điều hướng bên trái (`Sidebar`, bật/tắt & focus từ mọi màn hình bằng `m`/`M`):** Chuyển nhanh giữa `Home`, `Installed`, `Updates`, `Clean Unused`, và lọc theo `Categories`.
2. **Hàng đợi cài đặt/tác vụ & Cửa sổ tiến trình (`i`/`I` từ mọi màn hình):** Cho phép xếp hàng cài/gỡ nhiều ứng dụng liên tiếp mà không phải chờ, kèm cửa sổ ở giữa màn hình hiển thị mục **Installing** (đang chạy) và **Queue** (chờ chạy) theo từng thẻ ngang có icon Kitty (tự lấp khoảng trống nếu không phải Kitty) và thanh tiến trình kéo hết chiều rộng thẻ.
3. **Quản lý vòng đời ứng dụng:** Cài đặt (`Install`), gỡ bỏ (`Uninstall` kèm tùy chọn `--delete-data`), cập nhật hàng loạt (`Update All`), và dọn runtime thừa (`Clean Unused`).
4. **Trình chỉnh sửa phân quyền tích hợp (Built-in Overrides):** Đọc/ghi an toàn `~/.local/share/flatpak/overrides/<AppID>` theo công tắc 3 trạng thái (`Default` / `Allow` / `Deny`), bảo toàn tuyệt đối các khóa nâng cao từ Flatseal.

---

## 2. Phi mục tiêu & Chống mục tiêu (Giai đoạn 2)

### Phi mục tiêu (Non-Goals)
* Chưa xây dựng giao diện đồ họa `eframe`/`egui` (Giai đoạn 3).
* Chưa hỗ trợ thêm đường dẫn filesystem tùy ý, biến môi trường tự nhập, hoặc D-Bus policy tự do trong bảng công tắc Overrides (những dòng sẵn có từ Flatseal vẫn được bảo toàn nguyên vẹn khi ghi file).
* Chưa hỗ trợ thêm/xóa remote (`flatpak remote-add` / `remote-delete`).

### Chống mục tiêu (Anti-Goals)
* Không khóa luồng render UI hay luồng truy vấn nhanh (`LoadPermissions`, `LoadCatalog`) khi một tác vụ tải/cài đặt lớn đang chạy ở nền.
* Không làm mất các thiết lập nâng cao sẵn có trong `~/.local/share/flatpak/overrides/<AppID>`.
* Không chạy thao tác xóa dữ liệu (`--delete-data`) hay gỡ/cài mà không qua bước xác nhận.

---

## 3. Thiết kế chi tiết

> **Lưu ý:** Các lựa chọn kỹ thuật dưới đây là **đề xuất thiết kế (our calls)** thống nhất với Giai đoạn 1.

### 3.1. Thanh điều hướng toàn cục (`Sidebar`, phím `m` / `M`)

* **Bật / Tắt & Focus từ mọi nơi:**
  * Nhấn `m` hoặc `M` ở **bất kỳ màn hình nào** (`Browse`, `Detail`, `Updates`, `Clean Unused` — trừ khi đang nhập chữ trong ô tìm kiếm hoặc đang mở popup con khác như Overrides/Confirm):
    * Nếu Sidebar đang **đóng**: mở Sidebar (~26 cột bên trái) và đưa focus vào Sidebar.
    * Nếu Sidebar đang **mở**: đóng Sidebar và trả focus ngay về danh sách/nội dung của màn hình hiện tại.
  * Khi Sidebar đang focus: `j`/`k`/`↑`/`↓` chọn mục; `Enter` chuyển sang mục đã chọn (nếu đang ở `Detail` thì chuyển về màn hình chính của mục đó) đồng thời đóng Sidebar để focus thẳng vào danh sách/nội dung của mục đó; `Esc`/`m`/`M` đóng Sidebar không đổi mục.
* **Các mục trong Sidebar:**
  1. **`Home`**: Danh mục cửa hàng đầy đủ (`List` / `Card Grid` / `Icon Grid`).
  2. **`Installed`**: Chỉ hiển thị các app đã cài (`FilterMode::Installed`).
  3. **`Updates`**: Danh sách cập nhật khả dụng (`flatpak remote-ls --updates`) + nút hình chữ nhật **`Update All (Enter)`**.
  4. **`Clean Unused`**: Danh sách runtime/extension thừa (`flatpak uninstall --unused` preview) + nút hình chữ nhật **`Clean Unused (Enter)`**.
  5. **`Categories`**: Danh mục phổ biến có mặt trong AppStream (`AudioVideo`, `Development`, `Education`, `Game`, `Graphics`, `Network`, `Office`, `Science`, `System`, `Utility`) — chọn một danh mục sẽ lọc danh sách `Home` theo danh mục đó (giữ nguyên sắp xếp theo lượt tải giảm dần và hỗ trợ tìm kiếm kết hợp).

### 3.2. `flatstore-core` — Tác vụ Vòng đời & Hai luồng Worker tách biệt

#### Tách luồng để không nghẽn duyệt app (`worker.rs`)
* **Call kiến trúc:** `WorkerHandle` quản lý **2 luồng nền song song** gửi sự kiện về cùng một `mpsc::Receiver<WorkerEvent>`:
  1. **`flatstore-worker` (luồng truy vấn nhanh):** Xử lý `LoadCatalog`, `LoadPermissions`, `CheckUpdates`, `CheckUnused`, `SaveOverrides`. Nhờ tách riêng, ngay cả khi `flatpak install` đang tải vài trăm MB ở nền, người dùng vẫn đóng cửa sổ hàng đợi (`i`), duyệt app khác và mở `Detail` xem quyền tức thì không bị trễ.
  2. **`flatstore-ops` (luồng thực thi hàng đợi tuần tự):** Nhận các `QueuedOp { task_id: u64, op: LifecycleOp }` qua kênh riêng và thực thi tuần tự từng tác vụ một (tránh xung đột khóa OSTree/repo của Flatpak).

#### Mô hình & Sự kiện mới (`model.rs`, `worker.rs`)
* `PendingUpdate`: `id: String`, `name: String`, `version: String`, `origin: String`, `scope: InstallScope`.
* `UnusedRef`: `ref_id: String`, `name: String`, `scope: InstallScope`.
* `LifecycleOp`:
  * `Install { app_id: String, remote: String, scope: InstallScope }`
  * `Uninstall { app_id: String, scope: InstallScope, delete_data: bool }`
  * `UpdateAll`
  * `CleanUnused`
* `WorkerCommand` bổ sung: `CheckUpdates`, `CheckUnused`, `EnqueueOp { task_id: u64, op: LifecycleOp }`, `SaveOverrides { app_id: String, scope: InstallScope, is_installed: bool, changes: Vec<OverrideChange> }`.
* `WorkerEvent` bổ sung:
  * `UpdatesLoaded(Result<Vec<PendingUpdate>, String>)`
  * `UnusedLoaded(Result<Vec<UnusedRef>, String>)`
  * `OpStarted { task_id: u64 }`
  * `OpProgress { task_id: u64, line: String, percent: Option<u8> }`
  * `OpFinished { task_id: u64, ok: bool, summary: String }`
  * `OverridesSaved { app_id: String, scope: InstallScope, result: Result<PermissionReport, String> }`
* Khi một `OpFinished { ok: true, .. }` hoàn tất, `WorkerHandle` tự động đẩy thêm `LoadCatalog` sang `flatstore-worker` để cập nhật trạng thái `[✓]` ngay lập tức.

#### Thực thi Flatpak CLI (`flatpak_cli.rs`)
* `list_updates()`: chạy `LC_ALL=C flatpak remote-ls --updates --columns=application,name,version,origin,installation`.
* `preview_unused()`: chạy `LC_ALL=C flatpak uninstall --unused` cho `--system` và `--user` với stdin `"n\n"` để liệt kê các ref không còn dùng (bỏ qua dòng pinned & `"Nothing unused to uninstall"`).
* `run_lifecycle_op(op, on_progress)`:
  * `Install`: `LC_ALL=C flatpak install -y --noninteractive <scope_flag> <remote> <app_id>`
  * `Uninstall`: `LC_ALL=C flatpak uninstall -y --noninteractive [--delete-data] <scope_flag> <app_id>`
  * `UpdateAll`: `LC_ALL=C flatpak update -y --noninteractive`
  * `CleanUnused`: `LC_ALL=C flatpak uninstall -y --noninteractive --unused`
  * Đọc stream `stdout` + `stderr` (hỗ trợ cả `\r` và `\n` để bắt thanh `%` tiến trình trực tiếp), trích `%` gần nhất (`parse_progress_percent`) gửi lên `OpProgress`.

### 3.3. Cửa sổ Cài đặt & Hàng đợi toàn cục (`i` / `I`)

* **Bật / Tắt từ mọi màn hình:** Nhấn `i` hoặc `I` (khi không gõ trong ô tìm kiếm) để mở hoặc đóng cửa sổ **Install & Task Queue** ở giữa màn hình. Tác vụ vẫn tiếp tục chạy ngầm khi đóng cửa sổ, và thanh trạng thái dưới cùng hiển thị tóm tắt gọn (vd. `Installing: Sober (45%) · Queue: 2 [i]`) khi đang có tác vụ chạy/chờ.
* **Kích hoạt từ `Detail` / `Updates` / `Clean Unused`:**
  * Ở `Detail`, nhấn `Enter` mở hộp thoại xác nhận gọn:
    * Chưa cài (`Install`): chọn scope (`System` / `User` giới hạn theo scope đã cấu hình trong `remotes` cho `entry.remote`; mặc định `entry.scope`), nhấn `Enter` → thêm vào hàng đợi, mở ngay cửa sổ **Install & Task Queue**.
    * Đã cài (`Uninstall`): bật/tắt `[ ] Delete app user data (--delete-data)` bằng `Space`/`Tab`, nhấn `Enter` → thêm vào hàng đợi, mở ngay cửa sổ **Install & Task Queue**.
    * Sau khi `Install` hoặc `Uninstall` hoàn tất, nếu đang ở `Detail` thì tự động đồng bộ `AppKey.scope = target_scope` (khi cài) và cập nhật lại trạng thái nút + quyền.
  * Ở `Updates` (`Update All (Enter)`) và `Clean Unused` (`Clean Unused (Enter)`): nhấn `Enter` xác nhận → đẩy vào cùng hàng đợi và mở cửa sổ **Install & Task Queue**.
* **Bố cục bên trong cửa sổ **Install & Task Queue**:**
  * Chia làm 2 khu vực xếp dọc từ trên xuống:
    1. **`Installing` (Đang thực thi):** Tối đa 1 tác vụ đang chạy (hoặc thông báo `(Idle)` nếu rỗng; nếu tác vụ vừa xong bị lỗi/hoàn tất gần nhất, hiển thị trạng thái kết quả rõ ràng hoặc cho nhấn `c` xóa lịch sử lỗi/xong).
    2. **`Queue` (Hàng đợi):** Danh sách các tác vụ đang chờ chạy tuần tự ngay sau khi tác vụ trên hoàn thành (cho phép cuộn `j`/`k` nếu hàng đợi dài).
  * **Thiết kế từng thẻ tác vụ (xếp dọc, mỗi thẻ phủ hết chiều ngang bên trong cửa sổ, chiều cao 5 dòng / nội dung 3 dòng):**
    * **Khi chạy trên Kitty và app có icon PNG cục bộ:**
      * Phần **bên trái** thẻ (8 cột): render icon `6×3` bằng `KittyRenderer` (hỗ trợ cả `Direct` lẫn `tmux` `U+10EEEE` — khi mở popup hàng đợi, đặt `should_render_icons = true` cho các icon nằm bên trong thẻ của popup và ẩn các icon nền phía sau để không bị chồng hình!).
      * Phần **bên phải** icon:
        * Dòng trên: **Tên app** + nhãn tác vụ/scope (vd. `Sober · Install (sys)`) + dòng trạng thái ngắn (`Downloading...` / `Queued`).
        * Dòng dưới: **Thanh tiến trình (Gauge/Bar)** kéo dài **đến hết mép phải của thẻ** (hiển thị `%` khi đang cài/gỡ, hoặc `Waiting in queue...` ở mục Queue).
    * **Khi KHÔNG phải Kitty hoặc tác vụ không có icon (vd. `Update All`, `Clean Unused`, hoặc app thiếu icon):**
      * Không dành cột trống cho icon; **tên app, trạng thái và thanh tiến trình tự động đẩy sát sang lề trái lấp hết khoảng trống** chiều ngang thẻ.

### 3.4. `flatstore-core` — Parser/Writer Overrides An Toàn (`overrides.rs`)

* Các công tắc 3 trạng thái (`Default` / `Allow` / `Deny`) theo nhóm:
  * **Network & IPC (`[Context] shared`):** `network`, `ipc`
  * **Display & Audio (`[Context] sockets`):** `wayland`, `fallback-x11`, `x11`, `pulseaudio`
  * **Hardware (`[Context] devices`):** `dri`, `all`
  * **Filesystems (`[Context] filesystems`):** `home`, `xdg-download`, `xdg-documents`, `xdg-pictures`, `xdg-videos`
* Xử lý đầy đủ hậu tố `:ro`/`:rw`/`:create`:
  * Nhận diện cả `token`, `token:ro`, `token:rw`, `token:create` là `Allow` (và `base_allowed = true` khi đọc từ `flatpak info --show-permissions`); giữ nguyên hậu tố cũ của các token không bị chạm tới; khi gạt sang `Default`/`Allow`/`Deny` thì xóa sạch mọi biến thể cũ của token đó trước khi ghi giá trị mới (không bao giờ sinh xung đột `home:ro;!home;`).
* Bảo toàn 100% section/key tùy chỉnh khác (`[Session Bus Policy]`, `[System Bus Policy]`, `[Environment]`, đường dẫn tùy ý từ Flatseal, comments). Ghi nguyên tử qua file tạm + `rename`; tự xóa file override nếu sau khi đặt về `Default` không còn thiết lập nào. Chặn path traversal trên `app_id`.
* Trên màn hình `Detail`, nhấn **`o`** mở bảng chỉnh **Permissions & Overrides**: `j`/`k` chọn dòng, `Space`/`Enter`/`l`/`h` đổi `Default ↔ Allow ↔ Deny` và lưu nguyên tử ngay lập tức, đồng thời làm mới khối `Permissions` trên trang `Detail`.

---

## 4. Tiêu chí hoàn thành Giai đoạn 2 (Exit Criteria)

1. `cargo test --workspace --offline` pass 100% cho:
   * `overrides.rs` (3 trạng thái, hậu tố `:ro`/`:rw`/`:create`, bảo toàn section/key Flatseal, xóa file khi trống, chặn path traversal).
   * `flatpak_cli.rs` (parse `remote-ls --updates`, `uninstall --unused` preview, `parse_progress_percent` từ `\r` & `\n`).
   * `search.rs` (lọc `category` giữ nguyên xếp hạng lượt tải).
   * `worker.rs` (2 luồng tách biệt: `EnqueueOp` chạy tuần tự phát `OpStarted`/`OpProgress`/`OpFinished` và không làm nghẽn `LoadPermissions`).
   * `TuiApp` & `ui.rs`: toggle toàn cục `m`/`M` (Sidebar) và `i`/`I` (cửa sổ `Installing` + `Queue` với thẻ ngang có icon Kitty bên trái / đẩy sát trái khi không có icon + thanh tiến trình hết chiều ngang thẻ), nút `Update All` / `Clean Unused`, xác nhận `Install` / `Uninstall` (`--delete-data`), và bảng `o` Overrides.
2. `cargo clippy --workspace --all-targets --offline -- -D warnings` sạch lỗi/cảnh báo.
3. Kiểm thử thực tế trong Kitty/tmux (`cargo run --release -p flatstore -- --tui`):
   * Nhấn `M` ở cả `Browse` và `Detail` mở/đóng Sidebar mượt; thử `Categories`, `Updates`, `Clean Unused`.
   * Cài/gỡ thử app nhẹ (`--user` nếu có remote user, hoặc test luồng queue + progress) và nhấn `I` mở/đóng cửa sổ `Installing`/`Queue` để kiểm tra thẻ icon + thanh tiến trình.
   * Nhấn `o` trên `Detail` chỉnh thử override (`xdg-download`), xác nhận file `~/.local/share/flatpak/overrides/<AppID>` chuẩn xác rồi trả lại `Default`.
