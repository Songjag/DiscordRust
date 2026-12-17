# DiscordRust — Hướng dẫn sử dụng

Tài liệu này mô tả **mã hiện có**, không coi các API dự kiến trong thiết kế là tính năng đã hoàn thành. Ví dụ biên dịch và bài kiểm tra đăng ký không cần token nằm ở `discord/examples/full_bot.rs`. Chưa kiểm chứng live với Discord.

Các ví dụ dùng chung `use discord::prelude::*;`. Hàm helper minh hoạ code setup hoặc handler, không tự được gọi. Bot chạy hoàn chỉnh nằm trong `discord/examples/`.

## 1. Khởi tạo, prefix, help và guild sync

```rust
use discord::prelude::*;

#[command]
async fn ping(ctx: Context) -> Result<()> {
    ctx.send("Pong!").await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut bot = Bot::new("!")
        .prefixes(["!", "?"])
        .mention_prefix(true);
    bot.add_command(ping()).await?;
    // Trong môi trường dev, thay bằng ID server của bạn:
    // bot = bot.guild_sync(GuildId::new(id));
    bot.run(env("DISCORD_TOKEN")?).await
}
```

Macro sinh **constructor**: `ping()` trả về một `Command`; không tự đăng ký. `#[setup]` giữ nguyên một hàm async thông thường: vẫn phải gọi hàm setup đó trước `run`.

- `!ping`, `?ping` và mention bot đều được nhận diện khi bật như trên. Prefix dài hơn được ưu tiên nếu chồng nhau.
- `run(token)` tự cài `help` nếu bạn chưa đăng ký lệnh/nhóm tên `help`. Help liệt kê lệnh prefix và lệnh con, bỏ lệnh ẩn hoặc bị vô hiệu hóa; không liệt kê slash-only. Gọi `.help_command(None)` để tắt auto-help, hoặc `.help_command(Some(command))` để đăng ký `Command` đã build dưới tên `help`; help đã đăng ký không bị ghi đè. `bot.add_default_help().await?` vẫn cài mặc định sớm.
- `guild_sync(id)` đồng bộ slash global vào server dev; nếu không cấu hình thì đồng bộ global. Mặc định sync giữ hành vi cũ. `.clear_commands_before_sync(true)` xoá global + guild dev đã cấu hình **trước** lần sync đầu, ghi scope đã xoá và retry toàn bộ nếu thất bại; không xoá các guild khác.
- Sync/xoá bằng tay qua `CommandTree`: `tree.sync_all(&http, guild_sync).await?` chạy lại đúng kế hoạch sync của bot (trả về các cặp `(scope, số lệnh)` đã ghi) — dùng cho công cụ bảo trì hoặc lệnh admin. Ngoài tuỳ chọn clear-before-sync ở trên, xoá trực tiếp luôn tường minh: `CommandTree::clear_commands(&http, CommandScope::Global).await?`, `CommandScope::Guild(id)`, hoặc `CommandTree::clear_all(&http, guild_sync).await?`. Có sẵn example `clear_commands`. Bot demo nhận `DEMO_CLEAR_COMMANDS=1` và `DEMO_DISABLE_HELP=1` để minh hoạ hai tuỳ chọn mới.
- Builder cũ vẫn có thể dùng `.token(...).prefix(...).build().await?`, sau đó `bot.start().await`. Không gọi `bot.run()` thiếu token.
- Prefix cần `MESSAGE_CONTENT`; bật privileged intent tương ứng trong Developer Portal. Event thành viên cần `GUILD_MEMBERS`. Slash không cần thêm member intent chỉ để được gọi.

## 2. Prefix command và converter

```rust
use std::sync::Arc;

#[command(aliases = ["sum", "+"], error = argument_error)]
async fn add(ctx: Context, a: i64, b: i64) -> Result<()> {
    let sum = a.checked_add(b).ok_or_else(|| Error::other("Tổng quá lớn"))?;
    ctx.reply(format!("{sum}")).await?;
    Ok(())
}

async fn argument_error(ctx: Context, error: Error) -> Result<()> {
    match error {
        Error::Conversion(_) => ctx.respond("Cách dùng: !add <a> <b>").await,
        other => Err(other),
    }
}
```

Đăng ký bằng `bot.add_command(add()).await?`. Doc comment đầu tiên làm mô tả mặc định. Có thể đặt `name`, `alias`/`aliases`, `description`, `hidden`, `check`, `cooldown`, `error` trên macro.

Các converter hiện có:

| Type | Đầu vào |
|---|---|
| `String` | Một token; chuỗi có dấu nháy được giữ thành một token |
| `i64`, `u64`, `i32`, `u32`, `f64`, `f32`, `usize` | Giá trị số |
| `bool` | `true/false`, `yes/no`, `1/0`, `on/off` |
| `UserId`, `ChannelId`, `RoleId` | ID hoặc mention phù hợp |
| `Member` | User ID/mention hoặc tên hiển thị chính xác trong guild |
| `Channel`, `Role` | ID/mention hoặc tên kênh/role chính xác trong guild |
| `Color` | `#RRGGBB`, `0xRRGGBB` (đúng 6 chữ số hex), hoặc số nguyên thập phân 0..16777215 |
| `Duration` | `10s`, `5m`, `2h`, `1d`, tổ hợp `1h30m`; số không đơn vị là giây |
| `Emoji` | Custom emoji `<:name:id>`, `<a:name:id>` hoặc ID; fetch entity thật trong guild hiện tại |
| `Message` | ID trong kênh hiện tại/cached readable guild channels hoặc HTTPS message link cùng context |
| `UnicodeEmoji` | Một raw Unicode emoji sequence; custom guild emoji vẫn dùng `Emoji` |

**Sửa hành vi `Option<T>`:** chỉ thiếu token mới trả `None`. Nếu người dùng đã nhập token nhưng converter không đọc được, lỗi đi qua handler lệnh → cog → global/mặc định. Prefix macro chuyển đổi trước before-invoke/cooldown; lỗi cú pháp không gọi callback hay tiêu lượt cooldown. Ví dụ `!display Plain` dùng số lần mặc định, còn `!display Plain abc` báo lỗi.

- `#[rest] text: String` (hoặc `Option<String>`) phải là tham số cuối. Nó bỏ khoảng trắng phân cách trước phần đuôi, giữ nguyên dấu nháy, khoảng trắng bên trong và ở cuối. `Option<String>` là `None` nếu đuôi trống. `ctx.args()` trả chuỗi đối số gốc sau tên lệnh và khoảng trắng phân cách.
- `Vec<T>` là Greedy: lấy các token chuyển đổi được, dừng trước token lỗi đầu tiên, không bắt buộc có phần tử. Đặt cuối hoặc ngay trước `#[rest]` cuối; `#[rest]` nhận từ token lỗi trở đi, giữ nguyên văn. Nếu không có `#[rest]`, phần chưa đọc bị bỏ qua như đối số dư của prefix. Ví dụ `!number-list 2 3 ghi  chú` cho `[2, 3]` và `ghi  chú`.
- `#[derive(Flags)]` trên struct có field đặt tên; khai báo `#[flags] flags: LineFlags` ở cuối lệnh prefix-only. Field `max_count` nhận flag `--max-count`; hỗ trợ `--text "xin chào"`, `--text="xin chào"`. `bool` mặc định `false`, `--loud` bật, `--loud=false` (hoặc `--loud false`) tắt. `Option<T>` mặc định `None`; các field khác bắt buộc. Thiếu/sai giá trị, cờ không biết hoặc cờ lặp là lỗi. Demo: `!format-line 2 --text="xin chào" --loud`.
- `#[derive(Choices)]` biến enum chỉ có unit variants thành converter prefix. Tên variant phân biệt hoa/thường; `#[choice(rename = "upper")]` thay tên chấp nhận. Demo: `!display Plain` hoặc `!display upper 2`. Derive này không sinh metadata/converter slash; dùng `#[param(choices = ...)]` cho lựa chọn slash tĩnh.

Entity converter ưu tiên ID/mention rồi mới tên (case-sensitive); input số 0/overflow hoặc mention sai bị từ chối. Member so tên hiển thị hiệu lực: nick → global name → username. Cache có một match thì dùng ngay; nhiều match báo lỗi ambiguous (không chọn tùy ý); cache không có match thì fallback REST. Member fallback duyệt toàn bộ trang 1000 thành viên, có thể tốn request và cần privileged Server Members Intent/quyền API tương ứng; Channel/Role fetch danh sách guild. Cache không hoàn chỉnh có thể chưa thấy trùng tên ở REST: dùng ID/mention khi cần định danh chắc chắn. DM không hỗ trợ Member/Channel/Role/Emoji entity converter. Không giữ cache guard qua await.

Duration dùng số nguyên không âm, cộng/nhân checked (overflow trả ConversionError, không panic), không có fraction/dấu âm/khoảng trắng giữa các đoạn. Alias cũ `sec/secs/seconds`, `min/mins/minutes`, `hour/hours`, `day/days` được giữ, không phân biệt hoa/thường; trim đầu/cuối, `0` hợp lệ. Emoji chỉ custom emoji thuộc guild hiện tại (cache rồi REST), không tự dựng entity từ tên trong mention, Unicode dùng type riêng `UnicodeEmoji` (Phần 15).

Message link nhận host chính xác `discord.com`, `discordapp.com`, `canary.discord.com`, `ptb.discord.com` và path `/channels/{guild}/{channel}/{message}` qua HTTPS; không port/userinfo/query/fragment/extra path. Guild phải khớp context (`@me` chỉ ở DM). Link tra kênh đích sau kiểm scope/quyền đọc; ID đơn thử current rồi cached readable channels cùng guild. Xem Phần 15 cho chi phí scan, cache/private-thread limits. REST lỗi qua Error chung.

Demo full_bot: `!tools convert-values #FF0000 1h30m <:wave:ID> MESSAGE_ID` và `!tools entities "Display Name" general Moderators`; thay ID bằng entity thật. Hai command chỉ prefix, không tăng application command count của dcr/test.

**Tra User:** converter prefix `User` hỗ trợ ID, mention và username/global display name chính xác; xem “GroupCog và converter bổ sung” về giới hạn cache/REST. Với type riêng, implement `discord::ext::commands::Converter`; không có blanket implementation cho mọi `FromStr`.

## 3. Slash và hybrid

```rust
#[slash(description = "Xem trạng thái", cooldown = "1/5, per = user", error = slash_error)]
async fn status(ctx: Context) -> Result<()> {
    ctx.respond("Bot đang hoạt động.").await
}

async fn slash_error(ctx: Context, error: Error) -> Result<()> {
    match error {
        Error::Cooldown(cd) => ctx.respond(format!(
            "Chờ {:.1} giây", cd.retry_after.as_secs_f64()
        )).await,
        other => Err(other),
    }
}

#[hybrid(cooldown = "1/day, per = user")]
async fn daily(ctx: Context) -> Result<()> {
    ctx.send("100 xu mẫu").await?;
    Ok(())
}

// Trong setup:
// bot.add_slash(status())?;
// bot.add_command(daily()).await?;
// bot.add_slash(daily_slash())?;
```

`#[slash]` sinh `status() -> SlashCommand`. `#[hybrid]` sinh cả `daily()` (prefix) và `daily_slash()` (slash), cùng logic và **chung một cooldown** sau khi đăng ký qua Bot (`add_command`/`add_slash` hoặc group/cog). Phải đăng ký cả hai. Gọi `!daily` sẽ tiêu lượt của `/daily` với cùng bucket key; user khác vẫn độc lập với per-user. Pool thuộc từng Bot, không chia sẻ toàn process. Constructor chưa đăng ký và escape hatch đăng ký trực tiếp vào `app_commands_mut()` không được tự liên kết; dùng API add của Bot để bảo đảm chia sẻ.

Một `Context` dùng cho lệnh, button, select và modal: `send`/`reply` gửi bình thường; `respond` và `send_ephemeral` trả riêng trong interaction, gửi bình thường trong prefix. `defer()` trì hoãn interaction rồi các lần gửi sau là followup. Initial response được chia sẻ/tuần tự hóa giữa các bản clone Context.

### Tham số slash có kiểu

```rust
#[slash(description = "Lặp lại tin nhắn")]
async fn echo(
    ctx: Context,
    #[param(describe = "Nội dung cần lặp lại", rename = "message")] text: String,
    #[param(describe = "Số lần lặp lại (mặc định 1)", min = 1, max = 5)] times: Option<i64>,
) -> Result<()> {
    ctx.send(vec![text; times.unwrap_or(1) as usize].join("\n")).await?;
    Ok(())
}
// bot.add_slash(echo())?;
// Discord: /echo message:hello times:3
```

| Kiểu Rust | Option Discord |
|---|---|
| `String` | String |
| `i64` | Integer |
| `f64` | Number |
| `bool` | Boolean |
| `User`, `Member` | User |
| `Channel`, `PartialChannel` | Channel |
| `Role` | Role |
| `Attachment` | Attachment |

