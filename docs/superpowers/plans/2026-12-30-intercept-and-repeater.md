# Chặng 2: Intercept, Repeater và scope Implementation Plan

**Goal:** Giữ request hoặc response lại để sửa rồi cho đi, và gửi lại một request đúng từng byte như đã gõ.

**Architecture:** Proxy hỏi một `Interceptor` dùng chung trước khi chuyển tiếp; message bị giữ nằm trong hàng đợi của lõi cho tới khi giao diện trả lời. `sender` là đường gửi request thô riêng, không đi qua parser của proxy, dùng cho Repeater và sau này cho Intruder. Scope, tab Repeater và lịch sử gửi nằm trong file project, có nâng cấp phiên bản file.

**Tech Stack:** Như chặng 1, thêm `base64`, `sha1`/`sha2`/`md-5` cho phần đổi mã.

**Spec:** [2026-12-30-semiproxy-design.md](../specs/2026-12-30-semiproxy-design.md), mục 4, 5 và 6

## Global Constraints

- Mọi ràng buộc của [plan chặng 1](2026-12-30-foundation-and-proxy.md) vẫn giữ nguyên.
- Repeater gửi đúng bytes trong editor, kể cả request sai chuẩn. Chỉ có hai ngoại lệ, đều là công tắc nhìn thấy được: tự cập nhật `Content-Length` (mặc định bật), đổi `Connection` thành `close` (mặc định tắt).
- Message bị sửa thì lưu cả bản gốc và bản đã sửa.
- Khi sửa response bị nén: giải nén, bỏ `Content-Encoding`, tính lại độ dài. Message không bị sửa thì đi tiếp đúng từng byte.
- File project cũ mở được bằng bản mới và được nâng cấp; bản cũ từ chối file mới mà không làm hỏng.
- Khi phân vân, làm như Burp: tên nút, phím tắt, thứ tự menu.

## Review Focus

1. Trình duyệt bỏ cuộc trong lúc message đang bị giữ: message biến khỏi hàng đợi, không gửi tới server. (Task 3)
2. Tắt app hoặc đổi project khi còn message đang giữ: không treo, dòng history ghi là bị ngắt. (Task 3)
3. Body quá lớn hoặc không bao giờ kết thúc khi Intercept đang bật: cho đi thẳng và ghi chú, không treo trang. (Task 3)
4. Server trả lời thứ không phải HTTP cho một request cố ý sai: Repeater vẫn hiện nguyên bytes nhận được. (Task 4)
5. Người dùng gõ request với `\n` thay vì `\r\n`, hoặc quên dòng trống cuối: gửi đúng như đã gõ, và nói rõ vì sao server chưa trả lời. (Task 4)

## Tasks

### Task 1: File project phiên bản 2

`store.rs`: bảng `migrations` theo `user_version`. Phiên bản 2 thêm cột `request_edited_head`, `response_edited_head`, `body.side` nhận 2 và 3 cho bản đã sửa, bảng `repeater_tab` và `repeater_entry`.

```rust
pub enum Version { Original, Edited }
impl Store { pub async fn edited(&self, id: u64, side: Side, head: Vec<u8>, body: Vec<u8>);
             pub fn message_of(&self, id: u64, side: Side, version: Version) -> Result<Option<Message>, StoreError>; }
```

- [ ] Test: `an_older_file_is_upgraded` (file mẫu phiên bản 1 đặt trong `tests/data/v1.semi`), `a_damaged_upgrade_leaves_the_file_as_it_was`, `both_versions_are_kept`, `edited` đặt cờ `Row.edited`.
- [ ] Viết code, chạy lại, commit.

### Task 2: Scope

`scope.rs`: `Scope { rules: Vec<ScopeRule> }`, `ScopeRule { enabled, include, text, regex }`, `Scope::contains(url: &str) -> bool`, `Scope::parse/serialize` (JSON, khoá `scope` của project). Luật chữ là tiền tố URL; thiếu scheme thì khớp cả hai; `*.host` là mọi host bên dưới. Không có luật include nào thì mọi thứ không bị exclude đều trong scope. `Filter::in_scope`.

- [ ] Test: tiền tố không khớp nhầm `example.com.evil`; hoa thường của host; cổng mặc định; exclude thắng include; regex sai được báo; scope quay lại sau khi mở project; filter theo scope.
- [ ] Viết code, commit.

### Task 3: Interceptor

`proxy/intercept.rs`:

