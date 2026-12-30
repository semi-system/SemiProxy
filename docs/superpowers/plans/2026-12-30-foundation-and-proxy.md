# Chặng 0 và 1: Nền và Proxy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Một app native trên Windows và Linux: bấm Open browser, lướt web HTTPS, xem lại mọi request và response, kể cả sau khi mở lại project.

**Architecture:** Lõi Rust (`semi-http`, `semi-core`) giữ toàn bộ logic, chạy trên runtime `tokio` riêng và ghi vào SQLite. `semi-bridge` nối lõi với Qt bằng `cxx`. App Qt Widgets chỉ hiển thị: nó được đánh thức, tự lấy sự kiện, rồi hỏi lõi các dòng đang nhìn thấy.

**Tech Stack:** Rust 1.101.0 (edition 2024), tokio 1.55, openssl 0.10.83 (vendored), tokio-openssl 0.6, rusqlite 0.44 (bundled), cxx 1.0.206, C++20, Qt Widgets, Scintilla 5.7.0, Corrosion v0.6.1, CMake + Ninja, GitHub Actions.

**Spec:** [2026-12-30-semiproxy-design.md](../specs/2026-12-30-semiproxy-design.md)

## Global Constraints

- Chạy native trên Windows 10 21H2 trở lên và Linux glibc 2.35 trở lên, x86-64. Mọi task phải xanh trên cả `ubuntu-22.04` và `windows-2022`.
- CI dùng Qt 6.12.1. Code chỉ dùng API có từ Qt 6.10 trở xuống.
- Windows chỉ build Release bằng MSVC. Debug và AddressSanitizer làm trên Linux.
- C++ không chứa logic. Mọi tính năng phải test được bằng Rust mà không cần giao diện.
- Luồng giao diện không chờ mạng hay ổ đĩa. Sự kiện gộp tối đa 30 lần mỗi giây.
- Header lưu và chuyển tiếp đúng từng byte: hoa thường, thứ tự, khoảng trắng, header trùng.
- Body lưu sau khi bỏ khung chunked, chưa giải nén, tối đa 100 MB mỗi body (chỉnh được). Phần bị cắt phải ghi rõ trên giao diện.
- Proxy chỉ thương lượng HTTP/1.1 ở chặng này.
- Listener mặc định `127.0.0.1:8080`.
- Không telemetry. App không tự gọi ra ngoài. Test chỉ nói chuyện với server cục bộ.
- Không dùng thư viện GPL. Qt liên kết động.
- Chữ trong app là tiếng Anh. Tên, logo, icon riêng, không lấy của Burp.
- `unsafe` chỉ có trong `semi-bridge`; các crate khác đặt `unsafe_code = "deny"`.
- Comment bằng tiếng Anh, nói vì sao chứ không nói cái gì.

## Review Focus

Những tình huống bản thiết kế không nói thẳng nhưng người dùng dễ gặp nhất. Mỗi dòng có test ở task ghi trong ngoặc.

1. Cổng 8080 đã bị app khác chiếm (rất hay gặp khi Burp đang mở): app vẫn mở, báo rõ cổng nào bận và cho đổi cổng, không thoát. (Task 10)
2. Response không bao giờ kết thúc như SSE hoặc long-poll: browser nhận từng phần ngay, dòng history hiện là đang chạy. (Task 7)
3. Browser đóng tab giữa chừng: dòng vẫn còn, giữ phần body đã nhận và ghi là bị ngắt. (Task 7)
4. Body nén bị hỏng, hoặc vài KB nở thành vài GB: Pretty dừng ở giới hạn, hiện phần đọc được và nói lý do, không treo. (Task 4)
5. Project nằm trong thư mục có dấu tiếng Việt, hoặc đang mở ở một cửa sổ khác: trường hợp đầu chạy bình thường, trường hợp sau báo rõ là file đang được dùng. (Task 6)

## File Structure

```
Cargo.toml, rust-toolchain.toml, CMakeLists.txt, CMakePresets.json
.github/workflows/build.yml            CI hai hệ điều hành
.github/actions/prepare/action.yml     bộ biên dịch và gói hệ thống
crates/semi-http/src/head.rs           parse phần đầu, giữ nguyên bytes
crates/semi-http/src/body.rs           độ dài body, bỏ khung chunked
crates/semi-http/src/decode.rs         giải nén để xem
crates/semi-core/src/ca.rs             CA và chứng chỉ theo host
crates/semi-core/src/tls.rs            cấu hình TLS hai phía
crates/semi-core/src/store.rs          file project
crates/semi-core/src/filter.rs         lọc và sắp xếp history
crates/semi-core/src/proxy/mod.rs      Proxy, ProxyConfig, listener
crates/semi-core/src/proxy/http.rs     một lượt request/response
crates/semi-core/src/proxy/tunnel.rs   CONNECT, nhận diện TLS, đi thẳng
crates/semi-core/src/browser.rs        tìm và mở browser
crates/semi-core/src/engine.rs         ghép tất cả, sự kiện, runtime
crates/semi-testserver/src/lib.rs      server cục bộ cho test
crates/semi-bridge/src/lib.rs          cxx::bridge, không có logic
app/main.cpp                           tham số dòng lệnh, khởi động
app/core/CoreClient.{h,cpp}            bọc bridge thành signal và kiểu Qt
app/core/UiWaker.{h,cpp}               đánh thức luồng giao diện
app/theme/Tokens.{h,cpp}               màu, khoảng cách, cỡ chữ
app/theme/SemiStyle.{h,cpp}            QStyle tự vẽ
app/shell/MainWindow.{h,cpp}           menu, tab hai tầng, thanh trạng thái
app/editor/MessageEditor.{h,cpp}       Pretty và Raw, trên Scintilla
app/editor/HexView.{h,cpp}             xem hex
app/editor/MessagePane.{h,cpp}         tiêu đề, nút Pretty/Raw/Hex
app/history/HistoryModel.{h,cpp}       model lấy dòng theo trang
app/history/HistoryPage.{h,cpp}        lọc, bảng, hai khung message
app/settings/SettingsDialog.{h,cpp}    listener, CA, browser, giới hạn body
app/tests/tst_*.cpp                    Qt Test
third_party/scintilla-qt/QTextCodec    lớp thay thế nhỏ, xem Task 3
tools/setup-wsl.sh, tools/check.sh, tools/package.py
```

