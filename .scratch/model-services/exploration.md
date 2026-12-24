# 模型清单与 WSL Docker 部署探索

- 日期：2026-12-24
- 范围：LingSense 平台模型类型清单、WSL2 Docker 部署可行性、资料识别统一归属外界模型的落地方案
- 状态：WSL 模型服务已部署并验证；平台连接已登记；资料识别代码已按「统一归属外界模型」收紧

## 1. 已确认决策

1. **模型连接是唯一入口**：所有模型（WSL 容器或云端 API）都通过「供应商连接 + 模型」注册，协议族限定 `openai` / `anthropic` / `gemini` / `docling`；平台不内置模型权重，也不内置识别实现。
2. **资料识别统一归属外界模型**：复杂文档 / 表格（`pdf`、`docx`、`pptx`、`xlsx`、`xls`）、图片、音视频的识别全部交给已配置的外部模型（文档解析模型 Docling / 视觉对话模型 / 语音识别模型）；未配置或调用失败时文档直接 `failed` 并记录脱敏原因；本地仅保留 `md` / `txt` / `csv` / `srt` / `vtt` 纯文本读取。
3. **WSL Docker 承接**：Docling Serve（`parse`）、Speaches（`transcription`）、bge-m3（`embedding`，llama.cpp 已有）跑在 WSL2 Docker 中；对话与关系抽取继续使用硅基流动 `Qwen/Qwen3.6-27B`。

## 2. 模型清单

模型类型字典共 7 类（迁移 `20261223000100_knowledge_parse_services.sql`），代码有调用路径的为 4 类（统一模型调用 API 同样只分发这 4 类，`rerank` / `image` / `audio` 返回不支持）：

| 类型 | 平台用途 | 代码状态 | 当前配置 | WSL Docker 方案 |
|---|---|---|---|---|
| `chat` | 智能体对话、关系抽取、图片理解（视觉） | 已实现 | 硅基流动 `Qwen/Qwen3.6-27B` | 保留云端；已有 `qwen3.5-4b-q4_0.gguf` 可本地跑轻量任务 |
| `embedding` | 切片向量化、检索查询向量化 | 已实现（`lingsense-llm/src/embedding.rs`） | **本次切到 WSL bge-m3** | **已在跑**：llama.cpp CUDA 容器 `bge-m3`，端口 4091 |
| `parse` | PDF / DOCX / PPTX / XLSX / XLS / 图片 → Markdown（OCR、表格、公式） | 已实现（`lingsense-llm/src/docling.rs`，协议族 `docling`） | **本次新增** | **本次部署**：Docling Serve CPU 容器 `docling`，端口 4093 |
| `transcription` | 音视频 → 文本 | 已实现（`lingsense-llm/src/transcription.rs`，OpenAI 兼容 `/audio/transcriptions`） | **本次新增** | **本次部署**：Speaches CPU 容器 `speaches`，端口 4094 |
| `rerank` | 检索重排 | 仅字典，无实现（spec 明确 Out of Scope） | — | 暂不部署；将来用 `bge-reranker-v2-m3` 或外部 API |
| `image` | 图像生成 | 仅字典，无调用路径 | — | 不需要 |
| `audio` | 语音（TTS 等） | 仅字典，无调用路径 | — | 不需要 |

## 3. WSL Docker 部署

### 3.1 WSL 环境实测

- WSL2 Ubuntu，Docker 29.6.2；GPU：NVIDIA MX330 **2GB 显存**，驱动 **573.91**；内存 23Gi（可用 21Gi）；8 核；磁盘剩余 916G。
- 网络：`app_net`（172.16.10.0/24）使用静态 IP 约定；开发后端通过 `wslpc` 访问 WSL 服务（见 `.env`）。
- 已有模型容器：`bge-m3`（`llama.cpp:server-cuda-b12124`，`172.16.10.19`，宿主 `4091`，模型 `/data/models_file/models/bge-m3-q8_0.gguf`，`--embeddings --pooling cls`，`/v1/embeddings` 实测 1024 维）。
- 模型文件：`/data/models_file/models/` 下有 `bge-m3-q8_0.gguf`、`qwen3.5-4b-q4_0.gguf`、`qwen2.5-1.5b-instruct-q4_k_m.gguf` 等；启动脚本沿用 `start-*.sh` 风格。

