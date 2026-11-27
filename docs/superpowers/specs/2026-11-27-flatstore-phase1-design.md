# Flat Store (`flatstore`) — Thiết kế Giai đoạn 1 (Workspace, Lõi đọc/tìm kiếm & TUI cơ bản)

**Ngày:** 2026-11-27  
**App ID:** `io.github.whilnew.FlatStore`  
**Tác giả:** Phạm Minh Duy (`whilnew`)  
**Phạm vi tài liệu:** Giai đoạn 1 trong lộ trình 4 giai đoạn (Phương án A).

---

## 1. Mục tiêu & Lý do (Intent & Why)

**Flat Store** hướng tới việc thay thế các trình quản lý phần mềm nặng nề (GNOME Software, KDE Discover) trên Linux bằng một ứng dụng Rust siêu nhẹ, khởi động tức thì từ cache AppStream cục bộ, tích hợp quản lý phân quyền (overrides) và chạy thống nhất trên cả desktop (GUI) lẫn terminal/SSH (TUI) từ một file thực thi duy nhất.

Để đảm bảo mỗi phần đều hoàn chỉnh và kiểm chứng mượt mà trên dữ liệu thật trước khi mở rộng, dự án được chia làm 4 giai đoạn theo **Phương án A**:
1. **Giai đoạn 1 (Tài liệu này):** Khung Cargo Workspace 4 crate, lõi `flatstore-core` (đọc AppStream cache, truy vấn trạng thái đã cài/remote qua `flatpak`, tìm kiếm, background worker bất đồng bộ), và `flatstore-tui` ở chế độ duyệt/tìm kiếm/xem chi tiết (chỉ đọc).
2. **Giai đoạn 2:** Cài đặt, gỡ bỏ (kèm tùy chọn xóa user data), cập nhật, dọn `--unused` với tiến trình realtime, và đọc/ghi an toàn `~/.local/share/flatpak/overrides/<app_id>` trên Core + TUI.
3. **Giai đoạn 3:** Giao diện đồ họa `flatstore-gui` (`eframe`/`egui`) với reactive rendering, virtual scrolling, icon từ cache local, thanh tiến trình và công tắc phân quyền.
4. **Giai đoạn 4:** Đánh bóng phím tắt, edge-case (chưa có cache AppStream, nhiều remote/scope), `.desktop` entry và kiểm thử tích hợp.

---

## 2. Các phương án chia lộ trình đã cân nhắc

* **Phương án A (Đã chọn):** Xây dựng `flatstore-core` + `flatstore-tui` trước, hoàn thiện nghiệp vụ hệ thống/overrides trên TUI ở Giai đoạn 2, rồi mới dựng `flatstore-gui` ở Giai đoạn 3.
  * *Lý do:* `ratatui` nhẹ và tuyến tính, cho phép kiểm chứng tốc độ parser AppStream, tính ổn định của luồng worker và dữ liệu `flatpak` thật ngay ở Giai đoạn 1 mà không bị nhiễu bởi bài toán font, layout, texture icon và reactive loop của `egui`.
* **Phương án B (Loại):** Xây dựng `flatstore-core` + `flatstore-gui` trước, TUI sau.
  * *Đánh đổi:* Dễ chồng chéo lỗi giữa tầng lõi và tầng đồ họa ngay từ bước đầu, kéo dài thời gian đạt cột mốc kiểm thử được.

---

## 3. Mục tiêu, Phi mục tiêu & Chống mục tiêu (Giai đoạn 1)

### Mục tiêu (Goals)
1. Thiết lập cấu trúc Cargo Workspace 4 crate đúng kiến trúc mục tiêu:
   - `crates/flatstore-core`
   - `crates/flatstore-tui`
   - `crates/flatstore-gui` (stub cho Giai đoạn 1)
   - `crates/flatstore` (binary điều phối CLI + auto-detect môi trường)
