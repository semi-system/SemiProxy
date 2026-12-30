# SemiProxy: bản thiết kế

Ngày: 2026-12-30. Trạng thái: đã duyệt, cập nhật theo quyết định về nền tảng, repo và CI.

Ký hiệu: **[Bạn]** là điều người dùng đã quyết định. **[Đề xuất]** là lựa chọn của người viết, sửa được. Mục không ghi gì là hệ quả kỹ thuật của hai loại trên.

## 1. Mục đích

SemiProxy là app desktop để chặn, xem, sửa và gửi lại HTTP/HTTPS khi test bảo mật web, thay cho Burp Suite trong công việc hằng ngày.

Lý do tự làm **[Bạn]**: ZAP có đủ tính năng nhưng giao diện xấu, Caido thì giới hạn ở bản trả phí. Vì vậy có hai tiêu chí đứng trên mọi thứ khác:

1. **Giao diện đẹp và quen tay** với người đã dùng Burp.
2. **Không giới hạn nhân tạo**: số project, tốc độ Intruder, lưu dữ liệu đều mở hết.

### Trong phạm vi

- **[Bạn]** Proxy, Intercept, Repeater, Intruder, browser tích hợp.
- **[Đề xuất]** "Các chức năng cơ bản" gồm: HTTP history có lọc và tìm kiếm, Target (site map, scope), Match & Replace, Decoder, Comparer, WebSocket history, lưu và mở project.

### Ngoài phạm vi bản đầu [Đề xuất]

Scanner tự động, Collaborator, extension, Sequencer, làm việc nhóm, đồng bộ cloud, HTTP/3, proxy cho app di động ngoài việc trỏ proxy thủ công.

### Coi là thất bại nếu

- Trông như app Qt mặc định, hoặc phải học lại thao tác Burp đã quen.
- Request gửi đi khác với những gì đang hiện trong editor mà không báo.
- Giao diện đứng khi history lớn hoặc khi Intruder đang chạy.

## 2. Các hướng đã cân nhắc

| Hướng | Được | Mất |
|---|---|---|
| Go + Wails | Phát triển nhanh, một file `.exe` | Giao diện chạy trong WebView |
| Rust + Tauri | Lõi nhanh, ít RAM | Giao diện chạy trong WebView, làm lâu hơn Go |
| mitmproxy + giao diện mới | Có bản dùng được sớm nhất | Intruder chậm, đóng gói kèm Python |
| **Qt6 C++ + lõi Rust (đã chọn)** | App native, bảng lớn mượt, ít RAM | Hai ngôn ngữ, phải tự vẽ theme, phát hành cả thư mục DLL |

**[Bạn]** chọn Qt6 C++ và Rust, dùng **Qt Widgets + theme tự vẽ** thay vì QML.

**Về asm:** người dùng có nêu asm cho phần lõi. **[Đề xuất]** Không tự viết asm ở bản đầu, vì OpenSSL và `memchr` đã có asm/SIMD cho hai phần nặng nhất là mã hoá và tìm chuỗi. Chỉ thêm khi profiler chỉ ra một hàm cụ thể, và luôn giữ bản Rust tương đương để đối chiếu kết quả.

## 3. Kiến trúc

```
app/  Qt6 C++                         crates/  Rust
┌──────────────────────────┐   cxx   ┌─────────────────────────────────┐
│ MainWindow, các tab      │ ──────► │ semi-bridge  lớp vỏ mỏng        │
│ model của bảng           │ ◄────── │ semi-core    proxy, tls, store, │
│ editor (Scintilla), hex  │ sự kiện │              intercept, ...     │
│ theme (QStyle)           │         │ semi-http    parser HTTP/1.1    │
└──────────────────────────┘         └─────────────────────────────────┘
```