- `Option<T>` không bắt buộc; thiếu thì `None`, **sai kiểu không bị nuốt thành `None`**. Các kiểu khác bắt buộc. Callback nhận đúng thứ tự chữ ký; sync xếp option bắt buộc trước option tùy chọn theo yêu cầu Discord.
- `#[param(describe = "...", rename = "...", min = ..., max = ...)]` đặt ngay trên tham số. `rename` đổi tên option trên Discord, không đổi biến Rust. Không khai báo description thì framework sinh mô tả mặc định. Metadata có trong `SlashCommand::options`, dùng chung cho guild/global sync của Bot lẫn `CommandTree`.
- `min`/`max` là khoảng đóng: Integer/Number giới hạn giá trị, String giới hạn số ký tự Unicode (không phải số byte). String dùng số nguyên `0..=6000` (`max >= 1`); Integer dùng giới hạn nguyên trong khoảng ±2^53, Number dùng số hữu hạn trong khoảng ±2^53. Macro báo lỗi kiểu không hỗ trợ, metadata sai hoặc tên trùng thay vì bỏ tham số.
- `Attachment` (kể cả `Option<Attachment>`) lấy trực tiếp từ `interaction.data.resolved.attachments`, không REST: callback đọc `id`, `filename`, `url`, `size`, `content_type: Option<String>`. Thiếu option tùy chọn trả `None`; có ID nhưng không có resolved entry là lỗi, không phải `None`.
- `User`, `Member`, `Role`, `PartialChannel` chỉ đọc `interaction.data.resolved`, không gọi REST. `Member` ghép user được chọn và guild hiện tại vào partial member. `PartialChannel` (import từ `discord::model`) giữ đúng dữ liệu kênh Discord gửi.
- **Giới hạn `Channel`:** kiểu có sẵn là enum chứa full channel, còn Discord chỉ gửi partial channel. Framework kiểm tra ID trong `resolved`, bổ sung từ guild cache (không REST), và trả lỗi rõ nếu cache không có; không bịa các trường full channel. Dùng `PartialChannel` nếu muốn không phụ thuộc cache. Giữ nguyên API `Channel` cũ.
- Payload thiếu/sai kiểu, entity không resolve được, option lạ/trùng hoặc ngoài min/max đi qua error handler theo lệnh → cog → global/mặc định. Dispatcher kiểm tra payload sau checks, trước before-invoke/cooldown; `SlashCommand::invoke` cũng prevalidate trước cooldown. Handler hợp lệ vẫn giữ hooks/cooldown cũ.
- Cùng hỗ trợ metadata/extraction trong slash độc lập, nhánh slash của hybrid và method cog. Nhánh prefix hybrid vẫn dùng converter prefix hiện tại (vì thế chỉ dùng các kiểu có converter prefix ở nhánh đó). Từ Phần 12 mục 15, hai nhánh đã đăng ký qua Bot dùng chung bucket cooldown.
- Choices tĩnh: `#[param(choices = ["a", "b"])]` cho `String`, hoặc `#[param(choices = [("Nhãn", "value")])]`, `[("Hai", 2i64)]`, `[("Một phần tư", 0.25f64)]` cho `String`/`i64`/`f64`. Chỉ literal (không hằng/biểu thức), đúng kiểu tham số, 1..=25 entries; nhãn và chuỗi giá trị dài 1..=100 ký tự. Số thực phải hữu hạn trong ±2^53. Với `f64`, viết `2.0`, không viết `2`. Không trộn choices và autocomplete trên cùng tham số, kể cả khi hai attribute đặt ngược thứ tự. Sai metadata báo lỗi macro; sync gửi choices đúng kiểu, dispatcher cũng từ chối giá trị ngoài danh sách.
- **Giới hạn có chủ đích:** choices tĩnh Integer chỉ nhận `i32::MIN..=i32::MAX` vì Serenity 0.12 nhận `i32` trong `CreateCommandOption::add_int_choice`. Macro từ chối ngoài khoảng, không ép/truncate `i64`. Tham số `i64`, min/max và autocomplete Integer vẫn giữ khoảng Discord ±2^53. API metadata thủ công có `string_choice`, `int_choice(i32)`, `number_choice`; như builder hiện tại, người dùng phải tự giữ đúng kiểu/giới hạn và không kết hợp autocomplete.
- Xem mục 4 cho slash group và mục 11 cho context menu và autocomplete. `#[derive(Choices)]` dành cho prefix, không nhầm với choices tĩnh ở trên. Demo `/echo` trong `full_bot.rs` dùng cả Attachment, choices và autocomplete f64 trên cùng lệnh; `/echo` của `dcr/test` thêm `file: Option<Attachment>`, nằm trong setup đăng ký đầy đủ hiện tại. Setup hiện có 17 application roots; xem mục sharding về cấu hình. Đã kiểm chứng compile/unit/payload, chưa test Discord live.

## 4. Nhóm lệnh

Prefix group đang hoạt động qua API đăng ký rõ ràng:

```rust
use discord::ext::commands::CommandGroup;

#[command]
async fn ids(ctx: Context, user: UserId) -> Result<()> {
    ctx.send(format!("User {user}")).await?;
    Ok(())
}

// let mut tools = CommandGroup::new("tools");
// tools.add_command(ids());
// bot.add_group(tools).await?;
// Người dùng: !tools ids @user
```

### Slash group (Phần 11, mục 2)

```rust
use discord::app_commands::SlashCommandGroup;

#[slash(name = "ping", description = "Trả lời từ group")]
async fn demo_ping(ctx: Context) -> Result<()> {
    ctx.send("Pong từ group!").await?;
    Ok(())
}

// Trong setup:
// let mut demo = SlashCommandGroup::new("demo", "Các lệnh demo");
// demo.add_command(demo_ping())?;
// bot.add_slash_group(demo)?;
// Discord: /demo ping
```

- Một group là một application command, chứa 1..=25 child `#[slash]` dạng SubCommand. Child dùng được toàn bộ typed arguments và `#[param(...)]` ở mục 3. Không cần đăng ký child riêng qua `bot.add_slash`; không dùng `#[group]` hoặc chồng nhiều macro để tạo slash group.
- Payload được route root → optional subgroup → leaf, bỏ các lớp SubCommandGroup/SubCommand hợp lệ, giữ nguyên resolved entity data và tên invocation đầy đủ (`demo ping`). Child chạy chính đường invoke slash hiện tại: global/cog/command checks → prevalidate → before hooks → cooldown → callback → after hooks, cùng command/cog/global error handlers. Thiếu child, nhiều node, sai loại node, child không tồn tại hoặc group sâu hơn giới hạn Discord đều báo lỗi; không bỏ qua payload thừa.
- `group.add_command(child)?` báo lỗi child trùng tên thay vì thay thế âm thầm; Bot/CommandTree báo `RegistrationError::DuplicateCommand` nếu group và standalone command dùng chung tên trong một scope. Group rỗng hoặc child cố ghi đè guild scope của group cũng bị từ chối.
- `SlashCommandGroup::new(...).guild_id(guild_id)` tạo group riêng cho guild; scope do parent quyết định. `CommandTree::sync(http, Some(guild))` sync những registration riêng của guild, còn `None` sync global (đều bao gồm groups). `Bot::guild_sync(guild)` chuyển bộ global sang dev guild, **gộp** với group/command riêng của guild rồi gọi `set_commands` đúng một lần cho scope đó; không xóa `/echo` hoặc demo global khi sync group riêng. Tên global và guild trùng trong dev projection báo lỗi trước mọi HTTP request; ngoài projection, guild registration được ưu tiên như một top-level command hoàn chỉnh.
- `.cooldown(cooldown)` trên group là **bucket fallback dùng chung** cho child chưa có cooldown riêng. Child có cooldown thì dùng bucket riêng của child, không trừ thêm bucket group. Check/prevalidation/before hook lỗi không tiêu cooldown; không reset/refund bucket. Group cooldown trước đây chỉ có field chưa chạy; đây là ngữ nghĩa được triển khai rõ ràng ở mục 2.
- Hỗ trợ direct child và một SubCommandGroup level (root → subgroup → leaf), xem Phần 15 cho registration và contexts. Group chạy trong bot và được kiểm chứng offline; chưa tuyên bố đã thử Discord live.

## 5. Checks, cooldown và hooks

```rust
use discord::ext::commands::checks::prelude as checks;

#[command(check = checks::guild_only(), cooldown = "1/5, per = user")]
async fn limited(ctx: Context) -> Result<()> {
    ctx.send("OK").await?;
    Ok(())
}

async fn bot_check(ctx: Context) -> Result<()> {
    if ctx.author().bot { return Err(Error::other("Không nhận lệnh từ bot")); }
    Ok(())
}
async fn before(ctx: Context) -> Result<()> {
    eprintln!("Bắt đầu {}", ctx.command_name());
    Ok(())
}
async fn after(ctx: Context, result: Result<()>) -> Result<()> {
    eprintln!("Xong {}: {}", ctx.command_name(), result.is_ok());
    Ok(())
}
// let bot = Bot::new("!").bot_check(bot_check)
//     .before_invoke(before).after_invoke(after);
```

- Global check: `.bot_check(async_fn)` có chữ ký `Context -> Result<()>`. `.add_check(BoxedCheck)` vẫn được giữ.
- Built-in prefix checks: `owner_only()`, `guild_only()`, `dm_only()`, `has_permission(Permissions::...)`. Import `checks::prelude`, không phải `checks::checks`.
- `check = checks::guild_only()` dùng boxed prefix check; macro tự bọc thành `AppCheck` cho slash và nhánh slash của hybrid, nên cùng check áp dụng cho cả hai nhánh.
- Với boxed `AppCheck` có sẵn từ `app_commands::checks::prelude`, dùng `app_check = app_checks::guild_only()` trên slash/hybrid; thuộc tính này chỉ áp dụng nhánh slash.
- Check tùy chỉnh trên thuộc tính dạng tên hàm (`check = predicate`) nhận `&Context` và trả `bool`; khác `.bot_check(...)` ở trên. Biểu thức gọi (`check = checks::guild_only()`) trả boxed check.
- Chưa có các helper `has_role`, `has_any_role`, `bot_has_permission`, `is_nsfw`, `any_of` trong code hiện tại.
- Cooldown dùng chung cơ chế cho prefix/slash/hybrid, bucket `user` (mặc định), `channel`, `guild`, `global`. Ví dụ được kiểm chứng: `"1/5, per = user"`, `"1/day, per = user"`.
- Thứ tự dispatcher: global checks → cog check → command checks → global before → cog before → cooldown → callback → cog after → global after.
- Check hoặc before hook thất bại không tiêu cooldown. Cooldown được kiểm tra/tiêu ngay trước callback; lỗi trong callback không hoàn lượt. After hooks chỉ chạy khi callback đã được gọi, kể cả callback trả lỗi; hiện kết quả lỗi của after hook không thay thế kết quả callback.

## 6. Cog có state, hook và listener

```rust
use discord::gateway::EventContext;
use discord::model::GuildChannel;

#[derive(Default)]
struct Utility;

#[cog]
impl Utility {
    #[command]
    async fn hello(&self, ctx: Context) -> Result<()> {
        ctx.send("Hello từ cog").await?;
        Ok(())
    }

    async fn cog_check(&self, ctx: &Context) -> Result<()> {
        if ctx.guild_id().is_none() { return Err(Error::other("Chỉ trong server")); }
        Ok(())
    }
    async fn cog_before_invoke(&self, _ctx: &Context) -> Result<()> { Ok(()) }
    async fn cog_after_invoke(&self, _ctx: &Context, _result: Result<()>) -> Result<()> { Ok(()) }
    async fn cog_error(&self, _ctx: &Context, error: Error) -> Result<()> { Err(error) }

    #[listener]
    async fn on_thread_create(&self, _ctx: EventContext, thread: GuildChannel) {
        eprintln!("Thread {}", thread.id);
    }
}
// bot.add_cog(Utility).await?;
```

`bot.remove_cog("Utility").await?` calls the cog's optional
`async fn on_unload(&self)` before removing its commands (including aliases),
listeners, and application commands. `on_unload` can return `Result<()>`;
if it fails, the cog stays registered. Call removal before `run`; the next
application-command sync reflects the new registry. Duplicate cog names
return an error. Use `app_commands_mut().add_group_command(...)` to register
a cog-owned slash child under an existing group without claiming the group.


Không cần `Clone` trên cog có `AtomicUsize`: macro giữ state bằng `Arc<Self>`. Cog hooks gắn vào cả prefix, slash và hai nhánh hybrid. Listener được đăng ký riêng, không thay listener khác. `remove_cog` tháo lệnh/listener thuộc cog sau khi hook unload thành công; đây chưa phải hot-reload extension.

## 7. Error handler

Ưu tiên: per-command `error = handler` → `cog_error` → `.on_error(handler)` → thông báo mặc định. Handler trả `Ok(())` nghĩa là đã xử lý; trả lỗi để thử cấp tiếp theo. Handler toàn cục nhận `(Context, Error)`; cog handler nhận `&self` rồi Context/Error theo chữ ký được macro hỗ trợ. `Error::Cooldown` chứa `retry_after`; không có variant `CommandError::Cooldown` riêng trong enum hiện tại.

```rust
async fn error_handler(ctx: Context, error: Error) -> Result<()> {
    match error {
        Error::Check(_) => ctx.respond("Bạn không dùng được lệnh này.").await,
        other => Err(other),
    }
}
// let bot = Bot::new("!").on_error(error_handler);
```

Không có cơ chế tự đăng ký error/before/after hook chỉ vì đặt attribute lên hàm. Dùng các method trên Bot; `#[on_error]` hiện là marker giữ hàm.

## 8. Events

Gateway event dùng `discord::gateway::EventContext`, **không phải command `Context`**. `EventContext` hiện là alias cho context gateway Serenity. Các payload/ID được re-export trong `discord::model`. Trong event, gửi qua `message.channel_id.say(&ctx.http, "...").await`; không dùng `ctx.send()` của command Context.

```rust
use discord::gateway::EventContext;
use discord::model::{GuildMemberUpdateEvent, Ready};

#[event]
async fn on_ready(_ctx: EventContext, ready: Ready) {
    println!("Đăng nhập: {}", ready.user.name);
}
#[event]
async fn on_member_update(
    _ctx: EventContext, _old: Option<Member>, _new: Option<Member>,
    event: GuildMemberUpdateEvent,
) {
    println!("Cập nhật {}", event.user.id);
}
// let mut bot = Bot::new("!").event_handler(on_ready());
// bot.add_listener(on_member_update());
```

`.event_handler(...)` đặt handler chính; `.add_listener(...)` thêm handler mà không thay handler đã đăng ký. Có thể dùng cùng các tên sau trong `#[event]` và `#[listener]` trong cog. Bảng ghi các payload sau `EventContext` (và sau `&self` với cog):

| Event | Payload đầy đủ |
|---|---|
| `on_ready` | `Ready` |
| `on_message` | `Message` |
| `on_message_edit` | `Option<Message>, Option<Message>, MessageUpdateEvent` |
| `on_message_delete` | `ChannelId, MessageId, Option<GuildId>` |
| `on_reaction_add`, `on_reaction_remove` | `Reaction` |
| `on_guild_join` | `Guild, Option<bool>` |
| `on_guild_remove` | `UnavailableGuild, Option<Guild>` |
| `on_member_join` | `Member` |
| `on_member_remove` | `GuildId, User, Option<Member>` |
| `on_member_update` | `Option<Member>, Option<Member>, GuildMemberUpdateEvent` |
| `on_thread_create` | `GuildChannel` |
| `on_thread_delete` | `PartialGuildChannel, Option<GuildChannel>` |
| `on_guild_role_create` | `Role` |
| `on_guild_role_delete` | `GuildId, RoleId, Option<Role>` |
| `on_invite_create` | `InviteCreateEvent` |
| `on_invite_delete` | `InviteDeleteEvent` |