2. Nạp danh mục ứng dụng từ cache AppStream cục bộ (hỗ trợ cả phạm vi `system` và `user`) trong vài chục mili-giây bằng parser streaming (`quick-xml`), đọc trực tiếp `appstream.xml` nếu có và fallback sang giải nén `appstream.xml.gz` khi cần.
3. Truy vấn danh sách remote và ứng dụng đã cài qua `LC_ALL=C flatpak ... --columns=...` trên luồng nền (background worker), giao tiếp với UI qua kênh không khóa (`std::sync::mpsc`).
4. Tìm kiếm theo thời gian thực (tên, mô tả ngắn, App ID) và lọc (Tất cả / Đã cài) trong `flatstore-core`.
5. Trải nghiệm TUI mượt mà trên `ratatui` + `crossterm`: danh sách có đánh dấu app đã cài, thanh tìm kiếm nhanh (`/` hoặc `Ctrl+F`), điều hướng `j`/`k`/`↑`/`↓`, màn hình chi tiết ứng dụng (`Enter`) hiển thị metadata, mô tả và quyền hiện tại (chỉ đọc).
6. Đảm bảo khôi phục trạng thái terminal sạch sẽ cả khi thoát bình thường lẫn khi panic.

### Phi mục tiêu (Non-Goals — để dành cho các giai đoạn sau)
* Không thực hiện cài đặt, gỡ bỏ, cập nhật hay `--unused` trong Giai đoạn 1.
* Không ghi hoặc chỉnh sửa file trong `~/.local/share/flatpak/overrides/` trong Giai đoạn 1.
* Không kéo thư viện đồ họa nặng (`eframe`/`egui`) vào build Giai đoạn 1; `flatstore-gui` chỉ là crate stub.
* Không tải icon hoặc screenshot qua mạng.

### Chống mục tiêu (Anti-Goals)
* Không bao giờ khóa luồng render/nhận phím của UI để đọc file 50MB hay chạy lệnh `flatpak`.
* Không đọc toàn bộ XML vào cây DOM trong RAM.
* Không làm thay đổi trạng thái hệ thống Flatpak của người dùng ở giai đoạn chỉ đọc này.

---

## 4. Ràng buộc kỹ thuật & Thực tế hệ thống

Qua kiểm tra thực tế trên môi trường đích (`rustc 1.99.1`, `flatpak 1.18.4`):
* Cache hệ thống nằm tại `/var/lib/flatpak/appstream/<remote>/<arch>/active/` (hiện có `flathub/x86_64/active/`) và có thể chứa cả `appstream.xml` (~50MB) lẫn `appstream.xml.gz` (~11MB).
* Cache cấp người dùng (nếu có) nằm tại `~/.local/share/flatpak/appstream/<remote>/<arch>/active/`.
* Trong `appstream.xml`:
  * Có nhiều loại `<component type="...">` (`desktop-application`, `console-application`, `desktop`, `addon`, `runtime`, `generic`, `localization`). Danh mục cửa hàng chỉ lấy nhóm ứng dụng (`desktop-application`, `desktop`, `console-application`), tránh trộn hàng trăm `runtime` và `addon`.
  * Các thẻ `<name>`, `<summary>`, `<description>` có thể xuất hiện nhiều lần với thuộc tính `xml:lang="..."` (ví dụ `xml:lang="pl"`). Parser **bắt buộc** giữ thẻ gốc không có `xml:lang` làm giá trị mặc định thay vì để các thẻ dịch phía sau ghi đè.
  * `<description>` chứa các thẻ HTML đơn giản (`<p>`, `<ul>`, `<li>`, `<em>`, `<code>`), cần chuẩn hóa thành các đoạn/dòng văn bản thuần sạch sẽ cho UI.
  * `<bundle type="flatpak" runtime="..." sdk="...">app/<id>/<arch>/<branch></bundle>` chứa thông tin ref/runtime.
  * `<releases><release version="..." timestamp="..."/></releases>` cung cấp phiên bản mới nhất trên kho.