```rust
pub struct InterceptConfig { pub enabled: bool, pub responses: bool, pub in_scope_only: bool, pub skip_static: bool }   // false, false, false, true
pub struct Held { pub id: u64, pub exchange: u64, pub side: Side, pub url: String, pub method: String, pub status: Option<u16>, pub length: u64, pub since_ms: i64 }
pub enum Verdict { Forward { edited: Option<Vec<u8>>, hold_response: bool }, Drop }
impl Interceptor { pub fn configure(&self, InterceptConfig); pub fn held(&self) -> Vec<Held>; pub fn content(&self, id: u64) -> Option<Vec<u8>>;
                   pub fn answer(&self, id: u64, Verdict) -> bool; pub fn forward_all(&self); }
```

Giữ tối đa 32 MB mỗi message; lớn hơn hoặc quá 10 giây chưa nhận đủ body thì cho đi thẳng. Tắt Intercept thì thả hết hàng đợi.

- [ ] Test: sửa được request và server nhận đúng bytes; không sửa thì bytes y nguyên, kể cả chunked; sửa body thì độ dài đúng; Drop trả trang và không chạm server; client bỏ đi thì hàng đợi trống; tắt thì thả hết; ảnh và CSS không bị giữ; response nén sửa được; body quá lớn đi thẳng; dừng proxy khi đang giữ; hai kết nối giữ độc lập.
- [ ] Viết code, commit.

### Task 4: Gửi thô

`sender.rs`:

```rust
pub struct Target { pub host: String, pub port: u16, pub tls: bool, pub sni: Option<String> }
pub struct SendOptions { pub update_length: bool, pub close_connection: bool, pub redirects: Redirects, pub timeout: Duration, pub body_limit: u64 }
pub enum Redirects { Never, SameHost, InScope, Always }
pub struct Sent { pub request: Vec<u8>, pub target: Target, pub head: Vec<u8>, pub body: Vec<u8>, pub cut: bool, pub ip: String, pub tls: Option<TlsInfo>,
                  pub first_byte: Option<Duration>, pub total: Duration, pub problem: Option<String>, pub redirects: u32 }
pub async fn send(target: &Target, raw: &[u8], options: &SendOptions, scope: &Scope) -> Result<Sent, String>;
```

- [ ] Test: bytes tới server y nguyên, kể cả `\n`, header trùng, method lạ, `\0`; `Content-Length` được sửa hoặc không; trả lời không phải HTTP được giữ nguyên; SNI khác host; redirect 302 đổi sang GET, 307 giữ body, vòng lặp dừng ở 10, `SameHost` không đi ra ngoài; hết giờ nói rõ; đóng sớm vẫn giữ phần đã nhận.
- [ ] Viết code, commit.

### Task 5: Repeater trong lõi

`repeater.rs`: tab và lịch sử trong file project; engine: `repeater_open(from: Option<(u64, Version)>) -> u64`, `repeater_tabs`, `repeater_save`, `repeater_send`, `repeater_cancel`, `repeater_entry(tab, index)`, `repeater_close`; sự kiện `RepeaterDone { tab, index }`. `codec.rs`: `encode/decode` cho URL, HTML, Base64, hex.

- [ ] Test: tab và lịch sử còn nguyên sau khi mở lại project; huỷ được; hai tab gửi cùng lúc; đóng tab xoá lịch sử của nó.
- [ ] Viết code, bridge và `CoreClient`, commit.

### Task 6: Trang Intercept

`app/intercept/InterceptPage`: thanh nút Forward, Drop, "Intercept is on/off", Forward all, Open browser; hàng đợi; editor sửa được. `Ctrl+F` forward, `Ctrl+T` bật tắt ở mọi nơi. Tab hiện số message đang giữ. History: `Edited` và nút Original/Edited trong khung message.

- [ ] Test giao diện cho từng nút, phím tắt, trạng thái trống; ảnh chụp hai theme.

### Task 7: Trang Repeater

`app/repeater/RepeaterPage`, `RepeaterTab`, `TargetDialog`. Send (`Ctrl+Space`), Cancel, `<`, `>`, đích ở góc phải, trạng thái "bytes | ms". Menu Repeater: Update Content-Length, Follow redirections. `Ctrl+R` ở history và Intercept gửi sang đây. Đổi mã vùng chọn: `Ctrl+U`, `Ctrl+Shift+U`, `Ctrl+B`, `Ctrl+Shift+B`.

- [ ] Test giao diện: gửi và nhận với server cục bộ, lùi/tiến, đổi tên, đóng, mở lại project; ảnh chụp.

### Task 8: Trang Scope và lọc theo scope

`app/target/ScopePage` trong tab Target; "In scope only" ở history; "Add to scope", "Exclude from scope" trong menu chuột phải.

- [ ] Test giao diện; chạy mọi test trên Linux, ASan và Windows; cập nhật README và `docs/testing.md`; commit.