Một số dạng rút gọn có sẵn; `full_bot.rs` là ví dụ biên dịch. Payload tùy chọn phụ thuộc cache. Member-update dạng `(old: Member, new: Member)` chỉ gọi khi đủ dữ liệu cache. Serenity có thể phát thread-create khi bot vừa biết/join thread, không hoàn toàn đồng nhất sự kiện Python; các payload xóa thiếu cache vẫn giữ ID thay vì dựng giả object đã mất.

## 9. View, button, select và persistent view

```rust
struct Confirm { value: Option<bool> }

#[view(timeout = 60)]
impl Confirm {
    #[button(label = "Có", style = success)]
    async fn yes(&mut self, ctx: Context) -> Result<()> {
        self.value = Some(true);
        ctx.respond("Đã chọn Có").await?;
        ctx.stop_view();
        Ok(())
    }
}

#[command]
async fn ask(ctx: Context) -> Result<()> {
    let handle = ctx.send_view("Bạn đồng ý?", Confirm { value: None }).await?;
    handle.wait().await;
    let value = handle.lock().await.value;
    ctx.send(format!("Kết quả: {value:?}")).await?;
    Ok(())
}
```

View đi **theo value**, không `&mut view`. `ViewHandle` có `wait()`, `lock()`, `stop()`, `is_stopped()`. Timeout gỡ components và gọi `on_timeout` nếu có. `ctx.stop_view()` dừng view hiện tại; `ctx.defer_update()` acknowledge component. `ctx.edit(content, self).await?` trong view callback cập nhật tin nhắn nguồn và components.

Persistent view:

```rust
#[derive(Default)]
struct HelpPanel;
#[view(persistent)]
impl HelpPanel {
    #[select(placeholder = "Chọn", options = [("Voice", "voice"), ("Help", "help")])]
    async fn topic(&mut self, ctx: Context, values: Vec<String>) -> Result<()> {
        ctx.respond(format!("Chọn: {values:?}")).await
    }
}
// bot.add_persistent_view::<HelpPanel>().await; // mỗi lần startup
// ctx.send_view("Hướng dẫn", HelpPanel).await?;
```

Persistent IDs ổn định cho phép khôi phục dispatcher sau restart; **không** lưu state Rust tùy ý xuống đĩa. Cần `Default`; mỗi message có instance riêng. Không đổi tên view/method đã gửi nếu vẫn muốn nhận ID cũ.

### Dynamic custom IDs (Phần 14)

```rust
use discord::ui::{DynamicItem, DynamicMatch};

async fn register_dynamic(bot: &mut Bot) -> Result<()> {
    bot.add_dynamic_item(DynamicItem::new(
        r"^part14:(?<user>[0-9]+):(?<count>[0-9]+)$",
        |ctx: Context, captures: DynamicMatch| async move {
            let owner = captures.name("user")
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| Error::other("Invalid button owner"))?;
            if owner != ctx.author().id.get() {
                return ctx.respond("This button belongs to another user.").await;
            }
            let count = captures.name("count")
                .ok_or_else(|| Error::other("Missing count"))?;
            ctx.respond(format!("Count: {count}")).await
        },
    )?).await;
    Ok(())
}
```

Đăng ký một lần khi startup. `DynamicItem::new(pattern, callback)` kiểm tra
pattern Rust `regex` và tự anchor để khớp toàn `custom_id`; không hỗ trợ
lookaround/backreference. `DynamicMatch` sở hữu captures nên dùng được qua
await: `name("user")`, `get(1)`, `get(0)` cho toàn ID và `custom_id()`.
Capture thiếu/optional trả `None`.

Static live/persistent view có ưu tiên trước; sau đó **pattern dynamic đăng ký
đầu tiên khớp** thắng. Đặt pattern cụ thể trước pattern rộng chồng lấn.
Cách đăng ký static vẫn dùng được. Dynamic handler không có timeout view,
tồn tại trong runtime bot, cần đăng ký lại sau restart và không tự lưu state.
ID không đáng tin: kiểm quyền user/guild/action trong callback; regex khớp
không chứng minh quyền sở hữu. `!dynamic-demo` gửi `part14:<author>:1`, tác giả
xem count đã capture, người khác bị từ chối; `!components-v2` dùng count `2`
trong container.

### Components V2 (Phần 14)

```rust
use discord::ui::components_v2::{
    ActionRow, ComponentsV2, Container, FileDisplay, MediaGallery,
    MediaGalleryItem, Section, Separator, TextDisplay, Thumbnail,
};
use discord::ui::Button;

async fn send_layout(ctx: Context) -> Result<()> {
    let custom_id = format!("part14:{}:2", ctx.author().id);
    let layout = ComponentsV2::new()
        .component(Container::new()
            .accent_color(Color::GREEN)
            .component(TextDisplay::new("# Components V2"))
            .component(Section::new(Thumbnail::new(
                "https://cdn.discordapp.com/embed/avatars/0.png",
            )).text("Section with a thumbnail accessory"))
            .component(Separator::new())
            .component(MediaGallery::new().item(MediaGalleryItem::new(
                "https://cdn.discordapp.com/embed/avatars/1.png",
            ).description("Gallery image")))
            .component(ActionRow::new().button(Button::new(custom_id).label("Count 2"))))
        .component(FileDisplay::new("part14.txt"))
        .attachment(b"Components V2 demo".to_vec(), "part14.txt");
    let receipt = ctx.send_components_v2(layout).await?;
    println!("V2 message {} in {}", receipt.id, receipt.channel_id);
    Ok(())
}
```

Builders bao phủ container, section với accessory button/thumbnail, text
display, thumbnail, media gallery/item, separator, file display và action row
chứa button. Đặt nội dung vào `TextDisplay`; payload bật flag V2.
`FileDisplay::new("part14.txt")` tham chiếu `attachment://part14.txt`; dùng
`.attachment(bytes, "part14.txt")` để upload file tương ứng từ bộ nhớ.

`Context::send_components_v2` gửi **tin nhắn công khai trong channel**, kể cả
trong interaction callback; callback vẫn cần acknowledge interaction riêng.
Trả `ComponentsV2Message` có `id`, `channel_id`, JSON `raw`. Kiểu
`Message.components` của Serenity 0.12.5 bỏ qua layout V2; xem raw receipt.
Component interactions vẫn route tới dynamic handler. Chưa có edit V2,
state/timeout view tự động hoặc toàn bộ layout parity Python trong API này.

`!components-v2` gửi đủ các display blocks trên, file text tạo trong bộ nhớ
và dynamic button trong container. Compile không chứng minh Discord render
đúng; nghiệm thu theo checklist live cuối đợt.

## 10. Modal

```rust
#[modal(title = "Góp ý")]
struct Feedback {
    #[input(label = "Nội dung", style = paragraph, max = 1000, required)]
    body: String,
}
#[modal]
impl Feedback {
    async fn on_submit(self, ctx: Context) -> Result<()> {
        ctx.respond(format!("Đã nhận: {}", self.body)).await
    }
}
#[slash]
async fn feedback(ctx: Context) -> Result<()> {
    ctx.open_modal::<Feedback>().await
}
// bot.add_slash(feedback())?;
```

Mở modal từ slash hoặc component chưa trả initial response; không mở trực tiếp từ prefix, modal-submit, hoặc sau `defer`/response. `open_modal` trả về sau khi mở; framework xử lý submit riêng, giới hạn đúng người mở và dọn registration khi hết hạn. Không có `send_modal`/`#[modal_handler]` trong API này.

## 11. Context menu và autocomplete

```rust
#[context_menu(name = "User info", kind = user)]
async fn user_info(ctx: Context) -> Result<()> {
    let user = ctx.target_user().ok_or_else(|| Error::other("Missing user target"))?;
    ctx.respond(format!("{} ({})", user.name, user.id)).await
}
// bot.add_context_menu(user_info())?;
```

Chọn Apps → User info trên người dùng. `kind = message` dùng với `ctx.target_message()` trên tin nhắn. Hai loại menu sync theo loại riêng, không có mô tả hoặc tham số. `respond` trả ephemeral.

### Autocomplete cho tham số slash

```rust
async fn pick_fruit(_ctx: Context, partial: String) -> Vec<(String, String)> {
    let prefix = partial.to_lowercase();
    ["apple", "banana", "cherry"]
        .into_iter()
        .filter(|fruit| fruit.starts_with(&prefix))
        .map(|fruit| (fruit.to_owned(), fruit.to_owned()))
        .collect()
}

#[slash(description = "Pick a fruit with autocomplete")]
async fn pick(ctx: Context, #[autocomplete = pick_fruit] fruit: String) -> Result<()> {
    ctx.send(format!("You picked {fruit}.")).await?;
    Ok(())
}
// bot.add_slash(pick())?;
```

Gắn `#[autocomplete = provider]` lên tham số `String`, `i64` hoặc `f64` (kể cả `Option<T>`). Hàm async nhận `(Context, String)`; đối số thứ hai luôn là chuỗi đang gõ, kể cả `"-"` hay `"-1."` cho số. Provider trả cặp `(nhãn, giá trị)` trong `Vec<(String, String)>`, `Vec<(String, i64)>` hoặc `Vec<(String, f64)>` tương ứng; dùng `Result<Vec<...>>` của framework nếu có thể lỗi. Ví dụ provider Number trả `vec![("Quarter".into(), 0.25_f64)]`: phản hồi giữ nguyên phần thập phân, không cast sang số nguyên. Number lọc NaN/±infinity, số ngoài ±2^53 và ngoài min/max; `0.0` và `-0.0` tính là cùng giá trị.

Dùng được trên slash độc lập, nhánh slash của hybrid và subcommand. Nếu tham số dùng `#[param(rename = "...")]`, framework tìm option theo tên đã sync. Gợi ý chạy riêng, không chạy callback/checks/hooks/cooldown của lệnh và không đòi các tham số bắt buộc khác đã nhập. Nếu lựa chọn cần kiểm tra quyền, hãy kiểm tra ngay trong provider để tránh lộ dữ liệu. Provider chỉ trả gợi ý, không gửi tin nhắn hay defer, và nên hoàn tất trong thời hạn phản hồi của Discord.

Framework bỏ lựa chọn sai kiểu, vượt giới hạn hoặc trùng giá trị và trả tối đa 25 lựa chọn hợp lệ theo thứ tự provider. Provider lỗi/panic hoặc request không hợp lệ trả danh sách rỗng.

## 12. Background tasks

Dùng `#[r#loop(seconds = 60)]`, `#[r#loop(minutes = 5)]` hoặc `#[r#loop(hours = 1)]` trên `async fn` nhận một `Arc<BotState>` và trả `Result<()>`. Vì `loop` là từ khóa Rust, tên macro phải viết raw identifier `r#loop`; chỉ chọn đúng một đơn vị và giá trị phải là literal số dương hữu hạn.

```rust
use std::sync::Arc;

#[r#loop(minutes = 5)]
async fn reminder(_state: Arc<BotState>) -> Result<()> {
    Ok(())
}

fn register_tasks(bot: &mut Bot) -> Result<()> {
    bot.add_task(reminder()?)?;
    Ok(())
}
```

Task bắt đầu một lần sau `Ready`, không nhân đôi khi reconnect. Interval
chạy ngay rồi đợi từ cuối vòng; `change_interval(Duration)` tính lại cả lần
đợi đang diễn ra. `#[r#loop(time = "07:00")]` chờ tới 07:00 UTC mỗi ngày
và không nhận `change_interval`.

Thêm `before_loop = before`, `after_loop = after`, `error = on_error` vào
macro. Hai hook vòng đời là `async fn(Arc<BotState>) -> Result<()>`; error
handler là `async fn(Arc<BotState>, Error)` và thay log mặc định. Lỗi vòng
thường không dừng loop; `add_exception_type(fn(&Error) -> bool)` đưa lỗi
khớp vào retry sau backoff 1–60 giây thay vì gọi handler. Có thể remove/clear
các predicate. `count()` đếm lần callback đã trả về (kể cả lỗi), `failed()`
phản ánh kết quả gần nhất; cả hai reset khi start. `next_iteration()` là
mốc monotonic khi đang đợi; `is_running()` bao gồm cả cleanup.

`stop().await` không chạy vòng mới nhưng chờ callback hiện tại; `cancel().await`
huỷ callback đang đợi. Cả hai chạy `after_loop`; gọi từ callback chỉ gửi tín
hiệu để không tự chờ. Bot shutdown cũng cancel. Cleanup bất đồng bộ chưa
hoàn thành sẽ giữ task ở trạng thái đang chạy.

### Danh sách giờ cố định và múi giờ (Phần 14)

```rust
#[r#loop(times = ["07:00", "18:00", "07:00"], timezone = "Asia/Ho_Chi_Minh")]
async fn scheduled(_state: Arc<BotState>) -> Result<()> {
    // Gửi nhắc nhở hoặc thực hiện công việc theo lịch ở đây.
    Ok(())
}
// bot.add_task(scheduled()?)?;
```

`times` nhận danh sách `HH:MM` không rỗng; `timezone` là tên IANA, mặc định
`"UTC"`. Cũng dùng được `time = "07:00", timezone = "America/New_York"`.
Giờ không hợp lệ/múi giờ không tồn tại trả lỗi khi tạo task; không ghép múi giờ
với interval. Danh sách được sắp xếp, giờ trùng chỉ chạy một lần. Lần đầu đợi
giờ tương lai; ngày và qua nửa đêm tính theo múi giờ đã chọn.
Quy tắc DST: giờ địa phương không tồn tại được bỏ qua trong ngày đó; giờ lặp
chỉ chạy ở lần xuất hiện đầu, kể cả khi khởi động giữa hai lần xuất hiện.
Slot đã lỡ trong callback hoặc khi bot tắt được bỏ qua; retry vẫn dùng backoff
hiện có. Mỗi lần đợi tính một deadline monotonic từ wall clock lúc bắt đầu
đợi, giống lịch UTC cũ.