* `LC_ALL=C flatpak info --show-permissions <app_id>` trả về định dạng INI theo các section `[Context]`, `[Session Bus Policy]`, `[System Bus Policy]`, `[Environment]`.

---

## 5. Thiết kế chi tiết (Các quyết định kiến trúc)

> **Lưu ý:** Các lựa chọn kỹ thuật cụ thể dưới đây là **đề xuất thiết kế của tác giả tài liệu (our calls)** dựa trên đặc tả và thực tế hệ thống để đội triển khai có thể thực hiện nhất quán.

### 5.1. Cấu trúc Cargo Workspace

```text
flatstore/
├── Cargo.toml                  # Workspace manifest, shared dependency versions & package metadata
└── crates/
    ├── flatstore-core/         # Lõi xử lý độc lập hoàn toàn với TUI/GUI
    ├── flatstore-tui/          # Giao diện terminal (ratatui + crossterm)
    ├── flatstore-gui/          # Stub cho Giai đoạn 3 (chưa kéo eframe)
    └── flatstore/              # Binary điều phối CLI (clap) & chọn chế độ
```

* **Call:** Chưa thêm `eframe`/`egui` vào dependencies ở Giai đoạn 1 để giữ thời gian biên dịch nhanh và không yêu cầu thư viện đồ họa hệ thống khi phát triển/test Core + TUI. `flatstore-gui` vẫn tồn tại trong workspace với hàm `pub fn run() -> Result<(), GuiError>` (hoặc `anyhow::Result<()>`), in thông báo rõ ràng rằng GUI sẽ có ở Giai đoạn 3 và gợi ý chạy `flatstore --tui`.

### 5.2. `flatstore-core` — Mô hình dữ liệu & API ranh giới

#### Mô hình chính (`model.rs`)
* `InstallScope`: `System`, `User`.
* `RemoteInfo`: `name: String`, `title: String`, `scope: InstallScope`.
* `InstalledApp`: `id: String`, `name: String`, `version: String`, `origin: String`, `scope: InstallScope`, `arch: String`, `branch: String`.
* `AppEntry`:
  * `id: String` (App ID, ví dụ `app.zen_browser.zen`)
  * `name: String`
  * `summary: String`
  * `description: String` (đã phẳng hóa từ `<p>`/`<ul>`/`<li>`)
  * `developer: Option<String>`
  * `license: Option<String>`
  * `homepage: Option<String>`
  * `latest_version: Option<String>`
  * `runtime: Option<String>`
  * `categories: Vec<String>`
  * `icon_name: Option<String>` (tên file icon cached để Giai đoạn 3 dùng)
  * `remote: String`
  * `scope: InstallScope`
  * `installed: Option<InstalledApp>`
* `PermissionReport`:
  * `sections: Vec<PermissionSection>` (tên section + danh sách cặp key/value hoặc dòng đã parse từ `flatpak info --show-permissions`)
  * `override_path: Option<PathBuf>`
  * `override_raw: Option<String>` (nội dung thô từ `~/.local/share/flatpak/overrides/<app_id>` nếu tồn tại)
* `FilterMode`: `All`, `Installed`.

#### Khám phá & Parse AppStream (`appstream.rs`)
* **Quét thư mục:**
  * System: `/var/lib/flatpak/appstream/<remote>/<arch>/active/` (hỗ trợ override đường dẫn qua tham số cấu hình để unit/integration test dễ dàng).
  * User: `$XDG_DATA_HOME/flatpak/appstream/<remote>/<arch>/active/` (mặc định `~/.local/share/flatpak/appstream/...`).
  * Xác định `<arch>` phù hợp kiến trúc máy hiện tại (`std::env::consts::ARCH`, ví dụ `x86_64`, `aarch64`).