---

### Task 1: Khung dự án và CI

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `CMakeLists.txt`, `CMakePresets.json`, `crates/semi-bridge/{Cargo.toml,src/lib.rs}`, `app/main.cpp`, `app/tests/tst_smoke.cpp`, `.github/workflows/build.yml`, `.github/actions/prepare/action.yml`, `tools/{setup-wsl.sh,check.sh,package.py}`, `README.md`

**Interfaces:**
- Produces: hàm bridge `semi::core_version() -> String`; chương trình `semiproxy` với tham số `--data <dir>`, `--screenshot <png>` (chụp cửa sổ rồi thoát với mã 0) và `--scale <số>`; preset CMake `dev`, `asan`, `release`, thư mục build `$HOME/build/semiproxy/cmake/<preset>`.

Khuôn mẫu là repo `semi-system/semlz`: chép cách làm của `build.yml`, `prepare/action.yml`, `CMakeLists.txt`, `tools/package_native.py`, `tools/package_linux.py`, bỏ mọi phần về FFmpeg, voice, OCR, OpenH264 và QML.

- [ ] **Step 1: Viết test `app/tests/tst_smoke.cpp`**

```cpp
void versionComesFromRust() { QCOMPARE(QString::fromStdString(std::string(semi::core_version())), QStringLiteral("0.1.0")); }
```

- [ ] **Step 2: Viết workspace, bridge và CMake.** `core_version` trả `env!("CARGO_PKG_VERSION")`. Trên Windows liên kết thêm `bcrypt crypt32 ws2_32`. `main.cpp` mở một `QMainWindow` trống tên "SemiProxy".

- [ ] **Step 3: Chạy cục bộ trong WSL**

Run: `bash tools/setup-wsl.sh && cmake --preset dev && cmake --build --preset dev && ctest --preset dev`
Expected: `100% tests passed`

- [ ] **Step 4: Viết CI.** Hai job song song, mỗi job chạy matrix linux và windows, `concurrency` huỷ lượt cũ, chỉ lưu cache từ `main`:
  - `tests`: `cargo test --workspace --locked --no-fail-fast`; riêng Linux thêm `cargo fmt --check` và `cargo clippy --workspace --all-targets --locked -- -D warnings`.
  - `build`: tải Qt 6.12.1 bằng cùng commit `aqtinstall` như semlz (`--archives qtbase icu` cho Linux, `qtbase qttools` cho Windows), build Release, chạy `ctest`, chạy `tools/package.py`, rồi mở bản đóng gói với `PATH` chỉ có thư mục hệ thống và `--screenshot`. Đính kèm `SemiProxy-windows-x64.zip`, `SemiProxy-linux-x64.tar.gz` và ảnh chụp, giữ 14 ngày.

- [ ] **Step 5: `tools/check.sh`** chạy fmt, clippy, cargo test, build `dev` và ctest. Các phần độc lập chạy song song, in kết quả từng phần.

- [ ] **Step 6: Commit, đẩy nhánh, mở PR và chờ CI**

Run: `gh pr checks --watch`
Expected: bốn job xanh. Tải artifact `windows` về máy Windows và mở được `semiproxy.exe`.

---

### Task 2: Theme và cửa sổ chính

**Files:**
- Create: `app/theme/Tokens.{h,cpp}`, `app/theme/SemiStyle.{h,cpp}`, `app/shell/MainWindow.{h,cpp}`, `app/fonts/` (JetBrains Mono và Inter, kèm giấy phép OFL)
- Test: `app/tests/tst_theme.cpp`

**Interfaces:**
- Produces:
```cpp
enum class Theme { Graphite, Paper };
struct Tokens { QColor bg, panel, raise, line, ink, dim, accent, onAccent, sel, s2, s3, s4, s5, key, str, num;
                int rowHeight, controlHeight, radius, gap; QFont ui, mono; };
const Tokens &tokens();              // của theme đang dùng
void applyTheme(QApplication &, Theme);   // đặt style và palette, rồi phát themeNotifier()->changed()
class ThemeNotifier : public QObject;     // signal changed(); editor và delegate nghe để tô lại
ThemeNotifier *themeNotifier();
class SemiStyle : public QProxyStyle;     // trên nền Fusion
class MainWindow : public QMainWindow { public: enum Tab { Target, Proxy, Intruder, Repeater, Decoder, Comparer };
    enum ProxyTab { Intercept, HttpHistory, WebSocketsHistory, MatchAndReplace };
    void setProxyPage(ProxyTab, QWidget *); void showTab(Tab); };
```

- [ ] **Step 1: Viết test**

```cpp
void graphiteMatchesTheMockup() { applyTheme(*qApp, Theme::Graphite);
    QCOMPARE(tokens().bg, QColor("#1b1d21")); QCOMPARE(tokens().accent, QColor("#9aa8ff")); }
void textIsReadable_data();  // mọi cặp (ink|dim|s2|s3|s4|s5) trên (bg|panel|sel), cả hai theme
void textIsReadable()        { QVERIFY(contrast(fore, back) >= 4.5); }
void tabsFollowBurpOrder()   { QCOMPARE(window.tabTexts(), QStringList({"Target","Proxy","Intruder","Repeater","Decoder","Comparer"})); }
void shortcutsSwitchTabs();  // Ctrl+Shift+T/P/I/R chọn đúng tab
```

- [ ] **Step 2: Chạy, thấy lỗi biên dịch vì chưa có `Tokens`.**

- [ ] **Step 3: Viết `Tokens`.** Giá trị màu chép từ `[data-theme=graphite]` và `[data-theme=paper]` trong `docs/design/ui-directions.html`. Cặp nào không đạt 4.5 thì chỉnh độ sáng của màu chữ, không chỉnh nền. Font giao diện: Segoe UI trên Windows, Inter trên Linux. Font đơn cách: JetBrains Mono trên cả hai. `rowHeight` 24, `controlHeight` 28, `radius` 5, `gap` 8.