Cấu hình động bằng `TaskLoop::at_times(name, &["07:00", "18:00"], "UTC", callback)`.
`next_scheduled_time(SystemTime)` xem trước giờ cố định kế tiếp (`None` cho
interval); `next_iteration()` vẫn là deadline monotonic đang đợi, kể cả retry.
Lịch cố định từ chối `change_interval`.

Demo đăng ký lịch khi khởi động. `!task-times [status|start|stop]` điều khiển
và in giờ kế tiếp/số lần callback; callback theo lịch ghi vào console. Khi
đã stop, preview vẫn là giờ của lịch, không phải deadline worker đang chạy.
Compile/unit test không chứng minh chạy live trên Discord.

## Webhook helper (không cần bot/gateway)

`Webhook` có trong prelude. Hai constructor **đồng bộ**, chỉ kiểm tra cục bộ,
không fetch metadata hay xác thực token qua mạng:

```rust
async fn webhook_example(secret_url: &str) -> Result<()> {
    let hook = Webhook::from_url(secret_url)?
        .username("Notifier")
        .avatar_url("https://example.com/avatar.png");
    // Hoặc: Webhook::from_id_token(123456789_u64, secret_token)?;
    let message = hook.send("Hello").await?;
    hook.edit(message.id, Embed::new().title("Updated")).await?;
    hook.delete(message.id).await?;
    Ok(())
}
```

`send` nhận cùng `IntoSend` như Context (`&str`, `String`, `Embed`) và trả
`Message`; username/avatar là defaults cho send, không áp dụng edit. `edit` thay
nội dung và xóa kiểu nội dung cũ (text/embeds). `delete` xóa **message**, không
xóa webhook. HTTP Serenity dùng webhook token, không dùng bot token.

URL chỉ nhận HTTPS với host chính xác `discord.com`, `discordapp.com`,
`canary.discord.com`, `ptb.discord.com`; path `/api/webhooks/{id}/{token}` hoặc
`/api/v10/webhooks/{id}/{token}`. Không nhận port, userinfo, query, fragment,
extra path; ID dương, token ASCII chữ/số/`_`/`-` không rỗng. Cú pháp hợp lệ
không đảm bảo credential còn hiệu lực. Debug che credential; lỗi request dùng
`Error` chung với chi tiết upstream bị lược bỏ để tránh lộ URL/token. Không log
URL/token. Chưa hỗ trợ thread, file upload hoặc quản lý webhook. Demo full_bot
chỉ compile, không tự gọi webhook; không có kiểm chứng live trong phiên này.

## Guild moderation trong Context

Các helper chỉ dùng trong guild; DM trả lỗi trước request. Đây là wrapper REST,
**không tự cấp quyền cho người gọi command**: command phải kiểm tra invoker
(`ctx.author_has_permission(...)` hoặc check macro) và bot cũng cần quyền Discord.
Demo `moderation_example` trong full_bot chỉ compile, không là command/không tự
chạy; demo còn kiểm tra invoker trước bất kỳ tác vụ nào.

```rust
async fn moderation_example(ctx: Context, user_id: UserId) -> Result<()> {
    // Chỉ gọi sau khi đã kiểm tra quyền invoker trong command của bạn.
    ctx.timeout_member(user_id, Duration::from_secs(60)).await?;
    ctx.remove_timeout(user_id).await?;
    let deleted = ctx.purge(25).await?;
    let thread = ctx.create_thread("Discussion").await?;
    Ok(())
}
```

- `timeout_member(UserId, Duration) -> Result<()>`: duration dương, tối đa đúng
  28 ngày; 0 và lớn hơn giới hạn trả lỗi cục bộ (dùng remove_timeout để xóa).
  Duration dưới millisecond được làm tròn lên 1ms; arithmetic/timestamp checked.
  Bot cần **MODERATE_MEMBERS**, đúng role hierarchy; Discord có thể từ chối
  owner/admin/target không hợp lệ. `remove_timeout(UserId) -> Result<()>` gửi
  `communication_disabled_until: null`.
- `purge(usize) -> Result<usize>` lấy tối đa limit message mới nhất ở kênh hiện
  tại theo trang tối đa 100; limit 0 không request. Bot cần **VIEW_CHANNEL**,
  **READ_MESSAGE_HISTORY**, **MANAGE_MESSAGES**. Bulk chỉ 2..=100 ID đủ mới;
  singleton và tin >=14 ngày xóa riêng. Có margin 1 phút trước mốc 14 ngày để
  tránh request in-flight vượt mốc (tin sát mốc cũng xóa riêng). Không có filter
  hay tự loại pinned/bot/user messages; limit lớn có thể nhiều request/rate limit.
  Chỉ tăng count sau request delete thành công. Single count theo request thành
  công; bulk count là số ID **được Discord chấp nhận**, vì bulk API không trả
  trạng thái từng message (message đã bị xóa đồng thời có thể vẫn nằm trong count).
  Dừng ngay lỗi đầu tiên và trả Err; các delete đã thành công trước đó không được
  rollback, không có partial count trong Err. Trạng thái kênh có thể thay đổi khi
  đang phân trang/xóa; clock/network delay có thể khiến request bulk bị từ chối.
- `create_thread(name) -> Result<GuildChannel>` tạo **public thread** trực tiếp
  từ kênh hiện tại, không từ message, không tạo private thread. Tên 1..=100
  Unicode characters, không được chỉ whitespace. Bot cần **CREATE_PUBLIC_THREADS**
  (và VIEW_CHANNEL/SEND_MESSAGES_IN_THREADS để sử dụng). Parent phải hỗ trợ public
  thread; forum/media/thread parent cần API khác nên Discord sẽ từ chối.
- HTTP **403** được đổi thành `Error::Check(BotMissingPermission)` với permission
  và gợi ý hierarchy/parent tương ứng; các lỗi API khác giữ `Error::Api` chung.
  Chưa kiểm chứng live moderation; không gọi API thật trong unit test.

## 13. Voice qua Songbird

Voice là opt-in trên **Bot**: `Bot::new("!").voice(true)`. Mặc định không khởi tạo manager, không đăng ký Songbird vào client và không thêm intent. Khi bật, framework thêm `GUILD_VOICE_STATES` lúc startup dù `.intents(...)` đặt trước hay sau `.voice(true)`; Serenity chuyển tiếp voice events cho Songbird.

```rust
#[command]
async fn join(ctx: Context) -> Result<()> {
    let channel = ctx.author_voice_channel().await
        .ok_or_else(|| Error::other("Bạn chưa vào kênh thoại"))?;
    let _call = ctx.join_voice().await?;
    ctx.send(format!("Đã vào kênh {channel}")).await?;
    Ok(())
}
#[command]
async fn leave(ctx: Context) -> Result<()> {
    ctx.leave_voice().await?;
    ctx.send("Đã rời kênh thoại").await?;
    Ok(())
}
// let bot = Bot::new("!").voice(true);
```

- `ctx.author_voice_channel().await -> Option<ChannelId>` tra voice state trong cache guild; `None` nếu DM, chưa vào kênh hoặc thiếu cache.
- `ctx.join_voice().await -> Result<VoiceCall>` join kênh người gọi, lỗi rõ nếu chưa ở kênh/voice bị tắt.
- `ctx.leave_voice().await -> Result<()>` rời voice của guild.
- `bot.join_voice(guild_id, channel_id).await -> Result<VoiceCall>` và `bot.leave_voice(guild_id).await` dùng khi chỉ định trực tiếp. Gọi sau khi gateway ready; `run(&self, token)` cho phép giữ `Arc<Bot>` cho tác vụ khác. Không await join trước khi gateway chạy vì chưa có shard để hoàn tất handshake.
- `VoiceCall::leave().await`, `move_to(channel_id).await`, `stop().await` là wrapper quanh Songbird; stop dừng audio nhưng không disconnect. `leave` giải phóng call của guild.
- Escape hatches: `discord::serenity` và `discord::songbird`; API VoiceCall không lộ kiểu Songbird.

Voice dùng Songbird **0.6.1** và Symphonia cho file cục bộ. Đặt `DISCORD_VOICE_DEBUG=1` để bật chẩn đoán vị trí/trạng thái; lỗi giải mã vẫn được báo khi tắt debug. `enqueue_file(path).await?` trả `0` nếu phát ngay, `1` nếu đứng đầu danh sách chờ; giải mã diễn ra sau đó. `now_playing()` xem bài hiện tại, `queue()` xem các đường dẫn chờ theo thứ tự, `skip()` chuyển bài, và `clear_queue()` chỉ bỏ các bài chờ. `play_file()` vẫn phát thay thế và xóa các bài chờ. `stop()` và `leave()` dọn cả hàng đợi. Dùng `ctx.voice_call()?` để điều khiển mà không join/move. Bot test có `!play`, `!queue`, `!skip`, `!stop`, `!join` và `!leave`.

`pause().await?`, `resume().await?` và `set_volume(level).await?` áp dụng cho bài hiện tại; không tác động khi không có bài. `is_paused().await` phản ánh yêu cầu pause đã gửi chứ không phải trạng thái xác nhận từ mixer; trả `false` khi rảnh. Bài mới luôn tự phát với mức `1.0`. Mức âm lượng phải hữu hạn và trong `0.0..=2.0` (`0.0` tắt tiếng, trên `1.0` có thể méo tiếng). Bot test có `!pause` và `!resume`.

`#[event]` và `#[listener]` nhận `on_voice_state_update(ctx: EventContext, old: Option<VoiceState>, new: VoiceState)` với `VoiceState` từ `discord::model`. `old` có thể thiếu vì cache; `new.channel_id == None` khi rời kênh. Bot test chờ 30 giây khi chỉ còn bot trong kênh, hủy nếu người dùng quay lại, và không tự rời nếu chưa phân loại được người trong kênh. `VoiceCall::from_event(&ctx, guild_id).await` lấy call có sẵn cho listener mà không join. **Chưa test live Discord.**

### Streaming và audio receive (Phần 14)

```rust
use discord::voice::{AudioSource, VoiceFrame};

async fn queue_reader(call: &VoiceCall, reader: impl std::io::Read + Send + Sync + 'static) -> Result<()> {
    let position = call.enqueue_source(AudioSource::reader("radio", reader)).await?;
    // play_source(source) phát thay thế và xóa hàng đợi như play_file.
    let _current = call.now_playing_source().await;
    let _waiting = call.queue_sources().await;
    Ok(())
}

async fn receive(call: &VoiceCall) -> Result<()> {
    let (tx, mut frames) = tokio::sync::mpsc::channel::<VoiceFrame>(64);
    tokio::spawn(async move {
        while let Some(frame) = frames.recv().await {
            println!("speaker={:?}, ssrc={}, samples={}", frame.user_id, frame.ssrc, frame.samples.len());
        }
    });
    call.set_audio_receive(move |frame| { let _ = tx.try_send(frame); }).await?;
    // call.disable_audio_receive().await?; // không dừng playback
    Ok(())
}
```

`AudioSource::file(path)` hoặc `AudioSource::reader(label, reader)` là input
có ownership, dùng một lần. Reader cấp **encoded audio** (ví dụ WAV/MP3 mà
Symphonia đọc không cần seek), không phải PCM trần. Không tạo file tạm hoặc đọc
hết vào RAM. Constructor không đọc; Songbird probe/decode khi đến lượt. EOF là
kết thúc thật; caller phải giới hạn blocking I/O trong reader vì framework không
thể hủy một `Read` bị block vô hạn. Label chỉ để hiển thị/log. Stream và file
cùng FIFO, token guard, pause/resume/volume/skip/error/stop/leave của Phần 12.
`queue()` và `now_playing()` giữ kiểu cũ, chỉ trả file; dùng
`queue_sources()`/`now_playing_source()` với `VoiceSource::{File,Stream}` để xem
cả stream, phân biệt stream đang chạy với queue rỗng. Clear/stop/leave drop
reader chưa phát. Lỗi decoder được log rồi chuyển bài như file.

Receive cần `.voice(true)` và call có sẵn. `set_audio_receive` đăng ký/thay callback
của guild; `is_receiving_audio` cho biết có callback, không đảm bảo có packet.
Songbird **0.6.1** bật feature receive, chỉ bật `DecodeMode::Decode` khi đăng ký;
disable trở về decrypt, giữ playback và global handlers khác. `VoiceFrame` chứa
guild, SSRC, `Option<UserId>`, owned `Vec<i16>`, 48 kHz stereo interleaved native
endian. Tick thường 20 ms sau jitter buffer; mất packet có thể có concealment.
Frame rỗng/chưa decode bị bỏ. Identity theo speaking update, xóa khi disconnect/
đổi kết nối; join giữa lúc người khác đang nói có thể chưa biết UserId. Không
gán ID giả. Không trộn các speaker; không hứa thời gian đến packet, lossless
recording, transcript hay đầy đủ voice-state/player parity Python.

Callback chạy trên event task Songbird, phải ngắn; dùng bounded channel cho I/O.
Disable/leave chặn delivery mới, callback đang chạy có thể kết thúc. Reconnect/
move giữ registration, reset mapping; restart/rejoin sau leave phải đăng ký lại.
Giải mã/transport/DAVE tuân theo Songbird, không tự workaround packet không giải
mã được. Chưa kiểm thử live. Demo `!stream-demo` tạo WAV tone 440 Hz ba giây theo
nhu cầu rồi enqueue (không file); `!queue` thấy cả stream. Demo
`!receive-demo [on|off|status]` log telemetry riêng mỗi SSRC bằng bounded worker,
không lưu PCM; quá tải có thể bỏ telemetry.

## 14. Kiểm chứng không token

Từ root workspace:

```sh
cargo check --all-targets
cargo test
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

Chạy bot mẫu khi có token trong môi trường (không ghi token vào source/log):

```sh
cargo run -p discord --example full_bot
```

Có thể đặt `DISCORD_GUILD_ID` để sync vào server dev. Test kiểm tra logic/đăng ký/biên dịch, không chứng minh Discord chấp nhận payload, quyền/intents đủ, UI thực sự hiện hay bot đã join voice.

## Presence

```rust
fn presence_bot() -> Bot {
    Bot::new("!")
        .activity(Activity::listening("!help"))
        .status(Status::Online)
}
```

Trong command, gọi `ctx.set_activity(Activity::playing("Demo"))?`,
`ctx.set_status(Status::Idle)?`, `ctx.set_presence(None, Status::Online)?`
hoặc `ctx.clear_activity()?`. Startup gửi presence trong IDENTIFY. Đổi lúc
chạy chỉ áp dụng shard của sự kiện; Serenity không trả xác nhận gateway.
Streaming chỉ chấp nhận HTTPS Twitch/YouTube theo danh sách host đã kiểm tra.

## Gửi file và reaction

Với prefix hoặc slash `Context`, `ctx.send_file(path).await?` gửi một file; `ctx.send_with_files("caption", [path_a, path_b]).await?` gửi nội dung cùng nhiều file. Tên upload lấy từ basename của từng đường dẫn. Đọc file cục bộ xong mới gửi request; đường dẫn không tồn tại/không đọc được trả lỗi rõ trước HTTP. Gọi `ctx.react("✅").await?` trong prefix command để reaction vào tin nhắn gọi lệnh; slash context không có tin nhắn gốc và trả lỗi. Không chấp nhận đường dẫn do người dùng cung cấp trực tiếp tới bot, trừ khi đã xác thực/giới hạn rõ ràng.

Giới hạn upload của Discord thay đổi theo loại tài khoản, server, endpoint và cấu hình hiện hành; không giả định một ngưỡng cố định trong ứng dụng. Discord có thể từ chối file vượt quota hoặc giới hạn kích thước tổng request, vì vậy kiểm tra tài liệu/API Discord hiện hành và xử lý lỗi khi upload. Context đã kiểm per-file limit và bounded async read trước khi buffer; xem Phần 15 cho cách chọn interaction/guild limit và giới hạn transport.

## Poll

`ctx.send_poll("Trưa nay ăn gì?", ["Phở", "Cơm tấm", "Bún bò"], Duration::from_secs(3600), false).await?` tạo poll ở kênh hiện tại hoặc làm response/follow-up của interaction. Framework kiểm tra câu hỏi không trắng (tối đa 300 ký tự), 2–10 đáp án không trắng (mỗi đáp án tối đa 55 ký tự) và thời hạn là số giờ nguyên từ 1 giờ đến 32 ngày; `multiple` bật chọn nhiều đáp án. Có thể kết thúc sớm bằng `ctx.end_poll(message_id).await?`. API gửi HTTP qua builder Serenity và không tự xác minh quyền `SEND_POLLS`, trạng thái poll hay việc Discord hiển thị live. Phần 15 thêm `poll_results[_in]` và `poll_voters[_in]` phân trang, không đổi create/end.

Nếu gọi `ctx.defer().await?` rồi gửi poll ngay, framework dùng PATCH response gốc để hoàn tất defer; poll đầu tiên không đi qua đường create-followup tương thích. Trạng thái pending dùng chung giữa các clone của `Context`, chỉ được xoá sau HTTP thành công. Sau khi defer đã hoàn tất bằng text hoặc poll, các lần gửi tiếp theo vẫn dùng follow-up như trước. Serenity 0.12.5 chưa có setter poll trên edit builder nên riêng nhánh này dùng HTTP Serenity với payload poll đã serialize. Demo `deferred_poll_example` trong `full_bot.rs` chỉ kiểm tra biên dịch, không đăng ký lệnh hay gửi request trong tests; vẫn cần xác minh live.

## GroupCog và converter bổ sung

Đặt `#[cog(group = "lookup")]` trên impl cog: các slash/hybrid slash được thêm vào một `SlashCommandGroup` khi `add_cog`, prefix giữ nguyên. `remove_cog` cũng tháo group/child thuộc cog. Attribute này tạo một root; nested subgroup đăng ký tường minh qua group API Phần 15.

Prefix `User` nhận ID/mention hoặc username/global display name chính xác, phân biệt hoa thường. Ưu tiên cache user toàn cục (kể cả ID); cache miss theo ID gọi REST get-user, theo tên duyệt REST thành viên của guild hiện tại. Không có tìm username toàn Discord: ở DM fallback qua shared cached guild member pages (chi phí/giới hạn ở Phần 15); tên trùng trả lỗi, nickname guild không dùng cho User. REST fallback guild cần quyền/intents thích hợp.

`discord::ext::commands::{Literal, LiteralValues, PartialMessage}`: khai báo một marker implement `LiteralValues` với `const VALUES: &'static [&'static str] = &["short", "long"];`, rồi dùng tham số `Literal<Marker>` và đọc `.as_str()`. Giá trị phải khớp chính xác. `PartialMessage` nhận ID (kênh hiện tại) hoặc link HTTPS Discord khớp guild/DM của context; chỉ chứa `channel_id` và `message_id`, không fetch nội dung hay xác minh tồn tại. Demo đủ ba converter và GroupCog nằm trong `full_bot.rs`.

## Scheduled events của guild

`ctx.create_scheduled_event(name, start, kind, description).await?`, `ctx.list_scheduled_events().await?`, `ctx.delete_scheduled_event(id).await?` chỉ dùng trong guild. `Timestamp`, `ScheduledEvent`, `ScheduledEventId` và `ScheduledEventKind` có trong prelude/model. Kind là `Voice { channel_id }` hoặc `External { location, end_time }`; start phải ở tương lai và external end phải sau start. Tên không trắng/tối đa 100 ký tự, location không trắng/tối đa 100, description tối đa 1000. HTTP 403 chuyển thành lỗi quyền dễ hiểu; command phải tự authorize invoker. Discord xác minh loại kênh/quyền/trạng thái thực tế; Phần 15 thêm edit/subscriber helpers; callbacks lifecycle/subscriber gateway đã có đầy đủ. Ví dụ compile-only trong full_bot không được gọi và không tạo sự kiện khi khởi động.

## Inspection API của Bot

`bot.commands().await` trả snapshot `Vec<CommandInfo>` đã sort, gồm prefix/slash, group/child và context menu, không lặp alias. Metadata có `name`, `kind`, `description`, `aliases`, `guild_id`. Child dùng tên đầy đủ `group child`; global và guild registrations được liệt kê riêng.

`bot.get_prefix_command("alias").await` áp dụng cấu hình case-insensitive, nhận cả group và `group child`; `bot.get_slash_command("demo ping")` tra scope global (slash không có alias). `get_guild_slash_command(guild, name)` ưu tiên guild và chỉ fallback global khi root không bị override. `get_cog(name)` / `cogs()` trả `CogInfo` theo tên phân biệt hoa thường. Các kiểu metadata export từ `discord::ext::commands`, không có callback, Arc cooldown hay handle ghi registry. Sửa snapshot không sửa Bot; snapshot không tự cập nhật sau remove. full_bot chụp danh sách sau setup và in nó khi Ready.

## Chờ sự kiện

Tạo `ctx.state().wait_for_message(check, timeout)` trước khi gửi câu hỏi, rồi await future. `wait_for_reaction` quan sát reaction-add. Predicate nhận tham chiếu payload và không nên block. Sự kiện vẫn được dispatch bình thường; drop future huỷ đăng ký, hết giờ trả `Error::WaitTimeout`.

## Sharding và cluster theo shard

Mặc định vẫn dùng một shard (`Client::start` của Serenity). Không cần đổi code cho bot nhỏ.
Discord yêu cầu sharding khi bot đạt khoảng 2.500 guild; số shard thực tế còn phụ thuộc
khuyến nghị `/gateway/bot`, giới hạn session/IDENTIFY và cấu hình ứng dụng.

```rust
fn sharding_examples() {
    let single = Bot::new("!");
    let auto = Bot::new("!").sharding(true);          // Discord khuyến nghị bao nhiêu, chạy bấy nhiêu
    let all = Bot::new("!").shard_count(8);           // một process chạy cả 8 shard
    let cluster = Bot::new("!").shard_count(8).shard_id(3); // chỉ shard 3 trong tổng 8
}
```

`Bot::builder()` / `BotBuilder` và low-level `ClientBuilder` cũng hỗ trợ ba builder này.
`sharding(false)` tắt lựa chọn auto; các giá trị count/id đã cấu hình vẫn được giữ.
Cấu hình được kiểm tra trước khi khởi tạo kết nối: count phải >= 1; ID cần count và
phải < count. Auto không được trộn với count hoặc ID, bất kể thứ tự gọi builder;
framework trả lỗi thay vì âm thầm ưu tiên một chế độ. API chính thức là
`shard_count(total).shard_id(id)`, không có `shard_cluster(id, total)`.

### Phân phối guild và inspection

`shard_for_guild(guild_id, total_shards)?` trong prelude trả `(guild_id >> 22) % total_shards`;
count bằng 0 trả lỗi. Discord phân phối sự kiện ở gateway theo cặp `[id, total]` trong
IDENTIFY, framework không lọc lại guild tại dispatcher.

`bot.shard_info().await` và `client.shard_info().await` trả `ShardInfo` chứa `shard_ids`
đã sort và method `shard_count()`. Đây là snapshot các runner đã được Serenity khởi tạo
trong **process hiện tại**, không phải tổng shard của toàn cluster hay cam kết tất cả đã Ready.
Trước startup snapshot rỗng; startup có thể tăng dần, reconnect/shutdown có thể làm snapshot thay đổi.
API không trả handle ShardManager; sửa snapshot không tác động runtime.
Muốn kiểm tra Bot trong khi `run(&self)` còn hoạt động, giữ một tham chiếu/Arc của Bot
và gọi inspection từ một async task khác. `Client::run(&mut self)` mượn độc quyền client;
inspection low-level dùng được khi client không đang bị mượn bởi future run đó.

### Latency và session start limit (Phần 14)

```rust
#[command(name = "shard-stats")]
async fn shard_stats(ctx: Context) -> Result<()> {
    for shard in ctx.state().latencies().await {
        ctx.send(shard.to_string()).await?;
    }
    let average: Option<Duration> = ctx.state().latency().await;
    if let Some(limit) = ctx.state().session_start_limit().await {
        ctx.send(format!("Startup: {}/{} starts; reset in {:?}",
            limit.remaining, limit.total, limit.reset_in(std::time::SystemTime::now()))).await?;
    }
    Ok(())
}
```

`Bot`, low-level `Client` và shared `BotState` đều có `latencies().await ->
Vec<ShardLatency>`, `latency().await -> Option<Duration>` và
`session_start_limit().await -> Option<SessionStartLimit>`. Các kiểu mới export
trong `discord::client` và prelude. Trong command dùng `ctx.state()`; trong khi
`Client::run(&mut self)` mượn client, clone `client.state` để đọc từ task khác.

Trong lệnh ping, `ctx.shard_id()` trả về ID của shard xử lý lệnh dưới dạng
`Option<u32>`. `ctx.latency().await` trả về độ trễ heartbeat của riêng shard đó
dưới dạng `Option<Duration>`. Nếu context không có shard gateway, cả hai trả về
`None`. Nếu chưa có mẫu đo, ID vẫn có giá trị và latency là `None`. Framework
không lấy trung bình các shard để thay thế.

```rust
#[command]
async fn ping(ctx: Context) -> Result<()> {
    let ms = ctx.latency().await.map(|d| d.as_millis());
    let reply = match (ctx.shard_id(), ms) {
        (Some(id), Some(ms)) => format!("Pong! Độ trễ shard {id} là {ms} ms"),
        (Some(id), None) => format!("Shard {id} chưa có dữ liệu heartbeat"),
        (None, _) => "Lệnh này không có shard gateway".into(),
    };
    ctx.respond(reply).await
}
```

Để tra theo ID, dùng `bot.shard_latency(id).await` trên `Bot` hoặc
`ctx.state().shard_latency(id).await` trên `BotState`. Cả hai trả về
`Option<Duration>`. Kết quả là `None` trước khi khởi động, sau khi dừng, khi
shard không chạy trong process này (ví dụ ở process khác trong cluster) hoặc
khi chưa nhận ACK heartbeat đầu tiên. Chỉ mẫu đo bằng 0 mới cho `Some(Duration::ZERO)`.

`ShardLatency { shard_id, latency: Option<Duration> }` đọc trực tiếp heartbeat →
ACK mới nhất của runner Serenity, sort theo ID, chỉ process này. Shard chưa có
sample giữ None; trước startup/sau shutdown list rỗng. `Display` ghi rõ no
heartbeat data thay vì 0. Average chỉ tính shard có sample, giữ ns (floor phần
lẻ); không có sample trả None, zero đo được vẫn là Some(0). Không đo HTTP, không
phải latency voice, readiness check hoặc average toàn cluster. Sample mới nhất
không phải cam kết freshness khi đang reconnect.

Mọi chế độ startup lấy `/gateway/bot` một lần trước IDENTIFY; auto dùng cùng
response để chọn shard count. `SessionStartLimit` giữ **snapshot lúc startup**:
`total`, `remaining`, `reset_after: Duration`, `observed_at: SystemTime`,
`reset_at: Option<SystemTime>` và `max_concurrency`. Reset là giờ nhận response
cộng delay millisecond của Discord, chịu sai số clock/HTTP; ngoài range là None.
`reset_in(now)` clamp quá khứ về zero, không tự refresh. Counts không tự giảm,
reset hoặc reserve IDENTIFY; không suy ra remaining live bằng số shard local.
Sửa snapshot không sửa bot. Trước successful fetch trả None, shutdown giữ lần
quan sát cuối, run mới xóa rồi lấy lại. Nếu fetch lỗi, fixed/single mode log lỗi
và giữ None; auto trả lỗi vì cần response chọn count. Không phải bộ điều phối
IDENTIFY liên process. Demo `!shard-stats` in ID và latency của shard xử lý lệnh
trước, sau đó là trung bình local, mẫu đo từng shard, remaining/total và reset time
của startup snapshot. Kết quả dài tự chia trang. Chưa kiểm thử live gateway.

### Một process, nhiều shard

- Sau một lần sync application commands thành công, các Ready sau bỏ qua sync trong run đó.
  Lần sync lỗi được thử lại ở Ready tiếp theo; xem log nếu tiếp tục lỗi. Framework không cung cấp khoá sync phân tán. Các Ready chạy đồng thời vẫn có thể bắt đầu sync trùng trước khi một lần hoàn tất thành công.