* **Đọc file:** Ưu tiên mở trực tiếp `appstream.xml` bằng `BufReader` nếu tồn tại; nếu không có thì mở `appstream.xml.gz` qua `flate2::read::GzDecoder`.
* **Streaming XML (`quick-xml`):**
  * Chỉ giữ các `<component>` có `type` thuộc `desktop-application`, `desktop`, `console-application`.
  * Chỉ lấy nội dung của `<name>`, `<summary>`, `<description>` khi **không có** attribute `xml:lang` (hoặc giữ riêng bản fallback nếu một app hiếm hoi chỉ có `xml:lang="en"`).
  * Thu thập `<release>` đầu tiên (hoặc version có timestamp lớn nhất) làm `latest_version`.
  * Thu thập `<icon type="cached">` làm `icon_name`.
  * **Định danh & ghép dữ liệu `(id, remote, scope)` (đã chốt):**
    * Mỗi `AppEntry` được định danh duy nhất theo bộ ba `(id, remote, scope)`. Nếu cùng một `app_id` có mặt ở nhiều remote (ví dụ `flathub` và `flathub-beta`) hoặc nhiều scope (`System` và `User`), hệ thống giữ thành các mục riêng biệt để bảo toàn thông tin remote/scope cho Giai đoạn 2.
    * Nếu một file AppStream đơn lẻ chứa lặp cùng `id` trong cùng `(remote, scope)` thì khử trùng giữ bản xuất hiện sau/đầy đủ hơn.
    * Khi ghép `InstalledApp` từ `flatpak list` vào danh mục AppStream:
      1. Ưu tiên khớp chính xác `(id, origin, scope)` và gắn `installed = Some(...)`.
      2. Nếu không có cache AppStream ở đúng `scope` đó (ví dụ app cài `--user` từ `flathub` nhưng cache `flathub` chỉ có ở `system`), tìm bản AppStream khớp `(id, origin)` ở `scope` còn lại để nhân bản metadata (tên, mô tả, icon, version...) tạo thành `AppEntry` cho `(id, origin, installed.scope)` thay vì để mục thiếu mô tả.
      3. Nếu hoàn toàn không có trong AppStream cache (ví dụ app cài cục bộ/sideload), vẫn tạo `AppEntry` tối thiểu từ `InstalledApp` để tab `Installed` luôn đầy đủ.

#### Giao tiếp Flatpak CLI (`flatpak_cli.rs`)
* Chạy mọi lệnh con với `LC_ALL=C`:
  * Remotes: `flatpak remotes --columns=name,title,options`
  * Đã cài: `flatpak list --app --columns=application,name,version,origin,installation,arch,branch`
  * Chi tiết quyền (khi mở trang chi tiết của app đã cài): `flatpak info --show-permissions <app_id>` (kèm `--user` hoặc `--system` theo `scope`).
  * Đọc file override cục bộ (chỉ đọc): kiểm tra `~/.local/share/flatpak/overrides/<app_id>` (và `global` nếu muốn ghi chú, nhưng mặc định đọc file theo `<app_id>`).
* Nếu người dùng xem chi tiết một app **chưa cài**, phần quyền hiển thị trạng thái rõ ràng ("App chưa cài — chưa có thông tin runtime permissions từ hệ thống; hiển thị override cục bộ nếu có").

#### Tìm kiếm & Lọc (`search.rs`)
* **Call:** Hàm lọc thuần (`filter_apps(apps: &[AppEntry], query: &str, mode: FilterMode) -> Vec<usize>`) trả về danh sách chỉ số (indices) để UI không phải clone dữ liệu `AppEntry` mỗi lần gõ phím.
* Khớp không phân biệt hoa thường trên `name`, `id`, `summary`, hỗ trợ nhiều từ khóa tách bởi khoảng trắng (tất cả token phải khớp ở ít nhất một trong 3 trường).
* Sắp xếp nhẹ kết quả khi có query: khớp tiền tố `name` → khớp chuỗi con `name` → khớp `id` → khớp `summary`; khi query rỗng thì sắp xếp theo `name` (A→Z, không phân biệt hoa thường).