- [ ] **Step 4: Viết `SemiStyle`** cho: tab gạch chân màu `accent`, nút thường và nút chính (`setProperty("primary", true)`), ô nhập, công tắc (`setProperty("switch", true)` trên `QCheckBox`), header bảng, thanh chia 1 px có vùng kéo 7 px, thanh cuộn mảnh, menu, tooltip, viền focus 2 px màu `accent`.

- [ ] **Step 5: Viết `MainWindow`.** Menu `Project`, `Intruder`, `Repeater`, `View`, `Help`; tab hai tầng như sơ đồ ở mục 6 của spec, `Settings` ở góc phải. `View > Theme` đổi theme ngay và nhớ bằng `QSettings`. Tab chưa làm hiện dòng "Not available yet".

- [ ] **Step 6: Kiểm tra bằng mắt.** Chụp cả hai theme ở `--scale 1.0` và `--scale 1.5`, đặt cạnh mẫu giao diện. Không có chữ bị cắt, viền mờ hay widget kiểu Fusion mặc định. CI đính kèm bốn ảnh này.

- [ ] **Step 7: Chạy `ctest --preset dev`, thấy PASS. Commit.**

---

### Task 3: Editor giữ nguyên bytes

**Files:**
- Create: `app/editor/{MessageEditor,HexView,MessagePane}.{h,cpp}`, `third_party/scintilla-qt/QTextCodec`
- Modify: `CMakeLists.txt`
- Test: `app/tests/tst_editor.cpp`

**Interfaces:**
- Produces:
```cpp
class MessageEditor : public ScintillaEditBase { void setBytes(const QByteArray &); QByteArray bytes() const;
    void setReadOnly(bool); void setHighlight(bool); bool find(const QByteArray &, bool forward); };
class HexView : public QAbstractScrollArea { void setBytes(const QByteArray &); };
struct MessageView { QByteArray head, body, pretty; QString note; };   // note: lý do bị cắt hoặc không giải nén được
class MessagePane : public QWidget { explicit MessagePane(const QString &title); void setMessage(const MessageView &); void clear(); };
```

- [ ] **Step 1: Viết test**

```cpp
void keepsEveryByte_data();  // "a\r\nb\nc\rd", "\0\x01\xff\xfe", "\xc3\x28" (UTF-8 hỏng), 256 giá trị byte, chuỗi rỗng
void keepsEveryByte()        { editor.setBytes(in); QCOMPARE(editor.bytes(), in); }
void typingVietnamese()      { sendInputMethodCommit(editor, "tiếng Việt"); QCOMPARE(editor.bytes(), QByteArray("tiếng Việt")); }
void readOnlyRefusesInput();
void tenMegabytesOpenFast()  { /* JSON một dòng 10 MB */ QVERIFY(elapsedUntilFirstPaint < 1000); }
void paneShowsWhyItIsCut()   { pane.setMessage({head, body, {}, "Body cut at 100 MB"}); QVERIFY(pane.noteText().contains("cut")); }
```

- [ ] **Step 2: Chạy, thấy lỗi vì chưa có `MessageEditor`.**

- [ ] **Step 3: Đưa Scintilla vào CMake** bằng `FetchContent`, URL `https://www.scintilla.org/scintilla570.tgz`, SHA256 `cc9a20bb7ce9fdd8f4ef32a7ba69fa252fcab47f80a149acaa4f5dd597ea1d01`. Biên dịch danh sách file trong `qt/ScintillaEditBase/ScintillaEditBase.pro` thành thư viện tĩnh với `SCINTILLA_QT=1`. Scintilla cần `QTextCodec` của module Qt5Compat; thay bằng `third_party/scintilla-qt/QTextCodec`, một header nhỏ có `codecForName`, `fromUnicode`, `toUnicode` viết trên `QStringConverter`, để không phải kèm cả module.

- [ ] **Step 4: Viết `MessageEditor`.** `SC_CP_UTF8`, ghi và đọc bằng độ dài tường minh, tắt tự đổi ký tự xuống dòng, `SCI_SETLAYOUTTHREADS` 4, tự xuống dòng khi hiển thị. Tô màu bằng `SCN_STYLENEEDED`: dòng đầu, tên header, và JSON trong body. Dòng dài hơn 1 MB thì bỏ tô màu.

- [ ] **Step 5: Viết `HexView`** (16 byte mỗi dòng, offset, cột ASCII, chỉ vẽ dòng nhìn thấy) **và `MessagePane`** (nút Pretty, Raw, Hex; `Ctrl+S` mở ô tìm). Pretty thụt lề JSON; nội dung khác giữ nguyên.

- [ ] **Step 6: Chạy `ctest --preset dev`, thấy PASS.** Nếu `tenMegabytesOpenFast` không đạt, tắt tự xuống dòng khi có dòng dài hơn 1 MB rồi đo lại.

- [ ] **Step 7: Commit. Kết thúc chặng 0: CI xanh trên hai hệ điều hành.**

---

### Task 4: `semi-http`

**Files:**
- Create: `crates/semi-http/src/{lib,head,body,decode}.rs`, `crates/semi-http/tests/{head,body,decode}.rs`, `fuzz/fuzz_targets/{head,body}.rs`