- Task loops dùng chung tín hiệu run và chỉ tự start một lần dù nhiều Ready đến đồng thời.
- Presence cấu hình trên builder được đưa vào IDENTIFY của **mọi shard**. Thay đổi qua
  `Context` lúc chạy chỉ gửi tới shard của sự kiện, không broadcast toàn bộ bot.
- BotState/waiter registry và cache dùng chung trong process. Waiter có thể nhận sự kiện
  từ bất kỳ shard nào của process, không có bộ lọc theo shard ở framework.
- Một Songbird manager nhận các sender shard từ Serenity và chọn shard theo guild.
  Queue vẫn tách theo guild như trước; không sửa thuật toán phát nhạc.
- Ctrl+C được theo dõi trong phạm vi run; nếu đến trước khi có runner thì giữ yêu cầu dừng
  trong lúc startup tiếp tục. Khi có runner, gọi `shutdown_all`; đường gateway trả lỗi cũng
  dọn các sibling shard. Nếu startup không hoàn thành/không bao giờ tạo runner, yêu cầu
  Ctrl+C sớm phải đợi lỗi startup; đây không phải cam kết timeout dừng cứng.
- Mỗi Bot có voice nên được tạo mới cho mỗi lần chạy gateway. Songbird giữ thông tin
  định tuyến từ lần khởi tạo đầu; không hỗ trợ chạy đồng thời/reuse cùng một Bot voice
  với token hay tổng shard khác. Đây không phải cơ chế hot-restart/hot-resharding.

### Cluster không phải shared state

Chạy nhiều process cùng token và **cùng shard_count**, mỗi process có ID khác nhau:
ví dụ process A chạy `.shard_count(2).shard_id(0)`, process B chạy
`.shard_count(2).shard_id(1)`. Không chạy trùng ID. Mỗi process chỉ nhận guild thuộc shard
của mình; cache, view state, cooldown, waiter và queue không được chia sẻ giữa process.
Muốn chia sẻ, ứng dụng tự dùng database/cache/message bus bên ngoài.

Cờ sync thành công chỉ thuộc **một run/process**, không phải khoá phân tán toàn cluster.
Các process phải dùng cùng command definitions/scope hoặc phối hợp deployment bên ngoài;
framework không cung cấp distributed command-sync leader hay điều phối IDENTIFY liên máy.
Voice chỉ điều khiển được guild thuộc shard mà process thực sự sở hữu.

### Demo và kiểm chứng live

```sh
# Từ root: example có sẵn bốn lựa chọn single (mặc định), auto, all, cluster.
DISCORD_SHARD_MODE=auto cargo run -p discord --example full_bot
# all cố định 8; cluster cố định total=8, id=3 (minh hoạ, cần các process còn lại).

# Bot riêng: mặc định 1 shard và 17 application roots.
cd dcr/test
# Đặt GUILD_ID là server thử để sync chỉ vào guild đó.
DEMO_SHARDS=2 cargo run --locked
```

`DEMO_SHARDS` phải là số nguyên dương u32; không đặt dùng một shard. Setup `dcr/test`
hiện đăng ký 17 application roots (13 slash độc lập, 2 slash group, 2 context menu).
Bot này đọc `GUILD_ID` để sync vào guild; `full_bot` đọc `DISCORD_GUILD_ID`.
Switch `DEMO_DIAGNOSTICS` cũ không còn trong source demo; các registration trên
luôn được thêm. `DEMO_UNLOAD_MODERATION=1` tháo cog Moderation trước startup,
kể cả slash command của cog. Xem checklist live trong `FIXES.md`; compile/unit
không chứng minh kết nối, quyền, UI, voice hoặc shutdown Discord thật.

## Quản trị guild

Các helper trên `Context` (chỉ dùng trong guild; gọi ở DM trả lỗi rõ ràng).
Chúng **không** tự kiểm tra quyền của người gọi lệnh — lệnh phải tự
authorize invoker. Nếu bot thiếu quyền, Discord trả 403 và helper ánh xạ
thành lỗi `BotMissingPermission` kèm tên quyền (MANAGE_ROLES /
MANAGE_CHANNELS / MANAGE_GUILD).

### Roles (quyền bot cần: MANAGE_ROLES)

```rust
async fn role_example(ctx: Context, user_id: UserId) -> Result<()> {
    let role = ctx.create_role(
        RoleOptions::new().name("Moderator").color(Color::GREEN).hoist(true),
    ).await?;
    ctx.edit_role(role.id, RoleOptions::new().mentionable(true)).await?;
    ctx.add_role(user_id, role.id).await?;
    ctx.remove_role(user_id, role.id).await?;
    ctx.set_role_position(role.id, 3).await?; // trả về danh sách role đã sắp xếp lại
    ctx.delete_role(role.id).await?;
    Ok(())
}
```

`RoleOptions` mọi trường đều tuỳ chọn; khi tạo, `name` là bắt buộc
(1–100 ký tự). Đổi vị trí role: Discord sắp xếp lại theo vị trí tương
đối và bot không đưa role lên trên role cao nhất của chính nó được.

### Channels và categories (MANAGE_CHANNELS)

```rust
async fn channel_example(ctx: Context) -> Result<()> {
    let category = ctx.create_category("Khu vực mới", ChannelOptions::new()).await?;
    let channel = ctx.create_text_channel(
        "thong-bao",
        ChannelOptions::new().topic("Nơi đăng thông báo").category_id(category.id),
    ).await?;
    let voice = ctx.create_voice_channel(
        "Phòng họp",
        ChannelOptions::new().bitrate(64000).user_limit(10),
    ).await?;
    ctx.edit_channel(channel.id, EditChannelOptions::new().category(None)).await?; // đưa ra khỏi category
    ctx.delete_channel(channel.id).await?;
    ctx.delete_category(category.id).await?;
    Ok(())
}
```

- `ChannelOptions`: `topic` (≤ 1024 ký tự), `nsfw`, `slowmode_seconds`
  (0–21600), `category_id`, `position`, `bitrate`/`user_limit` (voice),
  `overwrites`.
- Permission overwrite dùng kiểu riêng của framework:
  `ChannelOverwrite::role(role_id, allow, deny)` /
  `ChannelOverwrite::member(user_id, allow, deny)` với `allow`/`deny` là
  `Permissions`.
- Category chính là một channel. **Xoá category không xoá các kênh bên
  trong** — chúng thành kênh không thuộc category nào (hành vi của
  Discord). Di chuyển kênh vào/ra category đi qua
  `EditChannelOptions::category(...)`: `Some(id)` đưa vào, `None`
  đưa ra, không gọi setter thì giữ nguyên. Field `category` lưu hai lớp Option. `edit_category`/`delete_category`
  là cùng thao tác với bản channel, đặt tên cho rõ ý.

### AutoMod (MANAGE_GUILD)

```rust
async fn automod_example(
    ctx: Context,
    channel_id: ChannelId,
    builder_moi: AutoModRuleBuilder,
) -> Result<()> {
    let rule = ctx.create_automod_rule(
        AutoModRuleBuilder::keyword("Chặn spam", vec!["spam".into(), "scam*".into()])
            .allow_list(vec!["scamper".into()])
            .action(AutoModAction::BlockMessage { custom_message: Some("Đừng spam.".into()) })
            .action(AutoModAction::SendAlert(channel_id))
            .action(AutoModAction::Timeout(Duration::from_secs(600))),
    ).await?;
    let rules = ctx.list_automod_rules().await?;
    ctx.edit_automod_rule(rule.id, builder_moi).await?;
    ctx.delete_automod_rule(rule.id).await?;
    Ok(())
}
```

- Trigger hỗ trợ: `Keyword` (danh sách từ khoá + allow list) và
  `KeywordPreset` (preset dựng sẵn của Discord: `Profanity`,
  `SexualContent`, `Slurs` qua `KeywordPresetType`). Trigger khác
  (spam, mention spam, member profile) chưa bọc.
- Action hỗ trợ: `BlockMessage` (kèm custom message tuỳ chọn),
  `SendAlert`, `Timeout` (> 0, ≤ 28 ngày). Event type cố định là
  MessageSend. Có `enabled`, `exempt_roles`, `exempt_channels`.
- Sự kiện automod được chuyển tiếp qua `#[event]`/`#[listener]` và
  trait `EventHandler`: `on_auto_moderation_rule_create`,
  `on_auto_moderation_rule_update`, `on_auto_moderation_rule_delete`,
  `on_auto_moderation_action_execution` (cần intents
  AUTO_MODERATION_CONFIGURATION / AUTO_MODERATION_EXECUTION).

## Sự kiện gateway

Framework chuyển tiếp **78 gateway events plus a raw-event hook**.

Ngoài các sự kiện cơ bản (`on_ready`, `on_message`, reaction,
member, role, thread, voice state, automod), framework chuyển tiếp
gần như toàn bộ bảng sự kiện của serenity qua cùng một cơ chế
`#[event]` / `#[listener]` / trait `EventHandler`, tên dạng
`on_<tên sự kiện>`:

- Kết nối: `on_resume`, `on_cache_ready`, `on_shards_ready`,
  `on_shard_stage_update`, và `on_raw_event` — nhận mọi sự kiện
  dạng `discord::model::GatewayEvent` trước khi dispatch theo kiểu
  (tương đương họ `on_raw_*` của discord.py ở mức payload đã parse).
- Kênh: `on_channel_create`, `on_category_create`,
  `on_category_delete`, `on_channel_delete`, `on_channel_update`,
  `on_channel_pins_update`.
- Guild: `on_guild_update`, `on_guild_ban_addition`,
  `on_guild_ban_removal`, `on_guild_emojis_update`,
  `on_guild_stickers_update`, `on_guild_integrations_update`,
  `on_guild_members_chunk`, `on_guild_role_update`,
  `on_guild_audit_log_entry_create`, `on_integration_create`,
  `on_integration_update`, `on_integration_delete`,
  `on_webhook_update`.
- Presence/gõ phím: `on_presence_update`, `on_presence_replace`,
  `on_typing_start`, `on_user_update`.
- Tin nhắn: `on_message_delete_bulk`, `on_reaction_remove_all`,
  `on_reaction_remove_emoji`, `on_poll_vote_add`,
  `on_poll_vote_remove`, `on_command_permissions_update`.
- Thread: `on_thread_update`, `on_thread_list_sync`,
  `on_thread_member_update`, `on_thread_members_update`.
- Scheduled events: `on_guild_scheduled_event_create/update/delete`,
  `on_guild_scheduled_event_user_add/user_remove`.
- Stage/soundboard/voice: `on_stage_instance_create/update/delete`,
  `on_soundboard_sounds`, `on_soundboard_sound_create/update/delete`,
  `on_soundboard_sounds_update`, `on_voice_server_update`,
  `on_voice_channel_status_update`.
- Entitlement: `on_entitlement_create/update/delete`.

Các sự kiện mới yêu cầu viết đủ tham số theo chữ ký (ví dụ
`on_channel_update(ctx, old, new)`). Kiểu payload nằm trong
`discord::model` (một phần có sẵn qua prelude: `Presence`,
`GatewayEvent`, `AuditLogEntry`, `Entitlement`, `StageInstance`...).
Lưu ý intents: mỗi sự kiện cần intent tương ứng (ví dụ
GUILD_PRESENCES cho presence, GUILD_MESSAGE_TYPING cho typing).

## Context helper đợt 2

Các helper bổ sung trên `Context` (cùng quy ước: không tự authorize
invoker, bot thiếu quyền → lỗi `BotMissingPermission`):

- **Audit log** (VIEW_AUDIT_LOG):
  `ctx.audit_logs(AuditLogQuery::new().limit(20).action(...).user(...).before(...))`
  → `Vec<AuditLogEntry>`, mới nhất trước.
- **Invites:** `ctx.guild_invites()`, `ctx.channel_invites()`,
  `ctx.create_invite(InviteOptions::new().max_age_seconds(3600).max_uses(1))`
  cho kênh hiện tại, `ctx.delete_invite(code)`.
- **Pins & typing:** `ctx.pins()`, `ctx.pin_message(id)`,
  `ctx.unpin_message(id)`; `ctx.trigger_typing()` hiện "đang gõ…"
  một lần, `let typing = ctx.start_typing();` giữ trạng thái tới khi
  `typing.stop()` hoặc guard bị drop.
- **Stage:** `ctx.create_stage_instance(stage_channel, "Chủ đề", true)`,
  `ctx.stage_instance(ch)`, `ctx.edit_stage_instance(ch, "Chủ đề mới")`,
  `ctx.delete_stage_instance(ch)`.
- **Soundboard** (MANAGE_GUILD): `ctx.create_soundboard_sound("airhorn", &bytes, SoundboardOptions::new().volume(0.8))`
  từ bytes MP3/OGG thô; `ctx.soundboard_sounds()`,
  `ctx.edit_soundboard_sound(id, opts)`, `ctx.delete_soundboard_sound(id)`,
  và phát vào kênh voice: `ctx.send_soundboard_sound(voice_channel, sound_id, None)`.
- **Forum:** `ctx.create_forum_post(forum_channel, ForumPostOptions::new("Tiêu đề", "Nội dung"))`
  → thread vừa tạo (`GuildChannel`); có `.add_tag(id)` và
  `.slowmode_seconds(n)`.
- **Bulk ban & prune:** `ctx.bulk_ban(&[user_ids], delete_message_seconds)`
  (tối đa 200 user, trả về banned/failed), `ctx.prune_count(days)`
  đếm thử và `ctx.prune(days)` prune thật (1–30 ngày, KICK_MEMBERS).

## Bản địa hoá lệnh slash & tham số enum

**Bản địa hoá** bằng attribute, cú pháp `"locale=giá trị; locale=giá trị"`:

```rust
#[slash(name = "hello", description = "Say hello",
        name_localizations = "vi=xin-chao",
        description_localizations = "vi=Nói lời chào; en-GB=Say hello")]
async fn hello(ctx: Context,
    #[param(describe = "Who", description_localizations = "vi=Người được chào",
            choices = ["world", "team"])]
    who: String) -> Result<()> {
    ctx.send(format!("Hello, {who}!")).await?;
    Ok(())
}
```

Áp dụng được cho `#[slash]`, `#[hybrid]`, lệnh trong cog,
`#[context_menu(name_localizations = "...")]` và group
(`SlashCommandGroup::name_localized("vi", ...)`).