- **Rust giữ toàn bộ logic và dữ liệu.** C++ chỉ hiển thị và nhận thao tác. Mọi tính năng phải chạy được trong test Rust mà không cần giao diện.
- **Một tiến trình, lõi liên kết tĩnh** bằng Corrosion và `cxx`, giống dự án `semlz` cùng org. Trên Windows chỉ build bản Release, vì bản Debug của Qt dùng runtime C++ khác với Rust. Debug làm trên Linux.

### Giao tiếp C++ và Rust

- Kiểu dữ liệu và hàm khai báo một lần trong `cxx::bridge`, trình biên dịch kiểm tra ở cả hai phía.
- Lệnh nào có thể lâu thì trả về mã yêu cầu ngay, kết quả đến bằng sự kiện. Luồng giao diện không bao giờ chờ mạng hay ổ đĩa.
- Rust chỉ đánh thức giao diện từ luồng của nó. Giao diện tự lấy sự kiện về trên luồng của mình.
- Mọi hàm của bridge bọc `catch_unwind`. Panic trở thành lỗi báo lên giao diện, không làm sập app.
- Sự kiện "history có thêm dòng" được gộp, tối đa 30 lần mỗi giây.

### Thư viện

| Việc | Chọn | Lý do |
|---|---|---|
| Mạng bất đồng bộ | `tokio` | Chuẩn thực tế của Rust |
| TLS và chứng chỉ | OpenSSL 4.x đi kèm crate `openssl` | Kết nối được server cũ (TLS 1.0/1.1, cipher yếu), điều mà `rustls` không làm |
| HTTP/1.1 | Tự viết parser | Thư viện có sẵn chuẩn hoá header, làm mất bytes gốc |
| HTTP/2 | crate `h2` | Đủ cho request hợp lệ |
| Lưu trữ | SQLite qua `rusqlite` | Một file cho mỗi project |
| Editor | Scintilla bản gốc, lớp Qt đi kèm | Lưu theo bytes, giữ nguyên CRLF và ký tự lạ. `QPlainTextEdit` tự đổi ký tự xuống dòng nên không dùng được. |

Không dùng QScintilla hay thư viện GPL khác, để sau này còn tự do chọn cách phát hành. Qt liên kết động theo LGPL.

## 4. Quy tắc cho message

Đây là phần quyết định tool có đáng tin hay không.

- Lưu phần đầu (request line, header) đúng từng byte đã nhận: hoa thường, thứ tự, khoảng trắng, header trùng.
- Body lưu sau khi bỏ khung chunked, chưa giải nén. Pretty mới giải nén gzip, deflate, br, zstd để xem.
- Repeater và Intruder gửi đúng bytes trong editor, kể cả request sai chuẩn. Chỉ có hai ngoại lệ, đều là công tắc nhìn thấy được:
  - Tự cập nhật `Content-Length`, mặc định bật.
  - Đổi `Connection` thành `close`, mặc định tắt.
- Message bị sửa ở Intercept hoặc Match & Replace thì lưu cả bản gốc và bản đã sửa.
- Khi sửa response bị nén, lõi giải nén, bỏ `Content-Encoding` và tính lại độ dài.
- HTTP/2 hiển thị dưới dạng chữ giống HTTP/1. Gửi HTTP/2 cố ý sai chuẩn nằm ngoài phạm vi.

## 5. Tính năng

### Proxy
- Nghe ở `127.0.0.1:8080`, đổi và thêm listener được. Mở ra ngoài máy thì phải xác nhận.
- Tạo CA riêng ở lần chạy đầu, sinh chứng chỉ theo host và giữ trong bộ nhớ đệm. Có nút xuất CA.
- Body được chuyển tiếp dần khi không bị intercept. Mỗi body lưu tối đa 100 MB, chỉnh được, phần cắt bớt phải ghi rõ trên giao diện.
- WebSocket và giao thức lạ được cho đi qua ngay từ chặng 1, để trang web không hỏng.
- Đích không bắt tay TLS được thì ghi vào history kèm lý do, và có tuỳ chọn cho host đó đi thẳng.
- Có upstream proxy (HTTP, SOCKS5).

