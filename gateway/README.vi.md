<p align="right">
  <a href="README.md">English</a> · <strong>Tiếng Việt</strong>
</p>

# moonagy

[![CI](https://github.com/tainguyenwork9/Liftgate/actions/workflows/ci.yml/badge.svg)](https://github.com/tainguyenwork9/Liftgate/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/tainguyenwork9/Liftgate?sort=semver)](https://github.com/tainguyenwork9/Liftgate/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Stars](https://img.shields.io/github/stars/tainguyenwork9/Liftgate?style=social)](https://github.com/tainguyenwork9/Liftgate/stargazers)

Gateway cục bộ và sidecar plugin cho Google Antigravity do [moonio.vn](https://moonio.vn) phát triển. Công cụ này giúp bạn đưa API key riêng, Local LLM (Ollama, LM Studio, vLLM, llama.cpp) và tài khoản ChatGPT (Free, Plus hoặc Pro) vào dùng thẳng trong Google Antigravity chính chủ (App 2.0, IDE và CLI).

Model tự thêm xuất hiện ngay cạnh Gemini và Claude gốc trong danh sách chọn model, trong cả hai ô Orchestrator và Executor, cũng như chạy được trong `/swarm`. Không sửa file binary của Antigravity, toàn bộ lưu lượng đi qua `127.0.0.1:24180` ngay trên máy của bạn.

<p align="center">
  <img src="docs/images/moonagy-studio-usage.jpg" alt="Danh sách model Antigravity với GPT-6-Luna và các mức thinking ở bên trái; tab Usage của MoonAGY Studio hiển thị Minimax, Qwen và 2 tài khoản ChatGPT OAuth kèm thanh quota trực tiếp ở bên phải" width="840" />
  <br />
  <em>Danh sách model có mức thinking của MoonAGY (trái) và tab Usage của MoonAGY Studio kèm quota trực tiếp từng tài khoản ChatGPT (phải).</em>
</p>

## Độ an toàn và Điều khoản Antigravity

Điều nhiều người quan tâm nhất trước khi cài công cụ liên quan đến Antigravity là rủi ro tài khoản. Dưới đây là ranh giới cụ thể đối chiếu trực tiếp với Điều khoản bổ sung chính thức của Google Antigravity ([antigravity.google/terms](https://antigravity.google/terms/)).

Mục 6 trong điều khoản quy định về Acceptable Use, Abuse và Third-Party Wrappers. Mục này cấm các công cụ bên ngoài trích xuất hoặc mượn OAuth token/quota của Antigravity để gọi từ client không chính chủ. Google cũng nêu rõ rằng nếu phát sinh xử lý vi phạm theo điều khoản Antigravity thì phạm vi bị tách riêng cho dịch vụ Antigravity / Gemini CLI / Code Assist, không ảnh hưởng tới tài khoản Google chung của bạn (Gmail, Drive, Photos, v.v.).

`moonagy` hoạt động theo chiều ngược lại hoàn toàn với các wrapper đó:

- Bạn luôn làm việc trong đúng Google Antigravity App 2.0, IDE hoặc CLI chính chủ. Các file `Antigravity.app`, `app.asar` hay `language_server` không bao giờ bị patch, nên app vẫn tự cập nhật bình thường.
- `moonagy` không đọc, không lưu và không xuất OAuth token Google của bạn. Request tới Gemini hoặc Claude gốc đi thẳng theo phiên đăng nhập chính chủ của Antigravity.
- Thay vì lấy quota Google ra ngoài dùng, `moonagy` đưa tài nguyên bên ngoài của chính bạn vào trong Antigravity (API key riêng, GPU chạy local hoặc tài khoản ChatGPT của bạn), nên thực tế còn giảm tải cho quota Google.
- Gateway chỉ lắng nghe nội bộ tại `127.0.0.1:24180`, không đẩy prompt qua máy chủ trung gian. File lưu key đặt quyền `0600`, không ghi log nội dung prompt ra đĩa, và lệnh `moonagy uninstall` trả nguyên trạng cấu hình từ bản sao lưu `.moonagy.bak`.

## Các tính năng chính

- Dịch giao thức Gemini của Antigravity sang Anthropic Messages (`/v1/messages` hỗ trợ prompt cache trượt và adaptive thinking), OpenAI Chat Completions (`/v1/chat/completions`) và OpenAI Responses API (`/v1/responses`).
- Quản lý pool nhiều tài khoản ChatGPT qua Codex OAuth (dùng được trên gói Free, Plus và Pro) hoặc nhập từ `~/.codex/auth.json`. Hỗ trợ xoay vòng Fill-First hoặc Round-Robin (có sticky window để giữ prompt cache), tự đặt cooldown khi gặp HTTP 429 và xem thanh % quota còn lại kèm thời gian reset của từng tài khoản ngay trong tab `Usage`.
- Chọn model MoonAGY cho cả vai trò Orchestrator lẫn Executor (hoặc ghép chung với Gemini/Claude gốc) và chạy trong `/swarm`. Dữ liệu replay nằm trong `ReplayCache` có giới hạn bộ nhớ phía server thay vì nhét vào trường `thoughtSignature` của Gemini, tránh lỗi `HTTP 400 INVALID_THOUGHT_SIGNATURE` khi đổi model giữa phiên.
- Giao diện sidecar MoonAGY Studio gồm 4 tab (`Models`, `Usage`, `Connect`, `More`) ăn trực tiếp theo theme Sáng/Tối của Antigravity. Gạt công tắc trong `Models` sẽ lưu và áp dụng ngay; tab `Usage` tách số liệu request, tỉ lệ trúng cache, độ trễ, token theo từng provider và từng tài khoản ChatGPT.
- Tự quét Ollama, LM Studio, vLLM và llama.cpp đang chạy trên localhost, chạy bài kiểm tra gọi tool thật (`Test tools` hoặc `moonagy test-tools --json`), và cung cấp bộ MCP tool chỉ đọc (`moonagy_status`, `moonagy_stats`, `moonagy_routes`).

## Hình ảnh thực tế

### Xem Usage theo provider và quota từng tài khoản ChatGPT (tab `Usage`)

Bấm vào từng provider (Minimax, Qwen, ChatGPT Subscription) để mở rộng xem số request, tỉ lệ trúng cache, độ trễ, token và thanh % quota còn lại kèm đếm ngược reset của từng tài khoản ChatGPT.

<p align="center">
  <img src="docs/images/moonagy-studio-usage-gpt.png" alt="Tab Usage của MoonAGY Studio mở rộng mục ChatGPT Subscription hiển thị 2 tài khoản với thanh quota còn 100% và 42% cùng thời gian reset" width="560" />
</p>

### Giao diện MoonAGY Studio (tab `Models`)

Ăn theo theme gốc của Antigravity, gạt bật/tắt là áp dụng ngay, có ô tìm kiếm, nút Test nhanh và gom gọn theo từng nguồn provider.

<p align="center">
  <img src="docs/images/moonagy-studio-models.png" alt="Tab Models mới của MoonAGY Studio hiển thị Minimax, Qwen và ChatGPT Subscription kèm công tắc bật tắt, Test và Configure" width="680" />
</p>

### Đổi model cho cả Orchestrator lẫn Executor

Chọn model MoonAGY (kèm các mức thinking effort) cho cả ô Orchestrator lẫn Executor ngay cạnh Gemini và Claude gốc.

<p align="center">
  <img src="docs/images/orchestrator-executor.png" alt="Cài đặt Orchestrator của Antigravity chọn GPT-6-Luna High làm Orchestrator và Qwen 4 Max High làm Executor kèm menu mức thinking" width="760" />
</p>

### Chạy model MoonAGY ngay trong Antigravity Swarm

Dùng trực tiếp model MoonAGY (như `moonagy/gpt-6-luna`) trong `/swarm` song song với các worker Orchestrator gốc.

<p align="center">
  <img src="docs/images/swarm-moonagy.png" alt="Panel Swarm của Antigravity chạy coordinator moonagy/gpt-6-luna cùng các worker gemini-pro-orchestrator-neon" width="720" />
</p>

## Cài đặt

**Linux / macOS:**

```bash
curl -fsSL https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.sh | bash
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.ps1 | iex
```

Script cài đặt sẽ tải bản [release mới nhất](https://github.com/tainguyenwork9/Liftgate/releases/latest), đối chiếu mã băm SHA-256 với `SHA256SUMS.txt` (tự dừng nếu lệch checksum trừ khi đặt `MOONAGY_SKIP_CHECKSUM=1`), cài dịch vụ nền người dùng (`systemd --user` trên Linux, `LaunchAgent` trên macOS, Startup trên Windows), cài plugin MoonAGY Studio và đồng bộ cho Antigravity App 2.0, IDE và CLI.

<details>
<summary>Tự build từ mã nguồn (cần Rust, cài qua <a href="https://rustup.rs">rustup</a>)</summary>

**Linux / macOS:**

```bash
git clone https://github.com/tainguyenwork9/Liftgate.git && cd Liftgate/gateway
./install.sh              # hoặc: make setup
```

**Windows (PowerShell):**

```powershell
git clone https://github.com/tainguyenwork9/Liftgate.git; cd Liftgate\gateway
.\install.ps1
```

</details>

## Dùng Claude

MoonAGY không proxy token gói thuê bao Claude Pro/Max (hay phiên đăng nhập Claude Code) vào Antigravity. Hãy dùng Claude theo một trong các cách sau:

- **Model Claude có sẵn của Antigravity:** vẫn hoạt động như cũ, MoonAGY chuyển tiếp nguyên vẹn.
- **API key Anthropic:** `moonagy add-provider --preset anthropic --api-key-env ANTHROPIC_API_KEY --sync` (hoặc *Connect → Add API provider → Anthropic* trong Studio).
- **OpenRouter:** `--preset openrouter --model anthropic/claude-sonnet-4.5`.
- **Amazon Bedrock hoặc Google Vertex AI:** chưa có preset dựng sẵn; chạy một proxy tương thích OpenAI hoặc Anthropic (ví dụ LiteLLM) phía trước rồi thêm bằng `--api openai-compatible` (hoặc `anthropic-messages`) kèm `--base-url` của proxy.

## Kết nối provider

### Trên giao diện MoonAGY Studio

1. Mở panel **MoonAGY Studio** trong Antigravity.
2. Vào tab **Connect** và chọn nguồn muốn thêm:
   - **Add API provider:** chọn preset có sẵn (OpenAI, OpenAI Responses, Anthropic, OpenRouter, DeepSeek, Groq, Together, Fireworks, Google AI Studio, Qwen, Z.ai/GLM, Kimi, Ollama, LM Studio), nhập Base URL và API key, rồi bấm **Fetch models** và **Test** / **Test tools**.
   - **Detect local:** tự quét Ollama, LM Studio, vLLM hoặc llama.cpp đang chạy trên máy.
   - **ChatGPT Sign-in:** bấm **+ Add account** (hoặc **Import `~/.codex`**) rồi bấm **Fetch & add models**. Có thể thêm nhiều tài khoản để tự xoay vòng.
3. Bấm **Save & Apply**. Chỉ cần khởi động lại Antigravity khi giao diện báo file cấu hình trên đĩa vừa thay đổi.
4. Hàng ngày quản lý bật/tắt ở tab **Models** và theo dõi số liệu provider cùng quota từng tài khoản GPT ở tab **Usage**.

### Qua dòng lệnh CLI (hỗ trợ `--json`)

```bash
# Tự quét Ollama / LM Studio / vLLM trên máy và đồng bộ vào Antigravity
moonagy detect-local --add --sync --json

# Thêm provider mà không lưu API key trong lịch sử terminal
moonagy add-provider --preset openrouter --api-key-env OPENROUTER_API_KEY \
  --model anthropic/claude-sonnet-4.5 --sync --json

# Kiểm tra khả năng gọi tool
moonagy test-tools --provider openrouter --model anthropic/claude-sonnet-4.5 --json

# Đăng nhập tài khoản ChatGPT (Codex OAuth)
moonagy chatgpt login
moonagy chatgpt models --add --sync

# Kiểm tra trạng thái gateway, đồng bộ và probe trực tiếp từng provider
moonagy doctor --json
```

Các giá trị `--preset` hỗ trợ sẵn: `anthropic`, `openai`, `openai-responses`, `openrouter`, `deepseek`, `groq`, `together`, `fireworks`, `gemini`, `qwen`, `zai`, `kimi`, `ollama`, `lmstudio`, `chatgpt`.

## Các lệnh CLI thường dùng

| Lệnh | Chức năng |
|---|---|
| `moonagy serve` | Chạy gateway nội bộ (`127.0.0.1:24180`) |
| `moonagy add-provider [flags]` | Thêm hoặc cập nhật provider và model không cần tương tác |
| `moonagy detect-local [--add] [--sync]` | Quét Ollama, LM Studio, vLLM và llama.cpp trên localhost |
| `moonagy test-tools --provider <id>` | Kiểm tra gọi tool theo đúng định dạng của Antigravity |
| `moonagy chatgpt <login\|status\|models\|use\|logout>` | Quản lý tài khoản ChatGPT OAuth, pool xoay vòng và model |
| `moonagy agy [--model ...]` | Chạy phiên `agy` CLI tách biệt đi qua `moonagy` |
| `moonagy sync-antigravity [--remove] [--unlock-orchestrator]` | Áp dụng hoặc gỡ tích hợp khỏi App 2.0, IDE và CLI; tùy chọn mở khóa chế độ Orchestrator |
| `moonagy status` / `doctor [--json]` | Xem trạng thái chạy, trạng thái đồng bộ và kết quả probe |
| `moonagy install` / `uninstall [--purge]` | Cài đặt hoặc gỡ sạch dịch vụ nền và các tích hợp |
| `moonagy install-plugin` | Cài hoặc cập nhật plugin MoonAGY Studio cho Antigravity |
| `moonagy mcp` | Chạy MCP server stdio chỉ đọc (`moonagy_status`, `moonagy_stats`, `moonagy_routes`) |

## Tùy chọn dùng MoonAGY làm Orchestrator

Một số tier tài khoản Antigravity không có model Orchestrator gốc trong catalog. Tùy chọn này thêm một entry Orchestrator chạy bằng MoonAGY để bạn có thể dùng model đã cấu hình cho Orchestrator và Swarm. **Mặc định tắt**; khi bật, các model MoonAGY đủ điều kiện được đưa lên đầu danh sách vai trò Orchestrator/Executor. Các model native vốn có trong tài khoản vẫn có thể được chọn thủ công.

Bật bằng một trong các cách:

- **MoonAGY Studio** → tab *Advanced* → bật **Unlock Orchestrator mode (free tiers)** → *Save & Apply*, rồi khởi động lại Antigravity.
- **CLI**: `moonagy sync-antigravity --unlock-orchestrator` (dùng `--unlock-orchestrator=false` để tắt; cũng có trên `moonagy install`).
- **Config**: đặt `antigravity.unlockOrchestrator: true` trong `~/.config/moonagy/config.json`.

Khi bật:

- Catalog được thêm entry `gemini-pro-orchestrator` (enabled) trỏ tới model MoonAGY đầu tiên có role orchestrator → row **Orchestrator** hiện trong model picker và *Orchestrator Settings* hiện ra.
- Model MoonAGY đứng đầu danh sách `orchestrator-model-roles` → **Orchestrator Model** và **Executor Model** tự default về model MoonAGY của bạn, không cần chỉnh tay. Vẫn có thể pin model khác cho từng slot trong *Orchestrator Settings*.
- Request gọi tên placeholder được route tới model MoonAGY role orchestrator.

Khi chọn model MoonAGY đủ điều kiện, request inference được chuyển tới provider đã cấu hình cho model đó. `moonagy` không đọc OAuth token Google và inference MoonAGY không tiêu thụ quota model của Google.

## Kiến trúc

```mermaid
flowchart LR
    A["Antigravity App 2.0 / IDE / CLI"] -->|"Gemini wire"| B["moonagy (127.0.0.1:24180)"]
    A -->|"CloudCode / AICode"| C["Catalog + Vai trò Orchestrator & Executor"]
    B --> D["Guardrails + Smart Router"]
    D --> E["Protocol Translator + ReplayCache\n(Anthropic / OpenAI Chat / Responses)"]
    E -->|"HTTPS + chống SSRF"| F["API Key riêng / Local LLM / Pool ChatGPT"]
    C -.->|"Đi thẳng OAuth gốc"| G["Model Google / Claude / GPT gốc"]
    B --> H["MoonAGY Studio (Models · Usage · Connect · More) + MCP"]
```

Chi tiết kiến trúc, cơ chế bảo mật và các bài học giao thức được ghi tại [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) và [docs/CROSS_PLATFORM.md](docs/CROSS_PLATFORM.md).

## Đóng góp (Contributing)

Hoan nghênh mọi đóng góp về sửa lỗi, preset provider mới, cải thiện giao thức và giao diện:

1. Fork repo và tạo nhánh mới từ `main`.
2. Chạy `make lint test` (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`) trước khi tạo pull request.
3. Giữ mỗi pull request gọn theo một mục tiêu rõ ràng và bổ sung unit test nếu sửa phần giao thức, xác thực hoặc đồng bộ.

Nếu gặp lỗi với một provider hoặc phiên bản Antigravity cụ thể, hãy mở issue kèm kết quả lệnh `moonagy doctor --json` (lệnh này đã che toàn bộ API key và token).

## Người đóng góp (Contributors)

Cảm ơn [MinhBienK2](https://github.com/MinhBienK2) đã đóng góp tùy chọn hỗ trợ Orchestrator/Executor qua [PR #1](https://moonio.vn/moonagy/pull/1).

## Phân phối, tác giả và giấy phép

- **Tác giả & duy trì:** [moonio.vn](https://moonio.vn) (`https://moonio.vn/moonagy`)
- **Phân phối (Distribution):** Bản build sẵn cho Linux, macOS và Windows được phát hành tại [GitHub Releases](https://github.com/tainguyenwork9/Liftgate/releases) kèm `SHA256SUMS.txt`. Bạn được tự do sử dụng, chỉnh sửa, đóng gói và phân phối lại `moonagy` theo điều khoản giấy phép MIT (vui lòng giữ lại thông báo bản quyền và file `LICENSE`).
- **Giấy phép:** [MIT](LICENSE)