### 3.2 本次新增容器与脚本

| 服务 | 容器名 / 镜像 | 网络与端口 | 关键配置 | 启动脚本 |
|---|---|---|---|---|
| Docling Serve（`parse`） | `docling` / `ghcr.m.daocloud.io/docling-project/docling-serve-cpu:v1.43.0`（官方源 `ghcr.io` / `quay.io` 同版本 `v1.43.0`） | `app_net` 静态 IP `172.16.10.50`；容器 `5001` → 宿主 `4093` | `DOCLING_SERVE_MAX_SYNC_WAIT=300`、`OMP_NUM_THREADS=4`；镜像内置 layout / TableFormer / EasyOCR / RapidOCR 模型；探活 `GET /health` | `/data/models_file/models/start-docling.sh` |
| Speaches（`transcription`） | `speaches` / `ghcr.m.daocloud.io/speaches-ai/speaches:latest-cpu`（官方源 `ghcr.io/speaches-ai/speaches:latest-cpu`） | `app_net` 静态 IP `172.16.10.51`；容器 `8000` → 宿主 `4094` | `HF_ENDPOINT=https://hf-mirror.com`、`HF_HUB_OFFLINE=1`、`TRANSFORMERS_OFFLINE=1`；命名卷 `speaches-hf-cache:/home/ubuntu/.cache/huggingface/hub`；OpenAI 兼容 `/v1/audio/transcriptions` | `/data/models_file/models/start-speaches.sh` |

启动脚本支持 `./start-xxx.sh stop` 停止；`IMAGE` 环境变量可覆盖回官方源。

### 3.3 部署中遇到的坑与处理

- **Docling CUDA 镜像不可用**：官方 `-cu13` 镜像要求驱动 ≥ 580、CUDA 13.2，WSL 驱动为 573.91；且 MX330 2GB 显存放不下 Docling 模型组 → 选 `docling-serve-cpu` CPU 镜像（下载约 1.95G，落盘 6.69G）。
- **官方镜像拉取极慢**：WSL dockerd 走代理 `127.0.0.1:10808`，直接从 `quay.io` / `ghcr.io` 拉取时长时间停在 `Pulling fs layer`；改用 DaoCloud 镜像站 `ghcr.m.daocloud.io` 后约 10MB/s，几分钟完成。
- **huggingface.co 不可直连**：WSL 直连超时；`hf-mirror.com` 可达，但 `model.bin` 会 302 到 `cas-bridge.xethub.hf.co`（约 168KB/s，且易卡住）。
- **容器桥接网络无外网出口**：`speaches` 容器内解析 `hf-mirror.com` 成功但 HTTPS 连接超时，无法用 `POST /v1/models/{id}` 在线下载权重。
- **处理方式（预置权重）**：在 WSL 宿主用 `--network host` 一次性容器处理 HF 缓存卷。huggingface_hub 下载在 50MB 处卡住后，改为：代理只取 `us.aws.cdn.hf.co` 签名地址（`curl -x http://127.0.0.1:10808`），再用 8 段并行 Range 直连 CDN 下载 `model.bin`（483,546,902 字节，秒级完成，sha256 与 `blobs/3e305921…` 一致），写入 `speaches-hf-cache` 卷的 `blobs/` 与 `snapshots/536b0662…/model.bin` 软链；其余 5 个小文件由 hub 缓存保留。`refs/main` = `536b0662742c02347bc0e980a01041f333bce120`。
- **Speaches 模型需显式预置**：`Systran/faster-whisper-small`（约 484MB）下载完成后重启 `speaches` 容器，`GET /v1/models` 即列出该模型。
- **加载模型时会访问 HF 元数据接口并卡住**：即使权重已在本地，`WhisperModel` 加载时仍会请求 `HF_ENDPOINT` 拉取元数据，容器无外网导致请求挂起（首个转写 180s 超时）。启动脚本加 `HF_HUB_OFFLINE=1` 与 `TRANSFORMERS_OFFLINE=1` 后离线加载正常。
- **CPU 转写耗时**：5.4s 英文测试音频首次转写约 32s（含模型加载与语言检测），适合后台异步入库 worker；如后续要求低延迟，可调 `WHISPER__CPU_THREADS=8` / `compute_type=int8` 或换更大模型 / GPU 方案。