**Interfaces:**
- Produces:
```rust
pub const MAX_HEAD: usize = 1 << 20;
pub fn parse_head(buf: &[u8]) -> Result<Option<Head>, HeadError>;      // None: chưa đủ dữ liệu
pub enum HeadError { TooLarge, BadStartLine }
impl Head {
    pub fn raw(&self) -> &[u8];                                        // gồm cả dòng trống cuối
    pub fn request(&self) -> Option<(&[u8], &[u8], &[u8])>;            // method, target, version
    pub fn status(&self) -> Option<u16>;
    pub fn header(&self, name: &str) -> Option<&[u8]>;                 // cái đầu tiên, đã bỏ khoảng trắng hai đầu
    pub fn headers<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]>;
    pub fn without_header(&self, name: &str) -> Head;                  // các byte còn lại giữ nguyên
    pub fn with_target(&self, target: &[u8]) -> Head;
}
pub enum Framing { Empty, Length(u64), Chunked, UntilClose }
pub enum BodyError { ConflictingLength, BadLength, BadChunk, UnexpectedEnd }
pub fn request_framing(head: &Head) -> Result<Framing, BodyError>;
pub fn response_framing(head: &Head, method: &[u8]) -> Result<Framing, BodyError>;
pub struct BodyReader;                                                 // new(Framing)
impl BodyReader {
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<Progress, BodyError>;
    pub fn end(&mut self) -> Result<(), BodyError>;                    // đầu kia đã đóng kết nối
}
pub struct Progress { pub consumed: usize, pub done: bool }
pub struct Decoded { pub bytes: Vec<u8>, pub problem: Option<Problem> }
pub enum Problem { Corrupt, TooLarge, UnknownEncoding(String) }
pub fn decode_body(content_encoding: Option<&[u8]>, body: &[u8], limit: usize) -> Decoded;
```

- [ ] **Step 1: Viết test cho phần đầu**

```rust
#[test] fn keeps_bytes_as_received() {
    let raw = b"GET /a HTTP/1.1\r\nhOsT:  x \r\nX-A: 1\r\nx-a: 2\r\nbroken line\r\n\r\n";
    let head = parse_head(raw).unwrap().unwrap();
    assert_eq!(head.raw(), raw);
    assert_eq!(head.header("host"), Some(&b"x"[..]));
    assert_eq!(head.headers("X-A").collect::<Vec<_>>(), [b"1", b"2"]);
}
#[test] fn accepts_bare_line_feeds();        // "GET / HTTP/1.1\nHost: x\n\n"
#[test] fn incomplete_is_none();
#[test] fn refuses_more_than_a_mebibyte();   // HeadError::TooLarge
#[test] fn removing_a_header_leaves_the_rest(); // Proxy-Connection biến mất, thứ tự và khoảng trắng còn nguyên
```

- [ ] **Step 2: Viết test cho body**

```rust
#[test] fn chunked_wins_over_length();
#[test] fn different_lengths_are_refused();          // ConflictingLength; hai giá trị giống nhau thì nhận
#[test] fn head_204_and_304_have_no_body();
#[test] fn chunked_survives_any_split();             // cắt cùng một thông điệp ở mọi vị trí, kết quả như nhau
#[test] fn chunk_extensions_and_trailers_are_skipped();
#[test] fn bytes_after_the_body_are_not_consumed();
#[test] fn closing_early_is_an_error();              // Length(10), nhận 4 byte, end() -> UnexpectedEnd
```

- [ ] **Step 3: Viết test giải nén** cho gzip, deflate (có và không có vỏ zlib), br, zstd, nhiều lớp `gzip, br`, và:

```rust
#[test] fn a_bomb_stops_at_the_limit() {   // 1 GiB số 0 nén gzip, giới hạn 1 MiB
    let d = decode_body(Some(b"gzip"), &bomb(), 1 << 20);
    assert_eq!((d.bytes.len(), d.problem), (1 << 20, Some(Problem::TooLarge)));
}
#[test] fn corrupt_input_keeps_what_was_read();      // cắt đôi file gzip: bytes không rỗng, Problem::Corrupt
```

- [ ] **Step 4: Chạy `cargo test -p semi-http`, thấy FAIL. Viết code. Chạy lại, thấy PASS.** Dùng `flate2`, `brotli`, `ruzstd`.

- [ ] **Step 5: Thêm fuzz** cho `parse_head` và `BodyReader`. Điều phải luôn đúng: không panic; `raw()` là đoạn đầu của dữ liệu vào; cắt dữ liệu ở đâu cũng cho cùng kết quả. CI Linux chạy mỗi đích 30 giây bằng Rust nightly, trong một job riêng chạy song song.

- [ ] **Step 6: Commit.**

---

### Task 5: CA và TLS

**Files:**
- Create: `crates/semi-core/src/{lib,ca,tls}.rs`, `crates/semi-core/tests/tls.rs`, `crates/semi-testserver/src/lib.rs`

**Interfaces:**
- Produces:
```rust
impl CertAuthority {
    pub fn load_or_create(dir: &Path) -> Result<CertAuthority>;   // dir/ca.pem
    pub fn spki_hash(&self) -> String;                            // base64 của SHA-256, cho tham số browser
    pub fn certificate_pem(&self) -> Vec<u8>;  pub fn certificate_der(&self) -> Vec<u8>;
    pub fn acceptor(&self, host: &str) -> Result<SslAcceptor>;    // có cache, tối đa 1000 host
}
pub struct TlsInfo { pub version: String, pub verify_error: Option<String> }
pub async fn connect_tls(stream: TcpStream, host: &str) -> Result<(SslStream<TcpStream>, TlsInfo), TlsError>;
// semi-testserver
impl TestServer {
    pub async fn plain(script: Script) -> TestServer;  pub async fn tls(script: Script, options: TlsOptions) -> TestServer;
    pub fn addr(&self) -> SocketAddr;  pub fn received(&self) -> Vec<Vec<u8>>;   // đúng bytes nhận được, theo kết nối
}
pub enum Script { Reply(Vec<u8>), Chunks(Vec<(Duration, Vec<u8>)>), CloseAfter(Vec<u8>), Echo }
```

- [ ] **Step 1: Viết test**

```rust
#[test] fn the_same_authority_comes_back();            // hai lần load_or_create, spki_hash bằng nhau
#[cfg(unix)] #[test] fn only_the_owner_reads_the_key(); // quyền file 0600
#[tokio::test] async fn leaf_is_valid_for_the_host_data(); // "example.test", "127.0.0.1", "::1", "xn--bcher-kva.test"
#[tokio::test] async fn chain_contains_the_authority();   // browser so mã SPKI với CA trong chuỗi
#[tokio::test] async fn speaks_to_tls_1_0_servers();      // TlsInfo.version == "TLSv1"
#[tokio::test] async fn an_expired_certificate_is_reported_not_refused(); // verify_error có giá trị
```