**Tham số kiểu enum** không cần derive — chỉ cần enum thường, một
`impl FromStr`, và choices trong attribute:

```rust
enum Fruit { Apple, Banana }

impl std::str::FromStr for Fruit {
    type Err = &'static str;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "apple" => Ok(Self::Apple),
            "banana" => Ok(Self::Banana),
            _ => Err("expected apple or banana"),
        }
    }
}

#[slash(description = "Pick a fruit")]
async fn choose(ctx: Context,
    #[param(choices = [("Apple", "apple"), ("Banana", "banana")])]
    fruit: Fruit) -> Result<()> {
    let name = match fruit { Fruit::Apple => "apple", Fruit::Banana => "banana" };
    ctx.send(format!("You picked {name}.")).await?;
    Ok(())
}
```

Discord hiển thị danh sách lựa chọn như choices thường; giá trị
ngoài danh sách bị framework chặn, còn `FromStr` chịu trách nhiệm
chuyển chuỗi thành enum. `Option<Fruit>` cũng dùng được.

**Bản địa hoá tên lựa chọn** bằng `choice_localizations` trên cùng
tham số, cú pháp `"locale:Nhãn=Text; ..."` (nhãn phải khớp một
choice đã khai):

```rust
#[slash(description = "Pick a fruit with localized choice labels")]
async fn localized_fruit(ctx: Context,
    #[param(choices = [("Apple", "apple"), ("Banana", "banana")],
            choice_localizations = "vi:Apple=Táo; vi:Banana=Chuối")]
    fruit: String) -> Result<()> {
    ctx.send(format!("You picked {fruit}.")).await?;
    Ok(())
}
```

Áp dụng cho cả ba loại choices (String/i32/f64). Mọi chuỗi
localization trong framework được kiểm tra ngay lúc biên dịch:
sai định dạng, mã locale lạ (ví dụ gõ `vn` thay vì `vi`) hay trùng
locale đều là lỗi biên dịch, không còn bị bỏ qua im lặng rồi lộ
thành lỗi 400 khi sync. Vì `;` là ký tự phân tách nên giá trị
localization không chứa được `;`.

## Prefix động & max_concurrency

**Prefix động** (thay cho danh sách prefix tĩnh, mention prefix
vẫn giữ nguyên nếu bật):

```rust
fn dynamic_bot() -> Bot {
    Bot::new("!").dynamic_prefix(|message| async move {
        if message.guild_id.map(|g| g.get()) == Some(123) {
            vec!["?".to_string()]
        } else {
            vec!["!".to_string(), "~".to_string()]
        }
    })
}
```

Closure tự giữ state của nó (ví dụ map prefix theo guild); trả
danh sách rỗng để tắt lệnh prefix cho tin nhắn đó.

**Giới hạn chạy đồng thời** cho từng lệnh, qua attribute hoặc
builder `.max_concurrency(...)`:

```rust
#[command(name = "slow", max_concurrency = 1)]
async fn slow_prefix(ctx: Context) -> Result<()> {
    ctx.send("Working...").await?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    Ok(())
}

#[slash(name = "slow", max_concurrency = 1, per = "global", wait = true)]
async fn slow_slash(ctx: Context) -> Result<()> {
    ctx.send("Working...").await?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    Ok(())
}
```

`per` nhận `"user"` (mặc định), `"guild"` (DM thì tính theo user),
`"channel"`, `"global"`. Mặc định `wait = false`: lần gọi vượt
giới hạn nhận `Error::MaxConcurrency` trong error handler; đặt
`wait = true` để xếp hàng.

Thứ tự thực thi khớp discord.py: checks → lấy permit → đọc tham
số/cooldown → before hooks → callback → nhả permit → after hooks.
Nhờ vậy lần gọi bị từ chối fail-fast **không** bị trừ cooldown, và
before hooks không chạy cho lần gọi bị từ chối. Giới hạn áp dụng
giống nhau ở mọi đường chạy (dispatcher của Bot lẫn `invoke()` gọi
trực tiếp); hai nửa của lệnh hybrid **dùng chung một limiter** nên
giới hạn tính gộp cả prefix và slash. Riêng slash với `wait = true`:
nếu bucket đang bận, framework tự `defer` interaction trước khi xếp
hàng để không vượt cửa sổ phản hồi 3 giây của Discord. Bucket rảnh
được dọn khỏi bảng semaphore khi permit cuối được nhả. `max_concurrency = 0`
là lỗi biên dịch.


## Utils pack (Phần 14)

```rust
use discord::utils::{self, TimestampStyle};

fn helpers() -> Result<()> {
    let items = [("alpha", 1), ("beta", 2), ("beta", 3)];
    let first_beta = utils::get(&items, |item| item.0, "beta");
    let first_large = utils::find(&items, |item| item.1 > 1);
    assert_eq!(first_beta, first_large);
    let text = utils::escape_markdown(&utils::escape_mentions("**hello** @everyone"));
    let now = utils::utcnow();
    let boundary = utils::time_snowflake(now, false)?;
    let created = utils::snowflake_time(boundary);
    let display = utils::format_dt(created, Some(TimestampStyle::Relative));
    let parsed = utils::parse_time("2026-12-05T07:00:00+07:00")?;
    let remaining = utils::compute_timedelta(parsed);
    Ok(())
}
```

`discord::utils` cung cấp các helper lookup/text/time không gọi mạng:

- `find(iterable, predicate)` trả match đầu; `get(&items, accessor, expected)`
  so sánh thuộc tính qua closure có kiểu. Chọn tuple để kiểm nhiều thuộc tính,
  hoặc đọc field lồng trong accessor. Rỗng/không khớp trả `None`; Rust dùng
  accessor, không tra thuộc tính bằng chuỗi reflection của Python.
- `escape_markdown` escape bảo thủ các dấu markdown, kể cả lồng nhau, code,
  link và dấu câu trong URL; không có chế độ Python `as_needed`/`ignore_links`.
  `escape_mentions` chèn U+200B sau tiền tố giống mention `@everyone`, `@here`
  và user/role dạng số, kể cả ID ngắn hoặc suffix giống mention trong email;
  giữ channel mentions. Kết hợp cả hai
  cho text không tin cậy và tiếp tục dùng allowed-mentions ở mức request.
- `snowflake_time(u64)` giải mã chính xác tới millisecond; ID `0` là mốc Discord
  **2015-01-01 UTC**, không phải Unix epoch. `time_snowflake(timestamp, high)`
  tạo cận dưới/trên tổng hợp bằng cách xóa/điền 22 bit thấp. Bỏ phần dưới ms,
  từ chối ngày ngoài khoảng snowflake; dùng làm cận truy vấn thời gian, không
  phải bộ sinh ID duy nhất.
- `format_dt(timestamp, Option<TimestampStyle>)` tạo markup Discord
  `<t:...:style>`. Các style: `ShortTime` (`t`), `LongTime` (`T`),
  `ShortDate` (`d`), `LongDate` (`D`), `ShortDateTime` (`f`, mặc định khi `None`),
  `LongDateTime` (`F`), `Relative` (`R`). Discord tự bản địa hóa hiển thị;
  helper dùng Unix seconds nguyên, floor phần lẻ âm (`-1ms` thành `-1s`).
- `utcnow()` trả UTC; `parse_time(&str)` yêu cầu RFC 3339 có UTC offset rõ ràng.
  `compute_timedelta(timestamp)` trả `Duration` còn lại, thời điểm đã qua trả 0.
  `sleep_until(timestamp).await` đợi một lần theo delay đã tính; ngày quá khứ
  hoàn thành ngay, đổi system clock giữa lần đợi không tính lại deadline.

Demo `!utils-demo [text]` dùng lookup thuộc tính, cả hai helper escape,
chuyển snowflake và timestamp tương đối. Không truyền text thì dùng mẫu
markdown lồng/mentions; ID tổng hợp hiển thị chỉ là cận truy vấn.


## Phần 15 — Paginator và help phân trang

`ui::Paginator` (có trong prelude) dùng độc lập với help. Tạo bằng
`Paginator::from_lines(lines, limit)?` hoặc `from_pages(pages, limit)?`, gửi
bằng `ctx.send_paginator(paginator).await?`. Limit 1–2000 UTF-16 units, ưu tiên
ngắt newline, không chia scalar Unicode, giữ nội dung/thứ tự. Input rỗng tạo
một trang zero-width-space gửi được; from_pages giữ ranh giới trang chỉ định.
`pages/current_page/page_index/next_page/previous_page` xem/điều hướng cục bộ.

`for_user(ctx.author_id())` giới hạn người bấm; `with_timeout(Duration)` thay
mặc định 180 giây. ViewHandle trả về có stop/wait; sau timeout, lock paginator
để đọc `is_expired()`. Runtime View gỡ components và cleanup registration như
các View khác. Nếu stop thủ công, xem `ViewHandle::is_stopped()`. Một trang
không cần nút.

`!help` mặc định dùng chung paginator: giữ text/thứ tự sort, lọc hidden/disabled
và giới hạn dòng 1800 ký tự như cũ. Previous/Next sửa cùng một message, chỉ
người gọi được bấm. Demo `!pages`: 55 dòng, trang 500 units, hết hạn 60 giây.

## Phần 15 — Waiter tổng quát

`ctx.state().wait_for(check, timeout)` trả `GatewayEvent` (ở `discord::model`)
cho mọi payload gateway typed mà Serenity chuyển tiếp: `MessageUpdate`,
`MessageDelete`, `ReactionRemove`, `GuildMemberAdd/Remove`, và
`InteractionCreate` (bao gồm component/modal). Check là closure đồng bộ ngắn;
match variant và ID cần thiết. Đăng ký ngay trước khi gửi prompt như demo
`!wait-edit`, sau đó await. Update có thể thiếu content khi intents/cache không
cung cấp; không dựng lại message giả. Chỉ nhận sự kiện theo intents hiện có.

Drop future huỷ đăng ký; timeout trả `Error::WaitTimeout`; shutdown dọn mọi
waiter và trả lỗi closed. API `wait_for_message`/`wait_for_reaction` vẫn dùng
được và cũng được dọn khi shutdown. Observer interaction không consume/ack
payload; View/modal/command handler vẫn xử lý response như trước.


## Phần 15 — Slash nhóm lồng và contexts

Tạo subgroup bằng `SlashCommandGroup::new`, thêm leaf qua `add_command`, rồi
`root.add_group(subgroup)?`. Discord chỉ cho một tầng subgroup:
`/demo nested ping`. Options/resolved/checks/hooks/error pipeline giữ nguyên;
cooldown ưu tiên leaf → subgroup → root. `get_command("nested ping")` và
Bot inspection tìm qualified leaf. `commands()` vẫn chỉ direct leaves;
`groups()` xem subgroup. Không hỗ trợ sâu hơn giới hạn Discord.

`#[slash(contexts = ["guild", "bot_dm", "private_channel"],
installation_types = ["guild", "user"])]` khai báo nơi dùng và nơi cài app.
Hybrid/context_menu và slash/hybrid trong cog cùng hỗ trợ; builders nhận
`Vec<InteractionContext>`/`Vec<InstallationContext>` qua contexts/installation_types.
Group khai báo ở root, children kế thừa. User-install phải bật trong Developer
Portal; private-channel cần user install. Framework không tự cài app. Hai trường
chỉ gửi global endpoint; guild_id/guild_sync bỏ fields và vẫn chỉ dùng trong guild.
Demo `/context-surfaces`: cần global sync để kiểm chứng DM/private surfaces.


## Phần 15 — Translator động

Tạo `discord::app_commands::Translator::new()`, thêm
`translator.insert("vi", "hello.name", "xin-chao")?`, rồi
`bot.set_translator(translator)`. `get(locale,key)` trả Option. `from_map` nhận
BTreeMap locale → key → text; `from_json` nhận
`{"vi":{"hello.name":"xin-chao"}}`, `from_json_file(path).await?` đọc cùng schema.
Locale lạ/key hoặc text rỗng báo lỗi; giá trị dịch vẫn phải đúng giới hạn
name/description/choice Discord. Không tự watch hoặc hot reload file.

Key dùng tên gốc nối dấu chấm: `hello.name`, `hello.description`,
`root.nested.echo.text.name`/`.description`, `pick.fruit.choices.Apple.name`.
Menu dùng `<tên gốc menu>.name`. Catalog điền localization khi sync trên bản
clone, gồm nested groups/options/choices/menu và guild registrations. Locale
static qua attribute/builder luôn ưu tiên; thiếu key/locale giữ text gốc, không
lỗi. Registry và tên routing không đổi. Thay catalog hoặc gọi
`bot.app_commands_mut().clear_translator()` trước sync kế tiếp. Demo
`/context-surfaces` dùng catalog tiếng Việt ở setup, xem bằng locale vi của client.

## Phần 15 — Scheduled event edit và subscribers

`ctx.edit_scheduled_event(id, name, start, kind, description).await?` sửa sự
kiện voice/external trong guild hiện tại. Dùng cùng validation với create:
start phải ở tương lai, tên không blank và tối đa 100 ký tự, description tối đa
1000; external có location không blank tối đa 100 và end sau start. `None`
giữ description cũ. Payload external đặt channel_id thành null; voice xoá
external metadata. Discord quyết định status transition, quyền và trạng thái
hiện tại. Bot cần CREATE_EVENTS cho event của mình hoặc MANAGE_EVENTS; caller
phải kiểm quyền invoker riêng. 403 được map như các helper quản trị.

`scheduled_event_subscribers(id, limit, after)` đọc một trang 1–100 users,
member là optional; dùng ID user cuối làm after. `scheduled_event_subscriber_count(id)`
request with_user_count và trả `Option<u64>`: None là chưa được cung cấp, không
phải 0. Không có API bot để đăng ký user khác vào event. Đây là snapshots.
Callbacks gateway create/update/delete và subscriber add/remove đã có sẵn;
cancel status được chuyển tiếp qua update, không thêm callback trùng.
Demo `!event-edit <event-id> <voice-channel-id> <new name>` yêu cầu invoker có
MANAGE_EVENTS, đổi tên/start +1 giờ rồi in subscriber page/count. Chưa live.

## Phần 15 — Webhook thread, file và quản lý bằng bot