### 3.4 未部署项

- **视觉对话模型（图片理解）**：Docling 已覆盖图片 OCR / 表格 / 版面；纯自然图像描述走云端视觉模型。当前硅基流动连接下 `Qwen/Qwen3.6-27B` 是否支持图片输入需在模型能力说明中确认，否则另选视觉模型。2GB 显存不适合在 WSL 跑 VL 模型。
- **rerank / image / audio**：无调用路径，不部署。

## 4. 平台配置（开发库 `lingsense`）

### 4.1 新增供应商连接

| 连接 ID | 连接名 | 供应商 / 协议族 | base_url | 超时 | 凭据 | 备注 |
|---|---|---|---|---|---|---|
| 129486497899347968 | WSL llama.cpp (bge-m3) | `llamacpp` / `openai` | `http://wslpc:4091/v1` | 60000 | 空 | 免凭据；模型标识 `bge-m3` |
| 129486497899347969 | WSL Docling | `docling` / `docling` | `http://wslpc:4093` | 300000 | 空 | 探活 `GET /health`；模型标识 `docling` |
| 129486497899347970 | WSL Speaches | `custom` / `openai` | `http://wslpc:4094/v1` | 300000 | `sk-local`（占位） | Speaches 不校验鉴权；模型标识 `Systran/faster-whisper-small` |

### 4.2 新增模型与知识库设置

| 模型 ID | 模型（`sys_models.model`） | 类型 | 所属连接 |
|---|---|---|---|
| 129486497899347971 | `bge-m3` | `embedding` | WSL llama.cpp (bge-m3) |
| 129486497899347972 | `docling` | `parse` | WSL Docling |
| 129486497899347973 | `Systran/faster-whisper-small` | `transcription` | WSL Speaches |

`kb_settings`：`embedding_model_id` → WSL `bge-m3`；`parse_model_id` → `docling`；`transcription_model_id` → `Systran/faster-whisper-small`；`chat_model_id` 保持硅基流动 `Qwen/Qwen3.6-27B`。

> 配置以 SQL 方式写入开发库，并同步写入 `sys_audit_logs`（`model.connection.create` / `model.create` / `knowledge.settings.update`），与 API 写入口径一致。

## 5. 「资料识别统一归属外界模型」代码收紧（已实施）

### 5.1 现状（`crates/lingsense-knowledge/src/ingest.rs::extract_text`、`parse.rs`）

- 音视频：只走 `transcription` 模型，未配置即失败 —— 已符合。
- 图片：优先 Docling（`parse` 模型），失败或未配置回退视觉对话模型 —— 已符合（两者都是模型连接）。
- 复杂文档 / 表格（`pdf` / `docx` / `pptx` / `xlsx` / `xls`）：配置了 Docling 时优先走外部，**失败或空内容回退本地解析器**；未配置 `parse` 模型时直接走本地解析 —— **不符合**。
- `md` / `txt` / `csv` / `srt` / `vtt`：始终本地纯文本读取。

### 5.2 目标与改动