- [ ] **Step 2: Chạy `cargo test -p semi-core --test tls`, thấy FAIL.**

- [ ] **Step 3: Viết `ca.rs`.** Khoá P-256. CA tên "SemiProxy CA", hạn 10 năm. Chứng chỉ theo host bắt đầu từ hôm trước, hạn 397 ngày, SAN là DNS hoặc IP. Ghi file tạm rồi đổi tên.

- [ ] **Step 4: Viết `tls.rs`.** Phía server đích: từ TLS 1.0, security level 0, SNI trừ khi host là IP, ALPN `http/1.1`, vẫn kết nối khi chứng chỉ sai nhưng ghi lý do. Hạn kết nối 15 giây.

- [ ] **Step 5: Chạy lại, thấy PASS. Commit.** Nếu `speaks_to_tls_1_0_servers` không đạt với OpenSSL đi kèm, dừng và báo lại, vì đây là lý do chọn OpenSSL.

---

### Task 6: File project

**Files:**
- Create: `crates/semi-core/src/store.rs`, `crates/semi-core/tests/store.rs`

**Interfaces:**
- Produces:
```rust
pub enum Side { Request, Response }
pub enum State { Running, Done, Aborted, Failed }
pub struct Start { pub host: String, pub port: u16, pub tls: bool, pub method: String, pub target: String, pub head: Vec<u8>, pub started_ms: i64 }
pub struct Finish { pub state: State, pub error: Option<String>, pub ip: String, pub tls_version: String, pub verify_error: Option<String>, pub duration_ms: u32 }
pub struct Row { pub id: u64, pub host: String, pub port: u16, pub tls: bool, pub method: String, pub target: String, pub edited: bool,
    pub status: Option<u16>, pub length: u64, pub mime: String, pub title: String, pub notes: String, pub color: u8,
    pub tls_version: String, pub ip: String, pub started_ms: i64, pub duration_ms: Option<u32>, pub state: State, pub error: Option<String> }
pub struct Message { pub head: Vec<u8>, pub body: Vec<u8>, pub cut: bool }
impl Store {
    pub fn create_temp(dir: &Path) -> Result<Store, StoreError>;  pub fn open(path: &Path) -> Result<Store, StoreError>;
    pub fn leftovers(dir: &Path) -> Vec<PathBuf>;                 // project tạm còn sót sau sự cố
    pub fn save_as(&self, path: &Path) -> Result<(), StoreError>; // sau đó ghi tiếp vào file mới
    pub async fn begin(&self, start: Start) -> u64;
    pub async fn response_head(&self, id: u64, head: Vec<u8>);
    pub async fn body(&self, id: u64, side: Side, part: Vec<u8>);
    pub async fn finish(&self, id: u64, finish: Finish);
    pub fn rows(&self, ids: &[u64]) -> Result<Vec<Row>, StoreError>;
    pub fn message(&self, id: u64, side: Side) -> Result<Message, StoreError>;
    pub fn annotate(&self, id: u64, notes: &str, color: u8) -> Result<(), StoreError>;
    pub fn setting(&self, key: &str) -> Option<String>;  pub fn set_setting(&self, key: &str, value: &str);
    pub fn set_body_limit(&self, bytes: u64);  pub fn problem(&self) -> Option<String>;
    pub async fn flush(&self);
}
pub enum StoreError { InUse, NotAProject, NewerVersion(u32), Io(String) }
```

- [ ] **Step 1: Viết test**

```rust
#[tokio::test] async fn comes_back_after_reopening();       // bytes của head và body, notes, color
#[tokio::test] async fn a_body_is_cut_at_the_limit();       // giới hạn 1000, ghi 1500: 1000 byte, cut == true, length == 1500
#[tokio::test] async fn a_path_with_vietnamese_letters();   // "Dự án thử/bản 1.semi"
#[tokio::test] async fn a_second_opening_says_in_use();     // StoreError::InUse
#[tokio::test] async fn save_as_keeps_what_is_still_running(); // begin, save_as, finish: file mới có đủ
#[tokio::test] async fn a_failing_disk_does_not_block();    // làm hỏng kết nối ghi: begin/body/finish vẫn trả về, problem() có giá trị
#[test] fn a_text_file_is_not_a_project();                  // NotAProject, file không bị đổi
#[test] fn a_newer_file_is_left_alone();                    // NewerVersion
```

- [ ] **Step 2: Chạy `cargo test -p semi-core --test store`, thấy FAIL.**

- [ ] **Step 3: Viết code.** Một luồng ghi riêng, nhận qua kênh giới hạn theo tổng 64 MB để proxy chậm lại thay vì ngốn RAM; mỗi transaction gom tối đa 50 ms hoặc 1000 việc. Body lưu thành từng mảnh theo thứ tự. `application_id` và `user_version` của SQLite để nhận diện file và phiên bản. File khoá cạnh project để phát hiện `InUse`. `mime` lấy từ `Content-Type`, `title` lấy từ `<title>` trong 64 KB đầu đã giải nén.

- [ ] **Step 4: Chạy lại, thấy PASS trên cả hai hệ điều hành. Commit.**

---

### Task 7: Proxy cho HTTP thường

**Files:**
- Create: `crates/semi-core/src/proxy/{mod,http}.rs`, `crates/semi-core/tests/proxy_plain.rs`

**Interfaces:**
- Consumes: `semi_http::*` (Task 4), `Store` (Task 6).
- Produces:
```rust
pub struct ProxyConfig { pub listen: Vec<SocketAddr>, pub passthrough: Vec<String> }
impl Proxy {
    pub async fn start(config: ProxyConfig, store: Arc<Store>, ca: Arc<CertAuthority>, changed: Arc<dyn Fn(u64) + Send + Sync>) -> (Proxy, Vec<ListenResult>);
    pub async fn stop(self);
}
pub struct ListenResult { pub wanted: SocketAddr, pub bound: Result<SocketAddr, String> }
```

- [ ] **Step 1: Viết test**