#### Background Worker (`worker.rs`)
* **Call:** Dùng `std::sync::mpsc` (không cần runtime async nặng như Tokio cho Giai đoạn 1).
* `WorkerHandle` spawn một thread nền `"flatstore-worker"`:
  * `WorkerCommand`: `LoadCatalog`, `LoadPermissions { app_id, scope }`, `Shutdown`.
  * `WorkerEvent`:
    * `LoadingStarted`
    * `CatalogLoaded { apps: Vec<AppEntry>, remotes: Vec<RemoteInfo>, warnings: Vec<String> }`
    * `PermissionsLoaded { app_id: String, scope: InstallScope, report: Result<PermissionReport, String> }`
    * `CatalogFailed(String)`
* Khi app khởi động, UI gửi ngay `LoadCatalog` và render khung giao diện + trạng thái đang tải ngay lập tức (0ms chặn màn hình).

### 5.3. `flatstore-tui` — Giao diện & Phím tắt

#### Bố cục màn hình
* **Màn hình Danh sách (`Browse`):**
  * **Thanh trên cùng (Search & Filter Bar):** Ô tìm kiếm hiển thị query hiện tại và con trỏ khi đang gõ; bên phải là tab bộ lọc `[All (<n>)]` / `[Installed (<m>)]`.
  * **Thân giữa (App List):** Danh sách cuộn ảo hóa của `ratatui` (`List`/`Table` với `ListState`), mỗi dòng gồm: trạng thái (`[✓]` nếu đã cài, `[ ]` nếu chưa), Tên ứng dụng, Summary rút gọn, và tag bên phải (`remote · scope` / `version`, ví dụ `flathub · sys` hoặc `flathub · user` để phân biệt rõ nếu cùng `app_id` xuất hiện ở nhiều remote/scope).
  * **Thanh dưới cùng (Status & Key Hints):** Trạng thái worker (`Loading...` / `Ready: 3,451 apps`) hoặc cảnh báo nếu có, cùng gợi ý phím tắt ngắn gọn.
* **Màn hình Chi tiết (`Detail`):**
  * Header: Tên app, `App ID`, badge `[Installed vX.Y]` hoặc `[Not installed]`, `Remote` + `Scope`.
  * Khối Metadata: Developer, License, Latest Version, Runtime, Homepage, Categories.
  * Khối Description: Văn bản mô tả tự động ngắt dòng (wrap) và cuộn dọc được.
  * Khối Permissions (Read-only trong Giai đoạn 1): Liệt kê các section quyền từ `flatpak info --show-permissions` (nếu đã cài) và trạng thái file override cục bộ (`~/.local/share/flatpak/overrides/<app_id>`).

#### Bảng phím tắt (`Keybindings`)
* **Điều hướng chung (khi không ở chế độ nhập tìm kiếm):**
  * `j` / `↓`: Xuống 1 dòng (ở màn hình Chi tiết: cuộn xuống).
  * `k` / `↑`: Lên 1 dòng (ở màn hình Chi tiết: cuộn lên).
  * `PgDn` / `PgUp`: Cuộn theo trang.
  * `g` / `G`: Nhảy lên đầu / xuống cuối danh sách.
  * `Tab`: Chuyển nhanh bộ lọc `All` ↔ `Installed`.
  * `Enter`: Mở màn hình Chi tiết của app đang chọn.
  * `r`: Tải lại danh mục & danh sách app đã cài.
  * `q`: Thoát ứng dụng (ở màn hình Danh sách), hoặc quay lại Danh sách (ở màn hình Chi tiết — **Call:** `Esc` luôn quay lại Danh sách ở màn hình Chi tiết; ở Danh sách khi không focus search thì `q` thoát để dùng terminal tiện hơn).