### Browser tích hợp
- Mở Edge, Chrome, Chromium hoặc Brave có sẵn với profile riêng của SemiProxy, không đụng tới profile thường ngày.
- Tham số: `--user-data-dir`, `--proxy-server`, `--proxy-bypass-list=<-loopback>` để bắt cả localhost, `--disable-quic`, và `--ignore-certificate-errors-spki-list` với mã của CA. Nhờ vậy không cần cài CA vào hệ điều hành.
- Không tìm thấy browser thì cho chọn đường dẫn.

### HTTP history
- Cột: #, Host, Method, URL, Params, Edited, Status, Length, MIME, Title, Notes, TLS, IP, Time.
- Lọc theo scope, MIME, mã trạng thái, chữ hoặc regex, kể cả trong body. Tô màu và ghi chú từng dòng.
- Lọc và sắp xếp chạy trong Rust. Giao diện chỉ lấy các dòng đang nhìn thấy.

### Intercept
- Bật/tắt, Forward, Drop, Forward all. Có hàng đợi để chọn message chờ.
- Intercept response là tuỳ chọn. Có luật chọn message nào bị giữ, ví dụ chỉ trong scope hoặc bỏ qua ảnh và CSS.
- Tắt Intercept thì forward toàn bộ hàng đợi.

### Repeater
- Nhiều tab, đổi tên được, có lịch sử lùi/tiến trong từng tab. Lưu cùng project.
- Sửa được host, port, TLS và SNI độc lập với header `Host`.
- Tuỳ chọn theo redirect. Có nút huỷ, hiện thời gian và kích thước.

### Intruder
- Bốn kiểu: Sniper, Battering ram, Pitchfork, Cluster bomb. Đánh dấu vị trí bằng `§`.
- Payload: danh sách, file đọc dần, số, brute force ký tự, null. Xử lý payload: thêm đầu/cuối, đổi hoa thường, encode/decode, hash, thay bằng regex.
- Số kết nối song song mặc định 10, chỉnh tự do. Có độ trễ, dao động ngẫu nhiên, số lần thử lại.
- Bảng kết quả riêng cho mỗi lượt chạy: payload, status, length, thời gian, lỗi, grep match, grep extract. Có tạm dừng, tiếp tục, dừng.
- Tổ hợp payload được sinh dần, không dựng sẵn trong bộ nhớ.

### Công cụ còn lại
- **Target:** cây site map theo host và đường dẫn, luật scope include/exclude.
- **Match & Replace:** luật cho header và body, cả request lẫn response, có regex, bật/tắt từng luật.
- **Decoder:** URL, HTML, Base64, hex, gzip, các hàm hash, nối nhiều bước.
- **Comparer:** so theo từ hoặc theo byte.
- **WebSocket history:** xem từng frame theo hướng và theo kết nối. Sửa frame để sau.

## 6. Giao diện

**[Bạn]** Bố cục 1 trong [mẫu giao diện](../../design/ui-directions.html), theo cách sắp xếp truyền thống của Burp Suite. Mẫu chỉ thể hiện phong cách; khi khác nhau thì theo mục này.

```
┌──────────────────────────────────────────────────────────────────────┐
│ Project  Intruder  Repeater  View  Help                              │
├──────────────────────────────────────────────────────────────────────┤
│ Target │ PROXY │ Intruder │ Repeater │ Decoder │ Comparer    Settings│
├──────────────────────────────────────────────────────────────────────┤
│ Intercept │ HTTP HISTORY │ WebSockets history │ Match and replace    │
├──────────────────────────────────────────────────────────────────────┤
│ Filter: ...                                          [Open browser]  │
│ #   Host                Method  URL                 Status   Length  │
│ 12  shop.example.test   POST    /api/v1/coupons     422      96      │
│ 13  shop.example.test   POST    /api/v1/checkout    500      129     │
├─────────────────────────────────┬────────────────────────────────────┤
│ Request    Pretty Raw Hex       │ Response   Pretty Raw Hex Render   │
│ POST /api/v1/checkout HTTP/1.1  │ HTTP/1.1 500 Internal Server Error │
└─────────────────────────────────┴────────────────────────────────────┘
```