```rust
#[tokio::test] async fn origin_gets_the_same_bytes();      // gửi "GET http://host/a?b HTTP/1.1" với header lạ và trùng;
                                                           // origin nhận "GET /a?b HTTP/1.1", các dòng còn lại y nguyên, trừ Proxy-Connection
#[tokio::test] async fn client_gets_the_same_bytes();      // gồm cả khung chunked và trailer
#[tokio::test] async fn keeps_the_connection_for_the_next_request(); // 3 request, 2 host, một kết nối từ client
#[tokio::test] async fn expect_100_continue_works();
#[tokio::test] async fn an_endless_response_arrives_piece_by_piece(); // mảnh 1 tới client dưới 200 ms, dòng ở trạng thái Running
#[tokio::test] async fn a_client_that_leaves_keeps_the_row();  // State::Aborted, body có phần đã nhận
#[tokio::test] async fn an_unreachable_host_is_a_row_and_a_502();   // State::Failed, error nói rõ
#[tokio::test] async fn a_broken_chunk_is_passed_on_and_recorded(); // client nhận đúng bytes origin gửi
#[tokio::test] async fn a_request_with_two_lengths_gets_400();
```

- [ ] **Step 2: Chạy `cargo test -p semi-core --test proxy_plain`, thấy FAIL.**

- [ ] **Step 3: Viết code.** Chuyển tiếp bytes gốc, đồng thời đưa cùng bytes qua `BodyReader` để lưu. Thứ duy nhất bị đổi khi chuyển tiếp là target dạng tuyệt đối và header `Proxy-Connection`. Dùng lại kết nối tới origin trong cùng một kết nối client. Hạn: kết nối 15 giây, chờ phần đầu của request 60 giây, không đặt hạn cho body. Trang lỗi 502 là HTML ngắn, đã escape, nói host và lý do.

- [ ] **Step 4: Chạy lại, thấy PASS. Commit.**

---

### Task 8: HTTPS, WebSocket và giao thức lạ

**Files:**
- Create: `crates/semi-core/src/proxy/tunnel.rs`, `crates/semi-core/tests/proxy_tls.rs`
- Modify: `crates/semi-core/src/proxy/{mod,http}.rs`

**Interfaces:**
- Consumes: `CertAuthority::acceptor`, `connect_tls` (Task 5), `Proxy` (Task 7).
- Produces: `Proxy` xử lý `CONNECT`; `ProxyConfig::passthrough` nhận `host` hoặc `*.host`.

- [ ] **Step 1: Viết test**

```rust
#[tokio::test] async fn https_is_recorded();               // Row.tls, tls_version, head và body đúng
#[tokio::test] async fn ipv6_and_punycode_hosts_work();
#[tokio::test] async fn plain_http_inside_connect_is_recorded();
#[tokio::test] async fn an_unknown_protocol_passes_through();     // server nói trước, bytes tới client dưới 1 giây
#[tokio::test] async fn a_client_that_refuses_the_certificate_is_a_row(); // error có "did not accept the certificate"
#[tokio::test] async fn a_failed_handshake_with_the_origin_is_a_row_and_a_502();
#[tokio::test] async fn passthrough_hosts_are_not_opened();       // client thấy chứng chỉ thật của origin
#[tokio::test] async fn a_websocket_passes_after_101();           // echo hai chiều, dòng có status 101
```

- [ ] **Step 2: Chạy `cargo test -p semi-core --test proxy_tls`, thấy FAIL.**

- [ ] **Step 3: Viết code.** Sau khi trả `200` cho `CONNECT`, nhìn trước byte đầu trong tối đa 500 ms: `0x16` là TLS; chữ cái in hoa là HTTP thường; còn lại hoặc hết giờ thì nối thẳng hai đầu. Nhìn trước không được lấy mất byte. Khi origin trả `101` thì nối thẳng hai đầu và đánh dấu dòng là Done khi đóng.

- [ ] **Step 4: Chạy lại, thấy PASS. Commit.**

---

### Task 9: Lọc và sắp xếp

**Files:**
- Create: `crates/semi-core/src/filter.rs`, `crates/semi-core/tests/filter.rs`, `crates/semi-core/examples/fill.rs`

**Interfaces:**
- Consumes: `Store`, `Row` (Task 6), `decode_body` (Task 4).
- Produces:
```rust
pub struct Filter { pub text: String, pub regex: bool, pub bodies: bool, pub statuses: u8, pub mimes: u8 } // bit; 0 là tất cả
pub enum Column { Id, Host, Method, Url, Edited, Status, Length, Mime, Title, Notes, Tls, Ip, Time }
pub struct Sort { pub column: Column, pub descending: bool }
pub struct Cancel;                                   // Clone; cancel(), is_cancelled()
impl Store {
    pub fn query(&self, filter: &Filter, sort: &Sort, cancel: &Cancel) -> Result<Vec<u64>, FilterError>;
    pub fn matches(&self, id: u64, filter: &Filter) -> Result<bool, FilterError>;
}
pub enum FilterError { BadRegex(String), Cancelled, Store(StoreError) }
```
- `cargo run --release --example fill -- <file> <số dòng>` tạo project mẫu với dữ liệu giả.

- [ ] **Step 1: Viết test**

```rust
#[test] fn words_are_all_required();        // "orders 403" khớp dòng có cả hai, không phân biệt hoa thường
#[test] fn finds_text_in_a_compressed_body();
#[test] fn a_bad_regex_says_where();        // BadRegex, thông báo có vị trí
#[test] fn sorting_is_stable_by_id();
#[test] fn cancelling_stops_a_long_search(); // trả Cancelled dưới 100 ms
#[test] fn a_hundred_thousand_rows_filter_quickly(); // text không gồm body, bản release: dưới 300 ms
```

- [ ] **Step 2: Chạy, thấy FAIL. Viết code. Chạy `cargo test --release -p semi-core --test filter`, thấy PASS.** Dùng crate `regex`. Đọc trên kết nối SQLite riêng để không chặn luồng ghi.

- [ ] **Step 3: Commit.**

---

### Task 10: Engine và bridge