`Webhook::in_thread(thread_id)` chọn thread trong channel của webhook cho
send/edit/delete message; `thread_id()` và `id()` cho inspection không secret.
`send_with_files(content_or_embed, paths).await?` dùng basename và multipart
của Serenity; thread_id là query parameter, không phải JSON body. File được
đọc vào RAM theo transport hiện tại; dùng path tin cậy. Debug và lỗi vẫn che
URL/token; không đưa credential vào command/message/log.

Context thêm `create_webhook(channel, name)`, `fetch_webhook(id)`,
`edit_webhook(id, WebhookEdit::new().name("Renamed").channel_id(channel))` và
`delete_webhook(id)`. Name không blank, 1–80 ký tự; edit có ít nhất một field,
field không chọn giữ nguyên. Bot cần MANAGE_WEBHOOKS, caller kiểm quyền invoker
riêng. 403 trả lỗi quyền quen thuộc, chi tiết lỗi remote khác được che.
Create/fetch/edit trả `WebhookInfo` (id/guild/channel/name); `sender()` là
Option<&Webhook>, None khi Discord không cung cấp execution token. Không tạo
credential giả cho channel-follower/tokenless webhook.

Demo `!webhook-thread <thread-id>` chạy trong parent channel, kiểm
MANAGE_WEBHOOKS của invoker; tạo/fetch/rename webhook, gửi file nhỏ vào child
thread và dọn webhook đã tạo kể cả khi gửi lỗi. Không nhập URL/token qua chat.
Tests chỉ build payload/file metadata và kiểm redaction, không gửi HTTP.

## Phần 15 — Purge có bộ lọc, private thread và forum

`ctx.purge_filtered(limit, &PurgeFilter::new().author(user_id)
.content_contains("text").after(start).before(end)).await?` kết hợp điều kiện
AND; time creation inclusive, text case-sensitive. `limit` là số message mới
nhất **được xem**, không phải số match; tránh quét lịch sử không giới hạn.
Khoảng thời gian đảo bị từ chối trước HTTP. `purge` cũ giữ nguyên chữ ký và
hành vi, cả hai dùng bulk tối đa 100, old/single delete riêng và có thể có
partial effects nếu request sau lỗi. Bot cần VIEW_CHANNEL, READ_MESSAGE_HISTORY,
MANAGE_MESSAGES; command phải kiểm invoker riêng. Content cần access phù hợp.

`ctx.create_private_thread("Name", false).await?` yêu cầu CREATE_PRIVATE_THREADS
trong guild text channel; bool cho phép người không MANAGE_THREADS mời thêm
thành viên. Không tự mời invoker. `create_forum_post(forum_id,
ForumPostOptions::new("Title", "Body").add_tag(tag_id))` đã có sẵn, không thêm
API trùng: tag phải tồn tại, tag moderated có thể cần MANAGE_THREADS. Forum
parent cần SEND_MESSAGES (CREATE_PUBLIC_THREADS bị Discord bỏ qua).
Demos: `!purge-author <user-id> <scan-limit 1..100>`,
`!private-thread <name>`, `!forum-post <forum-id> [tag-id]` (demo forum chỉ admin,
cùng guild). Chỉ chạy trong guild thử; tests/compile không gửi request.

## Phần 15 — Kiểm tra file trước upload

`send_file`/`send_with_files` giữ chữ ký, dùng `ctx.attachment_size_limit()`:
ưu tiên byte limit từ interaction command/component/modal, nếu không có thì
cache guild Tier2=50 MiB, Tier3=100 MiB, còn lại 20 MiB theo
[Discord upload reference](https://docs.discord.com/developers/reference#uploading-files).
Cache miss/perk thử nghiệm có thể cho limit bảo thủ thấp hơn server thực.
`uploads::validate_attachment_size(size, limit)` cho preflight thuần. File
regular được mở một lần, kiểm metadata trước đọc, đọc tối đa limit+1 rồi
kiểm actual bytes; file tăng kích thước không gây đọc vô hạn. Lỗi ghi rõ size
và limit, mọi file qua check trước request message. Giới hạn này theo từng
file; tổng request/multipart/permissions vẫn do Discord quyết định.

Serenity 0.12.5 CreateAttachment giữ Vec<u8>, HTTP multipart lấy Vec đó; stack
builder hiện tại không streaming file. Không đổi transport để giả streaming.
Dùng path tin cậy. Demo `!safe-files` gửi file nhỏ và tạo sparse file limit+1
bị reject cục bộ (không gửi file lớn); tests không gửi HTTP. Khi chạy live,
đặt TMPDIR ở disk phù hợp. `!sendfile` cũ vẫn dùng cùng đường safe upload.

## Phần 15 — Unicode emoji và lookup mở rộng

Prefix parameter `UnicodeEmoji` (prelude) nhận đúng một sequence Unicode
(emoji thường, skin tone, flag, ZWJ/keycap), giữ spelling gốc qua as_str/Display.
Không nhận shortcode/custom mention/plain text/nhiều emoji; Emoji cũ vẫn là
custom guild emoji. `UnicodeEmoji::parse` và FromStr không HTTP; dữ liệu dùng
crate emojis 0.9.1 (MSRV 1.66), không regex range tự chế. Demo `!emoji 👍🏽`.

Converter Message nhận ID: thử current channel rồi từng channel/text thread
trong cache cùng guild có VIEW_CHANNEL + READ_MESSAGE_HISTORY; voice/stage
cần CONNECT. Thread dùng quyền parent, private cần membership biết được hoặc
MANAGE_THREADS/owner. Chi phí tuyến tính: một GET mỗi candidate, dừng khi tìm
thấy; chỉ 404 mới đi tiếp, 403 đổi quyền dừng với lỗi rõ. Cache thiếu guild/bot
member thì không đoán quyền hay quét toàn bộ. Link HTTPS matching guild trỏ
thẳng channel, không scan; @me chỉ ở DM. Không discover archived thread, không
cross-guild/global search. Dùng link cho channel chưa cache; nếu không xác minh
quyền được vẫn báo lỗi rõ. Caller phải kiểm quyền invoker trước khi lộ content.
Demo `!message-lookup <id-or-link>` chỉ in metadata.

User name trong DM: exact case-sensitive username/global display name từ
cache trước; cache miss duyệt member pages 1000 của các shared guild đã biết
trong cache. Trong guild chỉ lookup guild hiện tại. Cần GUILD_MEMBERS cho REST;
chi phí có thể lớn ở nhiều guild. Dedup cùng user qua nhiều guild, ambiguous
khác ID báo lỗi; shared guild inaccessible không khẳng định uniqueness. Discord
không có global username search; ngoài phạm vi này dùng ID/mention.
Demo `!user-lookup <exact name>` chạy trong DM hoặc guild; không dùng nickname.

## Phần 15 — Đọc kết quả poll

`ctx.poll_results(message_id).await?` trả PollSnapshot; `poll_results_in(channel,
message)` chọn channel khác mà bot đọc được, không giới hạn tác giả poll.
Snapshot gồm question, answers (id/text/emoji/votes/me_voted), expires_at,
allow_multiselect, is_finalized. Thiếu `results` giữ votes/me_voted và finalized
là None (unknown); khi results có nhưng thiếu count của một answer thì count=0.
Map theo answer ID, không theo vị trí. `Some(false)` có thể còn approximate;
chỉ `Some(true)` là tally cuối chính xác. Expiry không tự chứng minh finalized.

`ctx.poll_voters(message, answer_id, 100, after)` hoặc `poll_voters_in(channel,
message, answer_id, limit, after)` trả một page User, limit 1..=100, cursor last
user ID; không hứa list toàn bộ qua một request. Bot cần VIEW_CHANNEL và
READ_MESSAGE_HISTORY (voice/stage thêm CONNECT), MESSAGE_CONTENT access để
nhận poll data. Poll bị che/không tồn tại trả lỗi rõ, 403 là lỗi quyền, không
trả page giả rỗng. Caller tự authorize invoker trước khi lộ channel khác.

Create/end và PATCH defer pending giữ nguyên. Gateway `poll_vote_add/remove`
chỉ có delta IDs; end phát MESSAGE_UPDATE, poll.results.is_finalized đánh dấu
tally cuối (có thể tới sau expiry/end). Fetch lại khi chưa finalized, không có
callback final-result riêng được bịa thêm. Nguồn:
[Discord poll API](https://docs.discord.com/developers/resources/poll).
Demo: `!poll`, vote bằng client rồi `!poll-results <message-id> true` (invoker
MANAGE_MESSAGES, chỉ bot-owned poll được end); gọi lại khi tally chưa final.
Bỏ true để đọc poll của người khác. Demo cũng đọc voter page đầu tối đa 10.
Fixture synthetic theo schema, tests không HTTP hoặc dữ liệu người thật.

## Phần 15 — Kiểm chứng parity và ví dụ offline

Tất cả 10 doctest legacy từng ignored đã được audit, bổ sung imports/definitions
và sửa API sai (Client::build(builder, handler), không phải ClientBuilder::build).
Các ví dụ chạy offline: đăng ký bot/cog, dựng UI/config và missing-token
validation, không connect Discord hoặc load file môi trường. Phần connect thật
được type-check trong async helper không gọi. Không xóa doctest.

`discord/tests/fixtures/parity` có bốn cặp input/expected JSON cho slash tree
3 levels + contexts/install, embed, poll create và webhook thread/file request.
Chạy `cargo test parity_fixture`: so đầy đủ JSON, giữ order arrays/defaults,
không tolerance hoặc normalization, không thực thi Python/HTTP. Synthetic
fixtures không phải dữ liệu người thật hay chứng minh Discord chấp nhận live.
README cạnh fixtures giải thích nguồn/schema/transport boundary. `!parity-embed`
render input embed đó; phối hợp `/demo nested ping`, `!poll-results`,
`!webhook-thread` để nghiệm thu live theo checklist Đợt 11 cuối FIXES.md.
PORTING_GAPS hiện chỉ giữ platform-limit group làm các khoảng trống còn lại;
các giới hạn API/stack được ghi riêng cùng tính năng đã hoàn thành.

## Part 16 — Polish & sẵn sàng phát hành

### Cog có group: prefix ngang hàng slash

Cog khai `#[cog(group = "prefix")]` gom cả hai phía: `/prefix show` và
`!prefix show`. Gõ trơ `!prefix` sẽ nhận danh sách lệnh con. Lệnh phẳng
trùng tên với group là lỗi đăng ký, không bao giờ bị che lặng lẽ.

### Components V2 interaction response và response builder hợp nhất

`ctx.respond_components_v2(layout).await` trả layout làm chính
interaction response: response đầu tiên khi chưa ack (áp dụng cửa sổ
3 giây của Discord), edit response gốc sau `defer()`/ack, và tin nhắn
kênh bình thường với prefix context. `ctx.edit_response(content).await`
làm tương tự cho content/embed thường.

`ctx.response()` là builder hợp nhất kiểu discord.py:

```rust
ctx.response()
    .content("Pick a topic:")
    .embed(Embed::new().title("Help"))
    .view(HelpPanel)
    .ephemeral(true)
    .send()
    .await?;
```

Setter: `content`, `embed` (lặp được, tối đa 10), `view`,
`components_v2(layout)`, `ephemeral(bool)`, `file(path)` (lặp được,
kiểm tra kích thước). `view(...)` nhận cả interactive view lẫn layout
Components V2 (như `LayoutView` của discord.py), nên
`ctx.response().view(layout).send().await` chạy được; `view` và
`components_v2` dùng chung một slot, lệnh gọi sau thắng. Định tuyến khớp các phương thức hiện có:
response đầu tiên, followup sau ack (Components V2 edit response gốc),
tin nhắn kênh với prefix và ephemeral fallback thành công khai.
Components V2 không kết hợp được với content, embed, view hay file của
builder — `send()` trả lỗi thay vì bỏ field lặng lẽ; đính file vào
layout bằng `ComponentsV2::attachment`. View được box nên không trả
`ViewHandle`; cần handle thì dùng `ctx.send_view(...)`.

### Framework messages, mặc định tiếng Anh

Chuỗi do framework sở hữu (help mặc định, trả lời lỗi mặc định, gợi ý
lệnh không tồn tại, danh sách group) mặc định tiếng Anh và cấu hình
tại một chỗ:

```rust
let bot = Bot::new("!").messages(FrameworkMessages::vietnamese());
```

Field của `FrameworkMessages` là template với marker `{placeholder}`;
ghi đè từng field bằng struct-update syntax. Log sync và lifecycle là
tiếng Anh. Lệnh prefix không tồn tại giờ gợi ý tên gần nhất còn hiện
khi khoảng cách edit nhỏ ("Did you mean `!ping`?"); lệnh hidden không
bao giờ được gợi ý, và không gửi gì khi không có tên nào gần.

### `default_member_permissions`

```rust
#[slash(description = "Edit prefix", default_member_permissions = "MANAGE_GUILD")]
async fn edit(ctx: Context) -> Result<()> { /* ... */ }
```

Cũng dùng được trên `#[hybrid]` và method slash/hybrid trong cog; nhận
một tên hoặc danh sách nối bằng `|`. Tên không hợp lệ là lỗi biên dịch
kèm danh sách tên đúng. Đây chỉ là hiển thị trong picker — vẫn giữ
kiểm tra quyền lúc chạy trong handler.

### Mock context cho test (feature `testing`)

```toml
[dev-dependencies]
discord = { git = "https://github.com/Songjag/DiscordRust", features = ["testing"] }
```

```rust
use discord::testing::MockContext;

let mock = MockContext::builder().author_id(42).args("2 3").build();
handler(mock.context()).await?;
assert_eq!(mock.last_content().as_deref(), Some("sum: 5"));
```

`send`/`reply`/`respond`/`send_ephemeral`/`send_components_v2`/
`respond_components_v2`/`edit_response` được ghi vào `mock.sent()`
thay vì gọi Discord. Feature mặc định tắt nên bản production không
tốn gì.

### Graceful shutdown

Ctrl-C (và SIGTERM trên Unix) dừng nhận lệnh mới, báo background task,
đóng shard và waiter, detach task, rồi chạy hook `on_unload` của mọi
cog trước khi `run()` trả `Ok(())`. Tín hiệu thứ hai buộc thoát ngay
(mã 130).