- **Intercept:** hàng nút Forward, Drop, Intercept on/off, Open browser ở trên. Danh sách chờ rồi editor ở dưới.
- **Repeater:** hàng tab đánh số, nút Send, Cancel, `<`, `>`, đích ở góc phải. Request trái, response phải.
- **Intruder:** kiểu tấn công, đích và editor có dấu `§` bên trái, payload và resource pool bên phải. Bấm Start attack thì mở cửa sổ kết quả riêng.
- **Target:** cây site map bên trái, danh sách và nội dung bên phải.
- Thanh chia kéo được và nhớ vị trí. Request/response đổi được giữa ngang, dọc và tab.
- Menu chuột phải theo Burp: Send to Repeater/Intruder/Comparer/Decoder, Copy URL, Copy as curl, Add to scope, Highlight, Add note.
- Phím tắt theo Burp, đổi được: `Ctrl+R` gửi sang Repeater, `Ctrl+I` sang Intruder, `Ctrl+F` forward, `Ctrl+T` bật/tắt Intercept, `Ctrl+Space` gửi trong Repeater, `Ctrl+S` tìm trong editor, `Ctrl+Shift+T/P/I/R` chuyển tab.
- **[Đề xuất]** Màu Than chì là mặc định, thêm Giấy sáng. Mọi màu, khoảng cách và cỡ chữ nằm ở một bảng token dùng chung cho `QStyle`, delegate và Scintilla.
- **[Đề xuất]** Chữ trong app là tiếng Anh, để thuật ngữ khớp với Burp và tài liệu.
- Theo cách bố trí của Burp nhưng dùng tên, logo và icon riêng.
- "Render" là bản xem HTML tĩnh: không chạy script, không tải gì từ mạng. Chỉ làm ở chặng 5 nếu còn hợp lý.

## 7. Dữ liệu và an toàn

- Mỗi project là một file SQLite, đuôi `.semi`. Mở app là có project tạm, lưu thành file lúc nào cũng được. Project tạm còn sót sau sự cố thì được đề nghị khôi phục.
- Việc ghi đi qua một luồng riêng, gộp theo lô. File có số phiên bản và được nâng cấp khi mở bằng bản mới.
- Khoá CA nằm trong thư mục dữ liệu của người dùng, chỉ tài khoản đó đọc được, không bao giờ nằm trong file project.
- File project chứa cookie và token thật. App nhắc điều này khi xuất hoặc sao chép project.
- Không telemetry. App không tự gọi ra ngoài.
- Lỗi mạng, TLS, parse hiện ngay tại dòng hoặc tab liên quan. Không dùng hộp thoại cho lỗi của từng request.
- Hết ổ đĩa hoặc ghi lỗi: proxy vẫn chạy, có thanh cảnh báo rõ là history đang không được lưu.

## 8. Nền tảng, repo và CI

- **[Bạn]** Chạy native trên cả Windows và Linux. Mỗi bản build đều phải qua test ở cả hai.
- **[Bạn]** Repo nằm ở org `semi-system`, tên `SemiProxy`. **[Đề xuất]** Để private cho tới khi bạn muốn công khai.
- **[Bạn]** Build và test bằng CI. WSL chỉ là chỗ build và test cục bộ, đầy thì dọn được.
- CI là GitHub Actions, theo khuôn của `semlz`: `ubuntu-22.04` và `windows-2022` (MSVC), Qt 6.12.1. Đây là dòng Qt cuối còn chạy trên Windows 10.
- Mỗi lượt CI đính kèm bản chạy được cho từng hệ điều hành: `.zip` cho Windows, `.tar.gz` cho Linux. Máy Windows của người dùng không cần cài bộ công cụ nào.
- Build cục bộ trong WSL dùng Qt 6.10 của Ubuntu, nên code không được dùng API mới hơn Qt 6.10.
- Hỗ trợ: Windows 10 21H2 trở lên, và Linux có glibc 2.35 trở lên, X11 hoặc Wayland. Chỉ x86-64.

