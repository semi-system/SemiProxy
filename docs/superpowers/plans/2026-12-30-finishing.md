# Chặng 5: Hoàn thiện Implementation Plan

**Goal:** Bản cài đặt dùng được hằng ngày trên Windows và Linux, kể cả với trang chỉ nói HTTP/2.

**Architecture:** HTTP/2 được dịch ở hai đầu: mỗi stream thành một kết nối trong bộ nhớ nói chữ giống HTTP/1, nên toàn bộ đường đi cũ (luật thay thế, Intercept, history, Repeater, Intruder) dùng lại nguyên vẹn. Phía client chỉ được mời HTTP/2 khi server đã chọn HTTP/2, vì vậy hai đầu luôn cùng một giao thức. Upstream proxy nằm trong một chỗ duy nhất là lúc mở kết nối. Frame WebSocket được chép ra khi đi qua, không bao giờ bị sửa.

**Spec:** [2026-12-30-semiproxy-design.md](../specs/2026-12-30-semiproxy-design.md), mục 4 và 8

## Review Focus

1. Trailer của HTTP/2 (gRPC): phải tới client.
2. Server đóng kết nối HTTP/2 đang dùng chung: request không body được gửi lại, request có body báo lỗi rõ.
3. Client hủy một stream: stream phía server cũng bị hủy, các stream khác chạy tiếp.
4. WebSocket nén (permessage-deflate) có và không giữ ngữ cảnh, frame bị cắt nhỏ, tin nhắn quá lớn.
5. Upstream proxy sai mật khẩu, không trả lời, hoặc chỉ cho CONNECT tới 443.
6. Gói cài đặt trên máy chưa có gì.

## Tasks

1. `client_hello.rs`, `h2` hai đầu, chọn giao thức theo server; Repeater và Intruder gửi HTTP/2 khi dòng đầu ghi `HTTP/2`.
2. Upstream proxy: HTTP và SOCKS5, có đăng nhập và danh sách bỏ qua; phần cài đặt.
3. WebSocket history: đọc frame, lưu, trang trong tab Proxy.
4. Biểu tượng, thông tin phiên bản của Windows, giấy phép của các thư viện, bộ cài Windows, gói `.deb`, workflow phát hành.
5. Thử tay theo `docs/testing.md` (đăng nhập, video, tải 200 MB, WebSocket, đóng giữa chừng, mở lại), README.
6. Review độc lập cho chặng 2 đến 5, sửa, phát hành.