**Files:**
- Create: `crates/semi-core/src/engine.rs`, `crates/semi-core/tests/engine.rs`, `app/core/{UiWaker,CoreClient}.{h,cpp}`, `app/tests/tst_core.cpp`
- Modify: `crates/semi-bridge/src/lib.rs`

**Interfaces:**
- Consumes: mọi thứ ở Task 5 đến 9.
- Produces:
```rust
pub enum Event { ViewChanged { count: u64 }, RowChanged(u64), Listening(Vec<ListenResult>), StoreProblem(String),
                 FilterFailed(String), MessageReady { request: u64, side: Side, view: MessageView }, Failed { request: u64, text: String } }
pub struct MessageView { pub head: Vec<u8>, pub body: Vec<u8>, pub pretty: Vec<u8>, pub note: String }
impl Engine {
    pub fn start(data_dir: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Engine>;
    pub fn poll(&self) -> Vec<Event>;
    pub fn listen(&self, addresses: Vec<SocketAddr>);
    pub fn set_view(&self, filter: Filter, sort: Sort);
    pub fn page(&self, from: u64, count: u32) -> Vec<Row>;            // từ danh sách id của view hiện tại
    pub fn load_message(&self, id: u64, side: Side) -> u64;           // trả mã yêu cầu
    pub fn annotate(&self, id: u64, notes: &str, color: u8);
    pub fn open_project(&self, path: &Path) -> u64;  pub fn save_as(&self, path: &Path) -> u64;  pub fn new_project(&self) -> u64;
    pub fn leftovers(&self) -> Vec<PathBuf>;
    pub fn set_passthrough(&self, hosts: Vec<String>);  pub fn set_body_limit(&self, bytes: u64);
    pub fn export_certificate(&self, path: &Path) -> Result<()>;      // .der hoặc .pem theo đuôi file, không bao giờ kèm khoá
    pub fn stop(self);                                                // đợi ghi xong, tối đa 5 giây
}
```
- C++ `CoreClient : QObject` có cùng tên hàm theo camelCase và signal `viewChanged(qint64)`, `rowChanged(quint64)`, `listening(QList<ListenRow>)`, `storeProblem(QString)`, `filterFailed(QString)`, `messageReady(quint64, bool isResponse, MessageView)`, `failed(quint64, QString)`.

- [ ] **Step 1: Viết test Rust**

```rust
#[test] fn a_busy_port_is_reported_and_can_be_changed();   // chiếm cổng, listen: bound là Err có số cổng; listen cổng khác: Ok
#[test] fn new_rows_join_the_current_view();               // có filter: dòng khớp vào view, dòng không khớp thì không
#[test] fn many_changes_wake_at_most_thirty_times_a_second(); // 5.000 dòng trong 1 giây, số lần wake <= 31
#[test] fn the_last_change_is_never_lost();
#[test] fn a_newer_filter_replaces_a_running_one();
#[test] fn stopping_saves_everything();
```

- [ ] **Step 2: Chạy, thấy FAIL. Viết `engine.rs`. Chạy lại, thấy PASS.** View là danh sách id trong bộ nhớ. Sắp theo Id thì thêm dòng mới vào cuối; sắp theo cột khác thì truy vấn lại, tối đa mỗi giây một lần. Giới hạn giải nén cho `pretty` là 64 MB. `note` ghi khi body bị cắt, bị ngắt hoặc không giải nén được.

- [ ] **Step 3: Viết bridge và `CoreClient`.** Mọi hàm bridge qua một `guard()` dùng `catch_unwind` và trả `Result`. `UiWaker` theo mẫu của semlz: tách khỏi receiver trước khi receiver bị huỷ.

- [ ] **Step 4: Viết `tst_core.cpp`:** mở `CoreClient` với thư mục tạm, gửi một request qua proxy bằng `QTcpSocket` tới một `QTcpServer`, thấy `viewChanged(1)` và `page(0, 1)` đúng host. Huỷ `CoreClient` khi còn request đang chạy: không crash dưới preset `asan`.

- [ ] **Step 5: Chạy `ctest --preset dev` và `ctest --preset asan`, thấy PASS. Commit.**

---

### Task 11: Browser tích hợp

**Files:**
- Create: `crates/semi-core/src/browser.rs`, `crates/semi-core/tests/browser.rs`

**Interfaces:**
- Produces:
```rust
pub struct Browser { pub name: String, pub path: PathBuf }
pub fn find_browsers() -> Vec<Browser>;                       // thứ tự: Chrome, Edge, Chromium, Brave
pub fn arguments(proxy: SocketAddr, profile: &Path, spki: &str) -> Vec<OsString>;
impl Engine { pub fn open_browser(&self, path: Option<&Path>) -> Result<(), BrowserError>; }   // CoreClient::openBrowser
pub enum BrowserError { NoneFound, NotListening, Start(String) }
```

- [ ] **Step 1: Viết test tham số**

```rust
#[test] fn arguments_are_exact() {
    assert_eq!(arguments("127.0.0.1:8080".parse().unwrap(), Path::new("/p"), "HASH="), [
        "--user-data-dir=/p", "--proxy-server=http://127.0.0.1:8080", "--proxy-bypass-list=<-loopback>",
        "--ignore-certificate-errors-spki-list=HASH=", "--disable-quic", "--no-first-run",
        "--no-default-browser-check", "--disable-background-networking", "--disable-component-update", "--disable-sync"]);
}
```

- [ ] **Step 2: Viết test trọn luồng `a_real_browser_goes_through_the_proxy`.** Mở browser tìm thấy với thêm `--headless=new --dump-dom`, vào `https://localhost:<port>` của `TestServer::tls`. Kiểm tra: DOM có nội dung của trang, history có dòng `https` status 200. Trên CI, không tìm thấy browser là lỗi; ở máy khác thì bỏ qua và in ra.

- [ ] **Step 3: Chạy, thấy FAIL. Viết code. Chạy lại, thấy PASS trên cả hai hệ điều hành.** Windows tìm trong registry `App Paths` rồi các thư mục cài đặt thường gặp; Linux tìm trong `PATH`. Profile nằm ở `<data>/browser`, quyền chỉ chủ sở hữu. Bấm lần nữa khi browser còn mở thì mở thêm cửa sổ.