## 9. Các chặng

Mỗi chặng kết thúc bằng một bản dùng được và có plan triển khai riêng.

| Chặng | Nội dung | Xong khi |
|---|---|---|
| 0. Nền | Khung dự án, CI, theme, cửa sổ chính, editor. Thử nhanh các rủi ro ở mục 11. | CI xanh trên hai hệ điều hành, tải về mở được, đúng phong cách, editor giữ nguyên mọi byte |
| 1. Proxy | HTTP/1.1, TLS, CA, history, project, browser | Bấm Open browser, lướt web HTTPS và xem lại được mọi request sau khi mở lại project |
| 2. Intercept + Repeater | Kèm gửi request thô và luật scope | Sửa được request đang giữ, gửi lại đúng từng byte |
| 3. Intruder | Bốn kiểu tấn công, payload, kết quả | Chạy 100.000 request mà giao diện vẫn mượt |
| 4. Công cụ | Site map, Match & Replace, Decoder, Comparer | Đủ dùng hằng ngày thay Burp với HTTP/1.1 |
| 5. Hoàn thiện | HTTP/2, WebSocket history, upstream proxy, đóng gói | Có bản cài đặt, dùng được với trang chỉ hỗ trợ HTTP/2 |

HTTP/2 để cuối vì gần như mọi trang vẫn nhận HTTP/1.1. Trước đó proxy chỉ thương lượng HTTP/1.1, nên gRPC chưa dùng được.

## 10. Kiểm thử và mức cần đạt

- **Lõi:** test tích hợp với server cục bộ ghi lại bytes nhận được. Bắt buộc có: header trùng, hoa thường lạ, `Content-Length` sai, chunked hỏng, byte 0, kết nối đứt giữa chừng, chứng chỉ sai.
- **Parser HTTP:** fuzz bằng `cargo-fuzz`. Dữ liệu từ server đích là không đáng tin.
- **Giao diện:** Qt Test cho model và luồng thao tác chính; chụp ảnh các màn hình ở cả hai theme để so.
- **Trọn luồng:** Edge (Windows) và Chrome (Linux) headless đi qua proxy tới trang HTTPS cục bộ, rồi kiểm tra history.

Mức cần đạt trên máy hiện tại (i7-10700, 32 GB) **[Đề xuất]**:

| Việc | Mức |
|---|---|
| Cuộn history 100.000 dòng | Không khựng thấy được |
| Mở response 10 MB | Dưới 1 giây |
| Intruder tới server cục bộ, request nhỏ | Từ 2.000 request/giây |
| Độ trễ proxy thêm vào mỗi request | Dưới 5 ms, không tính bắt tay TLS lần đầu |

## 11. Rủi ro cần thử sớm

1. **Scintilla:** bản Qt đi kèm chạy với Qt6 đang dùng, gõ được tiếng Việt, và chịu được file JS nén một dòng dài vài MB.
2. **Browser:** Edge chấp nhận chứng chỉ qua mã SPKI của CA mà không hiện cảnh báo gây phiền.
3. **Theme:** `QStyle` tự vẽ đạt được phong cách của mẫu ở mức scale 100% và 150%.
4. **Trang chống bot:** một số trang nhận ra proxy qua dấu vân tay TLS. Đây là giới hạn chung của proxy loại này, bản đầu không xử lý.

## 12. Để người triển khai quyết

Tên hàm và cấu trúc module, schema SQLite chi tiết, cách phân trang cache của bảng, thư viện diff cho Comparer, công cụ đóng gói, giá trị token màu cụ thể (bắt đầu từ mẫu giao diện).
