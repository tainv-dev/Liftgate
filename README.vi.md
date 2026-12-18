# Liftgate

[English](./README.md) · **Tiếng Việt**

Liftgate là gateway chạy trên máy cùng một plugin cho Antigravity, giúp bạn dùng model của riêng mình ngay trong Google Antigravity App 2.0, IDE và CLI chính chủ:

- API key: OpenAI, Anthropic, OpenRouter, DeepSeek và nhiều nhà cung cấp khác.
- LLM chạy trên máy: Ollama, LM Studio, vLLM, llama.cpp.
- Gói ChatGPT của bạn: Free, Plus, Pro hoặc Team.

Model của bạn hiện trong bảng chọn model của Antigravity, cạnh Gemini và Claude gốc, kèm các mức suy nghĩ riêng. Chúng cũng dùng được làm Orchestrator, Executor và trong `/swarm`. Antigravity không bị sửa file nào, và mọi lưu lượng chỉ đi qua `127.0.0.1:24180` trên máy bạn.

Liftgate 2.0 là bản viết lại bằng Rust của [MoonAGY](https://moonio.vn/moonagy). Khi nâng cấp từ MoonAGY, cài đặt cũ được tự động chuyển sang.

<p align="center">
  <img src="./docs/images/liftgate-model-picker.jpg" alt="Bảng chọn model của Antigravity có GPT-6.3-Astra, GPT-6.2-Astra, GPT-6.2-Sol và một model DeepSeek từ Liftgate nằm cạnh Gemini và Claude, đang mở menu mức suy nghĩ Low, Medium, High, Extra, Max" width="460" />
</p>

| Liftgate Studio: bật/tắt model | Liftgate Studio: mức dùng, cache và quota |
| :---: | :---: |
| <img src="./docs/images/liftgate-studio-models.jpg" alt="Tab Models của Liftgate Studio với các provider DeepSeek, ChatGPT Subscription và XingChi, mỗi model có công tắc bật/tắt, Test và Configure" width="420" /> | <img src="./docs/images/liftgate-studio-usage.jpg" alt="Tab Usage của Liftgate Studio: 373 request, tỉ lệ trúng cache 95,8%, từng provider, thanh context window và biểu đồ lưu lượng 24 giờ" width="420" /> |

## Liftgate làm được gì

- **Nói được mọi chuẩn API phổ biến.** Request Gemini của Antigravity được dịch sang Anthropic Messages (có prompt cache và adaptive thinking), OpenAI Chat Completions hoặc OpenAI Responses API.
- **Dùng gói ChatGPT của bạn.** Đăng nhập bằng Codex OAuth hoặc nhập `~/.codex/auth.json`. Nhiều tài khoản có thể chia tải: dùng hết tài khoản này mới sang tài khoản khác, hoặc xoay vòng, và tự tạm nghỉ khi gặp HTTP 429. Studio hiện quota 5 giờ và quota tuần của từng tài khoản theo thời gian thực. Tuỳ chọn tự đánh thức (mặc định tắt) gửi một request rất nhỏ bằng model rẻ để phiên 5 giờ của tài khoản chưa dùng bắt đầu đếm ngược ngay.
- **Hiểu từng model.** Model đã biết được đặt sẵn context và mức suy nghĩ đúng. Ví dụ `gpt-6.3-astra` có context 272K và các mức Low tới Max trong bảng chọn. Ultra và Persistent của ChatGPT là chế độ của ứng dụng Codex (tự chia việc, làm việc dài hạn), không phải mức suy luận riêng, nên Liftgate gửi chúng dưới dạng Max. Model mới mà tài khoản được dùng sẽ được thêm bằng **Fetch & add models**, còn những model bạn đã tắt vẫn giữ nguyên trạng thái tắt.
- **Liftgate Studio ngay trong Antigravity.** Một panel bên cạnh, gồm 5 tab:
  - **Models:** bật/tắt từng model.
  - **Usage:** request, tỉ lệ trúng cache, độ trễ, token, chi phí ước tính và quota.
  - **Connect:** thêm provider và tài khoản ChatGPT.
  - **More:** hoạt động, định tuyến và tích hợp.
  - **Advanced:** mở khoá Orchestrator và gỡ plugin.
- **Tìm và kiểm tra model chạy trên máy.** Liftgate tự quét Ollama, LM Studio, vLLM, llama.cpp, và kiểm tra model gọi tool được thật hay không (**Test tools**).
- **Cung cấp dữ liệu qua MCP.** Các tool MCP chỉ đọc (`liftgate_status`, `liftgate_stats`, `liftgate_routes`) cho agent xem số liệu gateway trực tiếp.

## An toàn tài khoản và Điều khoản Antigravity

Mục 6 trong [Điều khoản bổ sung của Antigravity](https://antigravity.google/terms/) cấm các công cụ lấy OAuth token hoặc quota Google của Antigravity ra dùng bên ngoài client chính chủ. Liftgate làm theo chiều ngược lại:

- Bạn vẫn dùng Antigravity App, IDE hoặc CLI chính chủ. `Antigravity.exe`, `app.asar` và `language_server` không bao giờ bị sửa, nên app vẫn cập nhật bình thường.
- Liftgate không đọc, không lưu và không gửi OAuth token Google của bạn. Request tới Gemini và Claude gốc đi thẳng theo phiên đăng nhập Antigravity như thường.
- Liftgate đưa model của bạn vào, nên nó bổ sung tài nguyên chứ không tiêu quota Google.
- Lưu lượng chỉ đi trong máy. Key nằm trong file chỉ bạn đọc được, và nội dung prompt không bao giờ được ghi ra đĩa. `liftgate uninstall` trả lại mọi cài đặt từ các bản sao lưu `.liftgate.bak` tạo lúc cài.

## Cài đặt

### Windows, từ mã nguồn

Cần [Rust](https://rustup.rs). Node.js chỉ cần nếu bạn muốn cài extension cho Antigravity IDE.

```powershell
git clone https://github.com/tainguyenwork9/Liftgate.git
cd Liftgate
powershell -ExecutionPolicy Bypass -File .\scripts\build-and-install.ps1
```

Script này làm các việc sau:

- Build `liftgate.exe` vào `%LOCALAPPDATA%\liftgate\bin`.
- Cho gateway tự chạy khi đăng nhập (`Startup\liftgate.vbs`) và tự chạy lại nếu nó bị crash.
- Đồng bộ model vào Antigravity.
- Cài plugin Liftgate Studio và extension cho IDE.
- Trỏ Antigravity vào gateway qua biến môi trường User (`CLOUD_CODE_URL`, `GOOGLE_GEMINI_BASE_URL`, `AICODE_ENDPOINT_URL` và một `GEMINI_API_KEY` giữ chỗ), giống MoonAGY.

Sau đó mở lại Antigravity như bình thường (taskbar, desktop hoặc Start Menu), không cần shortcut riêng. Nếu bạn đã tự đặt giá trị cho các biến này thì Liftgate không ghi đè, và `liftgate uninstall` chỉ xoá những biến do Liftgate ghi. Antigravity IDE đọc cấu hình định tuyến từ settings của nó.

Các biến này chỉ được đặt khi gateway đang chạy. `liftgate stop` xoá chúng, nên Antigravity mở sau đó dùng backend gốc của nó; lần `liftgate serve` tiếp theo (hoặc lần đăng nhập sau) sẽ đặt lại. Nếu gateway cứ crash ngay khi khởi động, hoặc `liftgate.exe` bị xoá mà không chạy `liftgate uninstall`, script lúc đăng nhập cũng xoá chúng.

> Vì là biến cho cả tài khoản, các chương trình khác cũng thấy chúng khi gateway đang chạy. Chương trình dùng `GOOGLE_GEMINI_BASE_URL` (ví dụ Gemini CLI) sẽ đi qua Liftgate. Chương trình chỉ đọc `GEMINI_API_KEY` sẽ nhận khoá giữ chỗ `liftgate-local` và bị Google từ chối. Nếu bạn có khoá Gemini API riêng, hãy đặt `GEMINI_API_KEY` bằng khoá đó: Liftgate giữ nguyên và Antigravity vẫn chạy.

> Hãy chạy bộ cài trong cửa sổ PowerShell hoặc Windows Terminal bình thường. Một số app dạng gói (ví dụ terminal nằm bên trong app tải từ Microsoft Store) chuyển mọi file ghi vào `AppData` sang một thư mục riêng. Nếu cài từ đó, lúc đăng nhập Windows sẽ không tìm thấy `liftgate.exe`.

### Linux và macOS, từ mã nguồn

```bash
git clone https://github.com/tainguyenwork9/Liftgate.git && cd Liftgate/gateway
./install.sh              # hoặc: make setup
```

Trên Linux, gateway chạy dưới dạng systemd user service; trên macOS, dạng LaunchAgent.

### Bản dựng sẵn

Cài hoặc cập nhật mà không cần Rust, từ [bản phát hành mới nhất](https://github.com/tainguyenwork9/Liftgate/releases/latest). Script kiểm tra mã SHA-256 và cập nhật được cả khi Liftgate đang chạy:

```powershell
irm https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.ps1 | iex
```

```bash
curl -fsSL https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.sh | bash
```

### Nâng cấp từ MoonAGY

Cứ cài Liftgate như trên. Lần chạy đầu, Liftgate sẽ:

- Chuyển cài đặt và tài khoản ChatGPT từ thư mục `moonagy` sang `liftgate`.
- Gỡ binary, dịch vụ nền, plugin Antigravity và shell hook cũ của `moonagy`.
- Ghi lại các mục model mà Antigravity nhận từ gateway, nên các model cũ vẫn chạy dưới tên mới.

#### Khác gì so với MoonAGY

Mọi thứ MoonAGY 1.3 làm được vẫn còn, cùng định dạng config, API quản trị và cờ CLI. Khác biệt chính:

| | MoonAGY 1.3 (Go) | Liftgate 2.0 (Rust) |
|---|---|---|
| `gpt-6.3-astra` | Bị ChatGPT ẩn (phiên bản Codex client cũ) | Có, kèm context và các mức suy nghĩ |
| Mức suy nghĩ cao nhất | Extra (`xhigh`) | **Max**; Ultra và Persistent được gửi thành Max thay vì báo lỗi |
| Nhiều model hơn 32 ô của bảng chọn | Các model cuối bị cắt | Model nào cũng có ít nhất một mục; Studio liệt kê các mức bị bỏ |
| Định tuyến trên Windows | Biến môi trường vẫn còn khi gateway tắt | Chỉ đặt khi gateway chạy; `liftgate stop` trả Antigravity về backend gốc |
| Gateway bị crash | Nằm im | Script lúc đăng nhập tự chạy lại |
| Cập nhật plugin khi Antigravity đang mở | Lỗi vì file bị khoá | Cập nhật tại chỗ |
| Chỉ gỡ plugin | Chỉ có `uninstall --purge` (xoá luôn cài đặt) | `liftgate uninstall-plugin` hoặc nút trong Studio |
| Tài khoản ChatGPT | Pool và quota | Thêm `chatgpt usage` và tuỳ chọn tự đánh thức |
| Sửa config ngoài Studio | Phải khởi động lại gateway | Tự nhận trong vòng một giây |

## Kết nối provider

### Trong Liftgate Studio

1. Trong Antigravity, mở **Plugins → liftgate → Liftgate Studio → Open in Side Pane**.
2. Vào **Connect** và chọn một cách:
   - **Add API provider:** chọn preset, nhập base URL và API key, bấm **Fetch** để chọn model, rồi **Test** hoặc **Test tools** để kiểm tra.
   - **Detect local:** tìm Ollama, LM Studio, vLLM hoặc llama.cpp đang chạy trên máy.
   - **ChatGPT Sign-in:** bấm **+ Add account** (hoặc **Import ~/.codex**), rồi **Fetch & add models**. Thêm nhiều tài khoản nếu muốn tự xoay vòng.
3. Bấm **Save & Apply**. Nếu model mới chưa hiện trong bảng chọn của Antigravity, bấm biểu tượng làm mới ở đầu bảng chọn.
4. Hằng ngày, dùng **Models** để bật/tắt model và **Usage** để xem mức dùng và quota.

### Bằng dòng lệnh (lệnh nào cũng có `--json`)

```bash
# Tìm model chạy trên máy và thêm vào Antigravity
liftgate detect-local --add --sync

# Thêm provider mà không để lộ key trong lịch sử terminal
liftgate add-provider --preset openrouter --api-key-env OPENROUTER_API_KEY \
  --model anthropic/claude-sonnet-4.5 --sync

# Kiểm tra model gọi tool được không
liftgate test-tools --provider openrouter --model anthropic/claude-sonnet-4.5

# Đăng nhập ChatGPT rồi thêm (hoặc làm mới) danh sách model
liftgate chatgpt login
liftgate chatgpt models --add --sync

# Kiểm tra toàn bộ: config, tài khoản, đồng bộ Antigravity và gọi thử từng provider
liftgate doctor
```

Các preset: `anthropic`, `openai`, `openai-responses`, `openrouter`, `deepseek`, `deepseek-v4`, `groq`, `together`, `fireworks`, `gemini`, `qwen`, `zai`, `kimi`, `ollama`, `lmstudio`, `chatgpt`.

Gateway nhận thay đổi trong file config trong vòng một giây, nên các lệnh trên có hiệu lực ngay, không cần khởi động lại.

## Dùng Claude

Liftgate không đưa gói Claude Pro hay Max (hoặc tài khoản Claude Code) vào Antigravity. Hãy dùng Claude theo một trong các cách sau:

- **Model Claude có sẵn của Antigravity:** vẫn dùng như cũ, Liftgate để nguyên.
- **API key Anthropic:** `liftgate add-provider --preset anthropic --api-key-env ANTHROPIC_API_KEY --sync`, hoặc **Connect → Add API provider → Anthropic** trong Studio.
- **OpenRouter:** `--preset openrouter --model anthropic/claude-sonnet-4.5`.
- **Amazon Bedrock hoặc Google Vertex AI:** đặt một proxy tương thích OpenAI hoặc Anthropic (ví dụ LiteLLM) phía trước, rồi thêm bằng `--api openai-compatible` (hoặc `anthropic-messages`) và `--base-url` của proxy.

## Các lệnh

| Lệnh | Tác dụng |
|---|---|
| `liftgate serve` / `liftgate stop` | Chạy gateway tại `127.0.0.1:24180`, hoặc dừng nó |
| `liftgate add-provider` | Thêm hoặc cập nhật provider và model |
| `liftgate detect-local [--add] [--sync]` | Tìm Ollama, LM Studio, vLLM, llama.cpp trên máy |
| `liftgate test-tools --provider <id>` | Kiểm tra model xử lý được lệnh gọi tool của Antigravity |
| `liftgate chatgpt <login\|import-codex\|status\|models\|usage\|pool\|enable\|disable\|reset-cooldown\|use\|logout>` | Quản lý tài khoản ChatGPT, quota, xoay vòng và model |
| `liftgate agy [--model …]` | Mở phiên `agy` CLI đi qua Liftgate |
| `liftgate sync-antigravity [--remove [--ide-only]] [--unlock-orchestrator]` | Thêm hoặc gỡ Liftgate khỏi Antigravity App, IDE và CLI (`--ide-only`: chỉ IDE) |
| `liftgate status` / `liftgate doctor` | Xem trạng thái, hoặc chạy kiểm tra toàn bộ |
| `liftgate install` / `liftgate uninstall [--purge]` | Cài hoặc gỡ dịch vụ nền và phần tích hợp |
| `liftgate install-plugin` / `liftgate uninstall-plugin` | Cài, cập nhật hoặc gỡ plugin Liftgate Studio |
| `liftgate mcp` | Chạy MCP server chỉ đọc |

## Gỡ plugin Studio

Để gỡ Liftgate Studio (bảng điều khiển, MCP server, rules và skill) khỏi Antigravity mà vẫn giữ gateway và định tuyến:

- **Studio:** **Advanced → Remove plugin from Antigravity**. Khi Antigravity đang mở (Windows giữ thư mục plugin), việc gỡ sẽ chờ, và gateway gỡ xong ngay khi bạn đóng Antigravity. Bấm **Keep the plugin** để huỷ.
- **Dòng lệnh:** `liftgate uninstall-plugin`.

Cả hai cách đều xoá luôn các mục Antigravity ghi về plugin, kể cả những mục plugin MoonAGY cũ để lại. Cài lại bằng `liftgate install-plugin`. Muốn gỡ Liftgate hoàn toàn thì dùng `liftgate uninstall --purge` hoặc `scripts\uninstall.ps1`.

## Tuỳ chọn: Orchestrator cho gói miễn phí

Một số gói Antigravity không có model Orchestrator. Liftgate có thể thêm một mục Orchestrator chạy bằng model của bạn. **Mặc định tắt.**

Bật bằng một trong hai cách:

- **Studio:** **Advanced → Unlock Orchestrator mode**, bấm **Save & Apply**, rồi khởi động lại Antigravity.
- **Dòng lệnh:** `liftgate sync-antigravity --unlock-orchestrator`. Dùng `--unlock-orchestrator=false` để tắt.

Khi đã bật:

- Bảng chọn model có thêm mục **Orchestrator**, chạy bằng model đầu tiên của bạn có vai trò orchestrator.
- Model Liftgate được xếp đầu danh sách Orchestrator và Executor.
- Bạn vẫn chọn được model gốc trong *Orchestrator Settings*.

## Xử lý sự cố

- **Lúc đăng nhập báo "Windows Script Host … liftgate.vbs … The system cannot find the file specified".** Windows không thấy `liftgate.exe`, thường do đã cài từ terminal nằm trong một app dạng gói. Hãy chạy lại bộ cài trong cửa sổ PowerShell bình thường.
- **Thiếu model trong bảng chọn.** Kiểm tra model đang bật ở tab **Models** của Studio, rồi bấm biểu tượng làm mới ở đầu bảng chọn model của Antigravity.
- **Thiếu mức suy luận trong bảng chọn.** Antigravity chỉ có 32 ô cho model tuỳ chỉnh. Khi bật nhiều model, Liftgate bỏ bớt các mức xa mức mặc định nhất của từng model, và Studio liệt kê các mức bị bỏ ở **More → Integration**. Hãy tắt những model không dùng.
- **Vẫn còn tab "MoonAGY Studio" cũ.** Đóng tab đó. Muốn xoá hết những gì Antigravity còn nhớ về plugin cũ, chạy `liftgate uninstall-plugin` rồi `liftgate install-plugin`.
- **Thông báo "the plugin files were updated in place; restart Antigravity".** Lúc cập nhật Antigravity đang mở. Khởi động lại Antigravity để nạp Studio mới.
- **Antigravity không kết nối được backend.** Chạy `liftgate doctor`. Nếu gateway đang tắt, chạy `liftgate serve`, hoặc chạy `liftgate stop` để Antigravity dùng backend gốc, rồi mở lại Antigravity.
- **Lỗi khác.** Chạy `liftgate doctor`. Lệnh này kiểm tra config, tài khoản ChatGPT, việc đồng bộ Antigravity, và gửi một request thử ngắn tới từng provider. Kết quả không bao giờ hiện API key hay token, nên có thể dán thẳng vào issue.

## Cách hoạt động

```mermaid
flowchart LR
    A["Antigravity App / IDE / CLI"] -->|"Request Gemini"| B["Liftgate (127.0.0.1:24180)"]
    A -->|"Danh mục model"| C["Danh mục kèm model Liftgate + vai trò"]
    B --> D["Guardrails + định tuyến"]
    D --> E["Bộ dịch giao thức + replay cache\n(Anthropic / OpenAI Chat / Responses)"]
    E -->|"HTTPS, chặn SSRF"| F["API key / LLM trên máy / tài khoản ChatGPT"]
    C -.->|"Giữ nguyên"| G["Gemini / Claude / GPT gốc"]
    B --> H["Liftgate Studio + MCP"]
```

## Đóng góp

1. Fork repo và tạo nhánh từ `main`.
2. Trong `gateway/`, chạy `make lint test` (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`).
3. Mỗi pull request nên gọn một việc, và có test cho thay đổi về giao thức, xác thực hoặc đồng bộ.

Khi báo lỗi với một provider hoặc một phiên bản Antigravity, hãy kèm kết quả `liftgate doctor --json`.

## Ghi công và giấy phép

Liftgate do [tainguyenwork9](https://github.com/tainguyenwork9) duy trì. Dự án bắt đầu là bản viết lại bằng Rust của MoonAGY do [moonio.vn](https://moonio.vn) phát triển. Phần hỗ trợ Orchestrator/Executor (tuỳ chọn) ban đầu do [MinhBienK2](https://github.com/MinhBienK2) đóng góp cho MoonAGY.

Phát hành theo [giấy phép MIT](./LICENSE).