* **Tìm kiếm:**
  * `/` hoặc `Ctrl+F`: Vào chế độ nhập tìm kiếm.
  * Gõ ký tự / `Backspace`: Cập nhật query và lọc lại danh sách tức thì (reset selection về dòng đầu).
  * `Enter` khi đang ở ô tìm kiếm: Thoát focus tìm kiếm và giữ nguyên kết quả lọc để người dùng dùng `j`/`k` duyệt; nếu nhấn `Enter` lần nữa thì mở chi tiết app.
  * `Esc` khi đang ở ô tìm kiếm: Thoát focus tìm kiếm (nếu đang không focus search mà có query, nhấn `Esc` sẽ xóa query về rỗng).

#### Vòng lặp sự kiện & Khôi phục Terminal
* Sử dụng `crossterm::event::poll(Duration::from_millis(50))` để đọc phím và `rx.try_recv()` để rút toàn bộ `WorkerEvent` đang chờ trước mỗi lần vẽ lại. (Chỉ vẽ lại khi có input, sự kiện worker, hoặc thay đổi kích thước terminal).
* Tạo RAII terminal guard (`Drop`) + panic hook để luôn thoát alternate screen, tắt raw mode và hiện lại con trỏ dù chương trình gặp lỗi bất ngờ.

### 5.4. `flatstore` — Binary điều phối CLI
* Dùng `clap` (derive) hỗ trợ:
  * `--tui` (ép chạy TUI, xung đột với `--gui`)
  * `--gui` (ép chạy GUI, xung đột với `--tui`)
  * `--version` / `--help`
* Logic chọn chế độ khi không truyền cờ:
  * Nếu `WAYLAND_DISPLAY` hoặc `DISPLAY` tồn tại và không rỗng → chọn GUI (`flatstore_gui::run()`).
  * Ngược lại → chọn TUI (`flatstore_tui::run()`).

---

## 6. Tiêu chí hoàn thành Giai đoạn 1 (Exit Criteria)

Giai đoạn 1 chỉ được coi là hoàn chỉnh để chuyển sang Giai đoạn 2 khi đạt đủ các điều kiện sau:
1. `cargo check --workspace` và `cargo clippy --workspace` sạch lỗi/cảnh báo nghiêm trọng.
2. `cargo test --workspace` đạt 100% pass với các bộ test cho:
   * Parser streaming AppStream (`desktop-application` vs `runtime`/`addon`, ưu tiên thẻ không `xml:lang`, phẳng hóa `<description>`, fallback `.xml.gz`, trường hợp file rỗng/lỗi nhẹ).
   * Parser output `flatpak remotes`, `flatpak list`, và `flatpak info --show-permissions`.
   * Bộ lọc & xếp hạng tìm kiếm (`All` vs `Installed`, nhiều token, không phân biệt hoa thường).
   * Logic nhận diện chế độ `--tui` / `--gui` / biến môi trường.
3. Chạy thực tế `cargo run -p flatstore -- --tui` trên máy hiện tại:
   * Nạp toàn bộ kho Flathub (~3,400+ app) nhanh, không khựng giao diện.
   * Tìm kiếm tức thì, đánh dấu đúng các app đang cài trên máy (như Zen, VS Code, OBS Studio, v.v.).
   * Mở xem chi tiết và quyền hiện tại mượt mà, thoát ra terminal nguyên vẹn.

---

## 7. Phần để lại cho bước Lập kế hoạch & Triển khai (Left to the Builder)

* Chia nhỏ module nội bộ trong từng crate nếu cần (ví dụ tách `ui/browse.rs`, `ui/detail.rs`, `theme.rs` trong `flatstore-tui`).
* Chọn bảng màu tối giản (minimal flat palette) cụ thể cho `ratatui` sao cho dễ đọc trên cả nền terminal sáng và tối (ưu tiên màu ANSI chuẩn / độ tương phản rõ).
* Chọn chi tiết loại lỗi (`thiserror` cho `flatstore-core` hoặc `anyhow` ở tầng binary/UI) và kích thước buffer cho `BufReader`.
