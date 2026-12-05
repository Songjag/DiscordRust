# GOAL — DiscordRust Phần 13: sẵn sàng ra mắt (release readiness)
## Bản agent local tự code — cập nhật trạng thái 2026-12-05

> Cách dùng: đặt file này là `goal.md` ở thư mục gốc của project
> DiscordRust và bảo agent đọc, làm theo toàn bộ. Bản này thay thế
> bản phân vai Bronya cũ (đã lưu riêng): ở bản này **agent local tự
> sửa code, tự chạy cổng kiểm tra, tự ghi FIXES.md**. Agent KHÔNG
> push git dưới bất kỳ hình thức nào, KHÔNG mở PR bằng tài khoản
> Weita, KHÔNG merge/approve. Weita tự review, commit và push.
>
> Phần 13 KHÔNG thêm tính năng mới. Mục tiêu: biến framework đã
> hoàn thiện tính năng thành một thư viện **công khai được**: API
> ổn định và đóng băng, tài liệu đầy đủ, metadata phát hành chuẩn,
> ví dụ chạy được, cổng kiểm tra xanh toàn bộ.

---

## Trạng thái hiện tại (đã kiểm chứng độc lập ngày 2026-12-05)

- Cổng nền: `cargo check --all-targets` đạt; `cargo test` đạt
  **126 passed / 0 failed / 10 ignored**; `cargo check
  --manifest-path dcr/test/Cargo.toml --all-targets` đạt.
- `cargo fmt --all -- --check`: CHƯA đạt (việc của Mục 4).
- Git history đã quét bí mật ngày 2026-12-04: sạch, `.env` chưa
  từng vào history. Repo Songjag/DiscordRust đã PUBLIC.