- [ ] **Step 4: Thử có giao diện trên Windows.** Dùng `semiproxy.exe` từ CI, mở Edge, vào một trang HTTPS cục bộ. Nếu có thanh cảnh báo về tham số, thêm `--test-type` vào danh sách và vào test ở Step 1.

- [ ] **Step 5: Commit.**

---

### Task 12: Trang HTTP history

**Files:**
- Create: `app/history/{HistoryModel,HistoryPage}.{h,cpp}`, `app/tests/tst_history.cpp`
- Modify: `app/shell/MainWindow.cpp`

**Interfaces:**
- Consumes: `CoreClient` (Task 10), `MessagePane` (Task 3), `MainWindow::setProxyPage` (Task 2).
- Produces: `HistoryModel : QAbstractTableModel`, `HistoryPage : QWidget`.

- [ ] **Step 1: Viết test**

```cpp
void columnsFollowTheSpec();     // "#","Host","Method","URL","Params","Edited","Status","Length","MIME","Title","Notes","TLS","IP","Time"
void selectionSurvivesNewRows(); // chọn dòng 5, thêm 100 dòng: vẫn là dòng 5, vị trí cuộn không nhảy
void lateMessagesAreIgnored();   // chọn A rồi B ngay: chỉ hiện B
void badRegexIsShownInTheBar();  // bảng giữ nguyên kết quả cũ
void scrollingHundredThousandRows(); // project từ example fill; mỗi bước cuộn 1 trang, p95 < 50 ms
void copyAsCurlQuotesSafely();   // header có dấu ' và $() vẫn đúng khi chạy bằng sh
void layoutIsRemembered();       // vị trí thanh chia và kiểu xếp hai khung còn nguyên sau khi mở lại
```

- [ ] **Step 2: Chạy, thấy FAIL. Viết `HistoryModel`.** Cache 32 trang, mỗi trang 200 dòng; bấm header thì gọi `setView`, không sắp xếp ở C++. "Params" là có `?` trong target hoặc có body trong request.

- [ ] **Step 3: Viết `HistoryPage`** theo sơ đồ mục 6 của spec. Ô lọc chờ 200 ms sau phím cuối rồi mới lọc; nút Regex, Search bodies, nhóm Status và MIME; "x of y"; nút Open browser. `View > Message layout` xếp hai khung cạnh nhau (mặc định), trên dưới, hoặc thành tab. Màu status theo token. Dòng `Running` hiện `…`, dòng `Failed` hiện lỗi trong khung Response. Menu chuột phải: Copy URL, Copy as curl, Highlight (8 màu), Add note. Mục gửi sang Repeater, Intruder, Comparer, Decoder và Add to scope để mờ cho tới chặng sau. Trang trống có dòng "Requests appear here. Open the browser to start." và nút Open browser.

- [ ] **Step 4: Chạy lại, thấy PASS. Chụp ảnh với 200 dòng mẫu ở cả hai theme, so với mẫu giao diện. Commit.**

---

### Task 13: Project, cài đặt và cảnh báo

**Files:**
- Create: `app/settings/SettingsDialog.{h,cpp}`, `app/tests/tst_project.cpp`
- Modify: `app/shell/MainWindow.{h,cpp}`, `app/main.cpp`

**Interfaces:**
- Consumes: `CoreClient` (Task 10), gồm `leftovers`, `setPassthrough`, `setBodyLimit`, `exportCertificate`, `openProject`, `saveAs`, `newProject`.

- [ ] **Step 1: Viết test**

```cpp
void projectComesBack();            // ghi, Save as, đóng, mở: cùng số dòng, cùng nội dung
void closingATemporaryProjectAsks();// Save / Discard / Cancel; Cancel giữ cửa sổ
void leftoverIsOfferedOnce();
void busyPortShowsABanner();        // "Port 8080 is already in use" và nút "Change port"
void storeProblemStaysVisible();    // thanh cảnh báo không tự tắt
void listeningOnAllAddressesAsks(); // 0.0.0.0 cần xác nhận
void exportWritesTheAuthority();    // file .der và .pem đọc lại được, không chứa khoá riêng
```

- [ ] **Step 2: Chạy, thấy FAIL. Viết code.** Menu Project: New, Open, Open recent, Save as, Exit. Save as nhắc một lần: "This file contains cookies and tokens from the sites you visited." Settings có: Listeners, Certificate (Export), Browser (đường dẫn), Storage (giới hạn body, mặc định 100 MB), TLS pass through. Thanh trạng thái hiện địa chỉ đang nghe và tên project. Listener và giới hạn body nhớ theo người dùng, không theo project.

- [ ] **Step 3: Chạy lại, thấy PASS. Commit.**

---

### Task 14: Kiểm tra trọn chặng

**Files:**
- Create: `crates/semi-core/tests/performance.rs`, `docs/testing.md`
- Modify: `.github/workflows/build.yml`, `README.md`

- [ ] **Step 1: Viết đo hiệu năng** (chạy bản release, dưới một phút): độ trễ proxy thêm vào mỗi request trên kết nối HTTPS đã mở, trung vị dưới 5 ms so với đi thẳng, 2.000 request; và 200 kết nối đồng thời không mất dòng nào.

- [ ] **Step 2: Thêm vào CI** bước mở bản đóng gói trên cả hai hệ điều hành với `--data` tạm và project 1.000 dòng mẫu, chụp ảnh trang history, đính kèm ảnh.

- [ ] **Step 3: Thử tay bản từ CI trên Windows và trong WSLg**, ghi kết quả vào `docs/testing.md`: mở browser, đăng nhập một trang thử, xem video, tải file 200 MB, trang dùng WebSocket, đóng app giữa lúc tải, mở lại project.

- [ ] **Step 4: Viết README:** app là gì, tải bản build ở đâu, build trong WSL thế nào, CA nằm ở đâu và cách gỡ nếu đã tự cài.

- [ ] **Step 5: `bash tools/check.sh` và CI xanh. Commit, gộp vào `main`, gắn tag `v0.1.0`.**