1. `ingest.rs::extract_text`：
   - `Document` / `Table` 中的 `pdf`、`docx`、`pptx`、`xlsx`、`xls` 必须有已配置的 `parse` 模型；未配置返回 `KnowledgeError::NotConfigured`（文案与音视频缺 `transcription` 对齐），调用失败直接向上传播，文档标记 `failed`。
   - `md` / `txt` / `csv` / `srt` / `vtt` 继续走本地 `parse::parse_document` 纯文本解析。
   - 图片（`DocumentKind::Image`）保持「Docling 优先、失败回退视觉对话模型」；音视频不变。
2. `parse.rs`：
   - `parse_document` 只保留 `md` / `markdown` / `txt` / `srt` / `vtt` / `csv`；删除 `pdf_extract`、`parse_docx`、`parse_pptx`、`parse_spreadsheet`（`calamine`）及其 XML / 压缩包辅助函数与测试。
   - 将 `prefers_external_parse` 更名为 `requires_external_parse`，仅对 `pdf` / `docx` / `pptx` / `xlsx` / `xls` 返回 `true`（图片与音视频为 `false`，由各自模型路径处理）；`classify_extension` 支持列表保持不变。
3. 依赖清理：
   - `crates/lingsense-knowledge/Cargo.toml` 移除 `calamine`、`pdf-extract`、`quick-xml`、`zip`（`csv` 保留）。
   - 根 `Cargo.toml` 移除对应精确锁定项（`pdf-extract = "=0.12.1"`、`calamine = "=0.39.0"`、`quick-xml = "=0.42.0"`、`zip`）。
4. 文档与文案：
   - `web/locales/zh_CN.json` / `en_US.json` 的 `knowledge.settingsHint` 补充：识别类文件（复杂文档、表格、图片、音视频）入库依赖已配置的文档解析 / 语音识别模型。
   - `CONTEXT.md` 相关词条与 ADR 0010 的「本地解析」描述同步收紧（如采纳为硬决策）。
5. 测试：
   - `parse.rs` 单测移除 PDF / DOCX / PPTX / XLSX 本地解析用例，保留文本 / CSV / 字幕用例。
   - 覆盖「未配置 `parse` 模型时复杂文档入库返回可读失败原因」「配置后走 Docling」；提交前执行 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。
6. 影响：已上传但未配置 `parse` 模型的复杂文档重新索引会 `failed`，配置好 `parse` 模型后 `reparse` 即可恢复。
7. 实施结果：`ingest.rs`、`parse.rs`、`models.rs`、`knowledge.rs` 注释、两份 Cargo 清单、`web/locales` 两份文案、`CONTEXT.md` 与 ADR 0010 均已同步；`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`pnpm lint`、`pnpm build` 与两份 locale key 对齐检查全部通过。

## 6. 验证记录

- `bge-m3`：Windows → `http://wslpc:4091/v1/embeddings`，`model=bge-m3`，返回 1024 维向量；容器 `bge-m3` healthy。
- `docling`：`http://wslpc:4093/health` → 200 `{"status":"ok"}`；`/version` → `docling-serve 1.43.0` / `docling 2.159.0`；按适配器请求体 `POST /v1/convert/source`（`to_formats:["md"]`、`do_ocr:true`、`do_table_structure:true`）转换含表格 Markdown，6.0s 返回 Markdown 且表格结构保留。
- `speaches`：容器启动、`GET /health` → 200；`GET /v1/models` 列出 `Systran/faster-whisper-small`；Windows → `http://wslpc:4094/v1/audio/transcriptions`（Bearer `sk-local`，multipart：`file` / `model=Systran/faster-whisper-small` / `response_format=json`）返回 `{"text":"Hello, this is a speech recognition test for the knowledge base."}`，HTTP 200，首次约 31.6s（CPU 含模型加载）。
- 平台配置：`sys_model_connections` 新增 3 行、`sys_models` 新增 3 行、`kb_settings` version 4 → 5（embedding `bge-m3` / parse `docling` / transcription `Systran/faster-whisper-small`，chat 保持 `Qwen/Qwen3.6-27B`）、`sys_audit_logs` 新增 7 行（actor `cli:wsl-model-deploy`）；已用 SQL 联表查询校验。