- Lát doc đầu tiên của Mục 1 đã làm xong qua PR #8 của Bronya
  (nhánh `bronya/task-47489637316`, chứa cả commit của PR #6):
  đã bật `#![warn(missing_docs)]` ở `discord/src/lib.rs` (dòng 59),
  sửa hết 5 rustdoc warnings cũ, phủ doc xong lib.rs + client/ +
  error.rs. Vita đã chạy lại toàn bộ cổng trên nhánh này: check /
  test / doc / demo check đều đạt, 0 missing-docs warnings trong
  phạm vi lát 1.

## Bước 0 — Điều kiện tiên quyết (làm trước mọi việc khác)

1. PR #8 phải được Weita merge vào main trước. Kiểm tra bằng
   `git log origin/main`: main phải chứa 2 commit `3f40cec` và
   `691f585`, và `discord/src/lib.rs` trên main phải có dòng
   `#![warn(missing_docs)]`. **Nếu chưa merge: DỪNG, báo Weita
   merge PR #8 (PR #6 tự đóng theo), không làm tiếp.**
2. `git pull` main về local, chạy lại 4 cổng nền ở trên và đối
   chiếu đúng số 126 passed / 0 failed / 10 ignored. Lệch số này
   thì dừng và báo, không tự suy đoán.
3. Các lệnh cargo nặng phải đặt timeout tối thiểu 1200 giây; nếu
   build trên USB quá chậm, dùng `CARGO_TARGET_DIR` trỏ vào ổ
   nội bộ.

## Quy tắc cứng (áp dụng cho mọi Mục)

- Không đọc, in, sửa hoặc commit `.env` ở bất kỳ vị trí nào
  (thư mục gốc lẫn `dcr/test/.env`). Chỉ được kiểm tra metadata
  (tên file có tồn tại hay không).
- Không gỡ dòng `symphonia = { version = "0.5", features =
  ["all"] }` trong `discord/Cargo.toml`; không đổi songbird
  0.6.1, serenity 0.12.5, edition 2021.
- Không xoá patch re-lex trong `parse_cmd_attrs` của
  `discord_macros/src/lib.rs` (xoá nó làm slash command đăng ký
  sai tên — lỗi đã từng xảy ra).
- Không đổi tên, xoá hoặc đổi chữ ký public API hiện có.
- Không publish lên crates.io (chỉ `--dry-run` ở Mục 5), không
  tạo release/tag, không bump version nếu Weita chưa dặn.
- Viết doc comment thật cho từng item; **cấm dùng
  `#[allow(missing_docs)]` để né warning** (ngoại lệ duy nhất:
  `mod tests` thì bỏ qua hẳn, không cần allow). Không sắp xếp
  lại vị trí code, không reformat ngoài phạm vi Mục 4.

---

## Mục 1 — Hoàn thiện missing_docs + đóng băng API

### 1a. Doc cho các module còn lại của crate `discord`

Đã đo chính xác ngày 2026-12-05: còn **257 missing-docs
warnings**, phân bố như sau — làm theo thứ tự này, dùng output
của `cargo doc --no-deps` làm checklist cho từng file:

- `discord/src/ext/commands/`: 130 warnings (guild_admin.rs 69,
  command.rs 22, inspection.rs 12, extras.rs 9, context.rs 6,
  converter.rs 5, checks.rs 4, bot.rs 3)
- `discord/src/app_commands/`: 50 (params.rs 20, tree.rs 8,
  autocomplete.rs 7, command.rs 6, errors.rs 4, checks.rs 4,
  context.rs 1)
- `discord/src/model/`: 34 (mod.rs 18, presence.rs 11,
  scheduled_event.rs 5)
- `discord/src/ui/`: 30 (select.rs 11, runtime.rs 9, modal.rs
  5, button.rs 5)
- `discord/src/ext/tasks.rs`: 11
- `discord/src/interaction/mod.rs`: 2

Mỗi public item ít nhất một câu mô tả; các kiểu chính (Bot,
Context, Cog, View, VoiceCall, TaskLoop) thêm ví dụ doctest
ngắn biên dịch được nếu hợp lý. Hoàn thành 1a khi `cargo doc
--no-deps` báo **0 missing-docs warnings** trong crate
`discord` và `cargo clippy --all-targets -- -D warnings` xanh
trở lại (cổng này đang đỏ duy nhất vì 257 warnings trên).

### 1b. Crate `discord_macros`

Thêm `#![warn(missing_docs)]` vào `discord_macros/src/lib.rs`
và bổ sung doc cho mọi public item của crate này (chủ yếu là
các proc-macro export). Cổng: `cargo doc --no-deps -p
discord_macros` không còn missing-docs warnings.

### 1c. Rà soát và đóng băng public API

- Kiểm tra tính nhất quán tên gọi giữa prefix / slash / hybrid
  / cog trên cả 2 crate; chỉ ghi nhận vấn đề vào FIXES.md,
  không tự đổi tên (đổi tên là breaking change, chờ Weita).
- Liệt kê các re-export có chủ đích (serenity, songbird và mọi
  re-export khác) vào FIXES.md kèm một câu lý do cho mỗi cái.
- Kết luận đóng băng: ghi vào FIXES.md dòng xác nhận API bề mặt
  của v0.1.0 gồm những module nào, từ thời điểm này chỉ sửa lỗi
  chứ không đổi API cho tới khi phát hành.

## Mục 2 — Tài liệu: CHANGELOG + đồng bộ README/USAGE

- Tạo `CHANGELOG.md` ở thư mục gốc: mục `## [Unreleased]` và
  khung `## [0.1.0]` gom thay đổi từ FIXES.md Đợt 1–9, nhóm
  theo Added / Changed / Fixed. Không tự đặt ngày phát hành.
- Rà soát `README.md`, `USAGE.md`, `USAGE.en.md` khớp code hiện
  tại: số test lấy từ lần chạy thật gần nhất (không chép số
  cũ), số sự kiện giữ đúng cách viết "78 gateway events plus a
  raw-event hook", mọi đoạn code ví dụ phải biên dịch được với
  API hiện tại.
- Sửa lỗi trùng số mục trong USAGE: `USAGE.md` dòng 597, mục
  `## 13.` thứ hai (Kiểm chứng không token) đổi thành `## 14.`;
  `USAGE.en.md` dòng 601 tương tự thành `## 14. Token-free
  verification`. Mục Voice via Songbird giữ nguyên số 13. Chỉ
  sửa đúng 1 dòng heading mỗi file, không đánh số lại phần khác.

## Mục 3 — Examples

Thêm vào `discord/examples/` ba ví dụ tối thiểu, theo API hiện
tại, mỗi file có comment đầu file giải thích nó minh hoạ gì:

- `basic_bot.rs` — bot tối thiểu: prefix + slash, một lệnh ping.
- `cog_bot.rs` — tổ chức bằng Cog, ít nhất 2 cog.
- `music_bot.rs` — voice cơ bản bằng Songbird: join kênh, phát
  một nguồn âm thanh, leave.

Cổng: `cargo check --examples` đạt và ví dụ `full_bot` sẵn có
vẫn biên dịch/chạy test như trước. Không chạy bot thật bằng
token trong các ví dụ này.

## Mục 4 — Định dạng, CI, MSRV

- Chạy `cargo fmt --all` cho toàn repo; sau đó `cargo fmt --all
  -- --check` phải xanh. Thay đổi định dạng để riêng, không
  trộn với thay đổi nội dung của Mục khác trong cùng một lượt
  ghi FIXES.md.
- Thêm `.github/workflows/ci.yml`: chạy trên ubuntu-latest khi
  push/PR vào main, gồm các bước: check, test, clippy
  `-D warnings`, fmt `--check`, doc. Dùng toolchain stable.
- Chốt MSRV: ghi `rust-version` vào `[package]` của cả 2 crate
  trong Cargo.toml. Giá trị lấy theo bản Rust thấp nhất agent
  tự kiểm chứng được bằng `cargo +<version> check`; nếu không
  kiểm chứng được, đặt `1.85` và ghi rõ trong FIXES.md là
  "chưa kiểm chứng thực tế".

## Mục 5 — LICENSE + metadata phát hành (chỉ dry-run)

- LICENSE: bản thảo hiện tại là MIT OR Apache-2.0. **Nếu Weita
  chưa xác nhận giữ lựa chọn này thì bỏ qua phần LICENSE** và
  ghi vào FIXES.md là đang chờ; phần metadata vẫn làm. Khi đã
  xác nhận: tạo `LICENSE-MIT` và `LICENSE-APACHE` (năm 2026,
  tên Songjag) ở thư mục gốc của từng crate nếu cần cho
  crates.io nhận diện.
- Bổ sung metadata vào `[package]` của `discord` và
  `discord_macros`: `description`, `license = "MIT OR
  Apache-2.0"`, `repository =
  "https://github.com/Songjag/DiscordRust"`, `homepage =
  "https://weita.org"`, `keywords`, `categories` phù hợp.
- Chạy `cargo publish --dry-run -p discord_macros` rồi
  `cargo publish --dry-run -p discord` (thứ tự này vì `discord`
  phụ thuộc `discord_macros`). Chỉ dry-run: **tuyệt đối không
  publish thật, không tạo tag/version mới**.

## Mục 6 — Dọn repo + quét bí mật lại

- Nếu còn file `.env` ở thư mục gốc project: xoá đúng file đó
  (không mở đọc nội dung). `dcr/test/.env` giữ nguyên, không
  đụng vào.
- Quét lại toàn bộ git history tìm dấu vết secret (token
  Discord, API key, private key) trên mọi ref; đối chiếu kết
  quả sạch ngày 2026-12-04. Phát hiện gì thì dừng và báo ngay.
- Ghi nhận (không tự thay đổi) tình trạng `.gitignore` hiện
  tại: `docs/`, `USAGE.en.md`, `FIXES.md` đang bị ignore —
  giữ nguyên quyết định này của Weita, chỉ liệt kê vào
  FIXES.md.

## Mục 7 — Checklist nghiệm thu live (CHỈ chuẩn bị, không tự chạy)

Phần này chạy trên máy Weita với bot thật; agent chỉ viết
danh sách vào FIXES.md và đánh dấu "chờ Weita chạy":

- Chạy example `clear_commands` với tham số `global` để xoá 6
  slash command toàn cục cũ còn sót.
- Test guild-admin thật: `!mkrole` / `!rmrole` và một automod
  rule thật trên server test.
- Test sharding với `DEMO_SHARDS=2`.
- Chạy `full_bot` nối gateway thật, thử prefix + slash +
  hybrid + cog + view + voice.
- Đối chiếu checklist live còn mở của các gói trước (Đợt 8)
  và gói 7 trong FIXES.md.

---

## Cổng chung (chạy sau mỗi Mục và chạy đủ ở cuối)

1. `cargo check --all-targets`
2. `cargo test` — 0 failed; số passed không thấp hơn baseline
   126 (tăng thêm nếu có test mới từ examples/doctest)
3. `cargo clippy --all-targets -- -D warnings`
4. `cargo fmt --all -- --check` (sau Mục 4)
5. `cargo doc --no-deps` — 0 warnings
6. `cargo check --manifest-path dcr/test/Cargo.toml
   --all-targets`

Mục nào làm cổng nào đó đỏ thì sửa trong chính Mục đó, không
để nợ sang Mục sau.

## Ghi sổ và điều kiện hoàn thành Phần 13

Ghi vào `FIXES.md` một mục mới **"Đợt 9 — Phần 13 (agent
local)"**: từng Mục đã làm gì, số liệu trước/sau (đặc biệt:
missing-docs warnings 257 → 0), cổng nào xanh, việc gì còn
chờ Weita (merge/push, LICENSE nếu chưa chốt, Mục 7 live).

Phần 13 coi là hoàn thành khi: Mục 1–6 xong và ghi sổ đầy đủ,
toàn bộ cổng chung xanh, và Mục 7 đã ở trạng thái danh sách
sẵn sàng cho Weita chạy. Agent dừng ở đó — không push, không
mở PR, không merge — và báo cáo cuối cùng liệt kê rõ: các file
đã thay đổi, kết quả từng cổng, và những quyết định còn chờ
Weita.