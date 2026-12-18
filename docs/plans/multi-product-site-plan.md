# LingoMesh 多产品站点方案

> 状态：设计定稿，待实施
> 日期：2026-12-18
> 范围：品牌层级、信息架构、页面模板与内容模型、SEO/GEO 规则、现有 `site/` 迁移与演进条件
> 关联决策：[ADR 0003 · 多产品站点采用单域名产品子路径与母品牌背书](../adr/0003-multi-product-site-structure.md)
> 现状基线：[site/index.html](../../site/index.html)（LingSense 单产品首页）

## 1. 背景与已确认决策

LingoMesh 母品牌下有多条**独立产品线**：各自面向不同客户与场景，拥有独立的叙事、定价与商业化节奏；LingoMesh 提供品牌背书、共享技术基因（Rust 原生、权限内建、私有化/国密）与统一的信任入口。当前 `site/` 是 LingSense 的产品首页，暂时占用根路径 `/`。

已确认：

1. 产品关系：独立产品线，母品牌背书（不做统一套件叙事）。
2. 站点形态：单域名 `www.lingomesh.top` + 产品子路径（`/<slug>/`）。
3. 推进方式：先以本方案与 ADR 留档；第二产品立项时再实施门户与迁移。

## 2. 目标与非目标

目标：

- 让 `/` 归位为 LingoMesh 品牌入口，产品页各自承接产品词，避免品牌词与产品词争用同一 URL。
- 复用现有 LingSense 首页已验证的设计令牌、版式语法与 SEO/GEO 设施，多产品只做增量配置，不复制整页。
- 产品保持独立叙事，但访问者在任意产品页都能识别「这是 LingoMesh 的产品」并一键切换。

非目标（本期不做）：

- 不做空壳品牌门户（只有一个产品时保持现状）。
- 不做统一套件打包页、统一账号/登录门户、产品对比或定价页。
- 不为尚未确定的第二产品预建页面或占位内容。

## 3. 信息架构

### 3.1 站点地图

```text
www.lingomesh.top/
├── / · /en/                                LingoMesh 品牌门户（中 / 英）
├── /lingsense/ · /en/lingsense/            LingSense 产品首页（中 / 英）
├── /<product-b>/ · /en/<product-b>/        第二个产品首页（中 / 英）
├── /<slug>/llms.txt · /en/<slug>/llms.txt  产品级 AI 摘要（中 / 英）
├── /assets/                                母标、favicon、设计令牌、站点外壳、共享图片
├── /llms.txt · /en/llms.txt                全站 AI 摘要（中 / 英）
├── /sitemap.xml                            列出门户与全部产品页（含 hreflang alternate）
├── /robots.txt
└── /site.webmanifest                       母品牌名称与图标
```

保留路径（产品 slug 不得占用）：`/products`、`/docs`、`/blog`、`/about`、`/assets`、`/api`。

### 3.2 页面职责

| URL | 角色 | 主关键词 / 搜索意图 | 主要内容 | canonical | 结构化数据 |
|---|---|---|---|---|---|
| `/` | 品牌门户 | LingoMesh、LingoMesh 产品/官网 | 品牌一句话定位、产品矩阵卡片（一句定位、状态、版本/许可、入口）、跨产品共享底座（Rust 原生、权限内建、私有化/国密、审计）、关于/开源入口、统一页脚 | `https://www.lingomesh.top/` | Organization、WebSite（`hasPart` 指向各产品）、ItemList |
| `/lingsense/` | LingSense 产品首页 | LingSense、Rhai 脚本扩展、RBAC、内部工具、私有化部署 | 沿用现有全部版块：首屏 → 定位三卡 → 9 项能力 → 生命周期 → 实机界面 → 深色安全区 → 架构 → 快速开始 → FAQ → CTA | `https://www.lingomesh.top/lingsense/` | SoftwareApplication（`isPartOf` → WebSite、`publisher` → Organization）、FAQPage、BreadcrumbList |
| `/<product-b>/` | 第二个产品首页 | 该产品词 | 同版式语法，内容由产品配置驱动 | 自身路径 | 同 `/lingsense/` 规则 |
| `/<slug>/llms.txt` | 产品级 AI 摘要 | 模型与搜索摘要 | 概念词表、已验证能力、当前边界、FAQ 摘要 | — | — |
| `/llms.txt` | 全站 AI 摘要 | 模型与搜索摘要 | 品牌 + 产品总目录 + 各产品一句话 + 共享事实 | — | — |

### 3.3 品牌层级与导航

- **顶栏锁定组合**：`LingoMesh 母标图片（链接 /）` + 分隔 + `当前产品名` + 产品切换器 + 产品内锚点导航 + CTA。
  - 单产品阶段：`[LingoMesh logo] | LingSense`（现有形态，不加切换器）。
  - 多产品阶段：`[LingoMesh logo] | LingSense ▾`，切换器展开列出全部产品，每项是真实 `<a href="/<slug>/">`；无 JS 时仍可点击或至少可从门户与页脚到达。
- **面包屑**：`LingoMesh › 产品 › LingSense`，配合 BreadcrumbList JSON-LD；单一产品期间可省略或仅展示 `LingoMesh › LingSense`。
- **页脚**：全部产品页共用同一页脚，包含母标、品牌一句话、产品列（各产品链接）、资源列、`© LingoMesh · <产品名>`、Apache 协议说明与 `黔ICP备2025061132号` 备案链接；只增加本产品相关链接，版式不分化。
- **母品牌 logo**：全站页头/页脚使用同一张上传的 LingoMesh 图片 logo；favicon 全站统一取母标图标。产品若有自有标志，采用「母标为主 + 产品名文字或子标」组合，页内仅产品主视觉与 OG 封面可出现产品子标，不替换母标。

## 4. 视觉与模板体系

### 4.1 三层拆分

| 层 | 内容 | 归属 |
|---|---|---|
| 设计令牌 | logo 取色（深海蓝 `#0f2c56`、电光蓝 `#1f6fe0`、青色 `#36c2f0`）、浅底/深底配色、字体栈、间距、圆角、阴影、过渡、对比度下限 | 全站共享 |
| 站点外壳 | header、产品切换器、面包屑、footer + ICP、按钮、eyebrow / section-head、卡片、标签、代码块卡片、FAQ、CTA 带、lightbox、滚动入场 | 全站共享 |
| 产品主题 | 强调色（从各自 logo 取色、仍以深蓝为基底）、首屏主视觉与浮动标签、能力卡、示例代码、截图、Quick Start 命令、FAQ、OG 封面、产品级 llms | 各产品配置 |

- 版式语法沿用现有 LingSense 页面：eyebrow → h2 → lead；3×3 能力卡；左步骤 + 右粘性代码卡；三列实机截图；深色安全区 + 判定链；分层架构图；三列 Quick Start；details FAQ；渐变 CTA 带。
- 产品可调整区块顺序、删减不适用区块（例如没有脚本机制的产品不展示代码卡），但组件外观与无障碍基线不变。
- 对比度基线：正文 ≥ 4.5:1；大号渐变文字终点 ≥ 3:1；带白字的按钮与编号渐变最亮不超过 `#1f6fe0`（当前 `--grad-btn` 已按此定义）；移动端 360–390px 不允许横向溢出，代码块只在自身容器内滚动。

### 4.2 产品内容模型

每个产品一份配置，字段与现有页面区块一一对应：

| 字段 | 说明 |
|---|---|
| `slug` / `name` | 路径段（小写稳定，发布后不复用）与显示名 |
| `relationship` | 固定 `independent`（独立产品线，母品牌背书） |
| `tagline` / `summary` | 一句话定位与 60 字内摘要（门户卡片与 meta 复用） |
| `meta.title` / `meta.description` / `meta.keywords` | 每产品独立，不与其他产品或门户重复 |
| `accent` | 产品强调色（可选；缺省沿用母品牌蓝青） |
| `hero` / `stats` | 首屏标题、lead、CTA、数据点、主截图与浮动标签 |
| `capabilities[]` | 能力卡（标题、描述、标签、图标） |
| `workflow` | 步骤与示例文件（可选） |
| `screenshots[]` | 图片、alt、标题、说明 |
| `security` / `architecture` | 可引用产品自有内容，或启用「共享底座」区块 |
| `quickstart` | 环境要求、步骤、命令、注意事项 |
| `faq[]` | 与 FAQPage JSON-LD 同源生成，保证文案一致 |
| `status` / `version` / `license` / `links` | 成熟度、版本、许可与入口 |
| `assets` | 产品截图、OG 封面（1200×630，含母标锁定组合） |

### 4.3 生成方式与目录归属

- **单产品阶段**：维持 [site/](../../site/index.html) 手写静态页现状，不引入构建步骤。
- **产品 ≥2 个**：用一份数据生成静态 HTML，不手抄多份 `index.html`。
  - 生成器优先用仓库已有的 Node（无运行时依赖的单脚本即可）；产物仍是纯静态 HTML/CSS/JS，零外部字体与 CDN。
  - 出现文档、博客、多语言或产品数 >3 时，再评估 Astro 等静态框架；设计令牌与零外部依赖约束不变。
- **归属**：多产品站跨出单个产品范围，建议放到 LingoMesh 品牌仓库或独立 `website` 仓库；产品仓库只保留产品事实来源（README、docs、screenshots）与品牌素材。目录示意：

```text
website/
├── content/products/lingsense.json
├── src/styles/tokens.css · shell.css · components.css
├── src/templates/… 或 build.mjs
├── public/assets/img/…（母标、favicon、共享图片）
├── public/lingsense/…（产品截图、OG 封面）
└── dist/（index.html、lingsense/index.html、robots.txt、sitemap.xml、llms.txt）
```

- **过渡**：第二产品立项前，`site/` 继续留在 LingSense 仓库；实施迁移时整体迁出，不在两处各留一份。

## 5. SEO / GEO 规范

- **关键词分工**：`/` 只承接 `LingoMesh` 品牌词与「LingoMesh 产品/官网」导航意图；产品词只放在 `/<slug>/` 的 title、H1、description 与正文；门户描述产品时只写一句摘要，避免重复内容与关键词内耗。
- **唯一性硬约束**：每页唯一 H1、唯一 title、唯一 description；canonical 指向自身绝对地址，`og:url` 与 canonical 一致；产品页不复用根域 OG 图，必须独立生成（含母标 + 产品名 + 域名，1200×630）。
- **URL 规则**：`/<slug>/` 短顶层路径，斜杠结尾一致；slug 与产品名绑定且发布后不复用；避开 §3.1 的保留路径。
- **结构化数据**：
  - 全站每页包含 Organization（`@id` 为 `https://www.lingomesh.top/#organization`，logo 指向母标）与 WebSite（`@id` 为 `...#website`）。
  - 门户：`ItemList` / `hasPart` 列各产品 URL；产品：`SoftwareApplication`（`isPartOf` → WebSite、`publisher` → Organization、`featureList`、`softwareVersion`、`license`）+ `FAQPage`（与可见 FAQ 文案逐字一致）+ `BreadcrumbList`。
  - 只声明页面可见且仓库可验证的能力；未交付模块不得写入 `featureList`（例如 LingSense 的 Agent 运行时、MCP 与调度）。
- **抓取与发现**：`sitemap.xml` 列出全部规范 URL（门户 + 各产品页），每次产品页变更更新 `lastmod`；`robots.txt` 单份并指向 sitemap；产品切换器、面包屑、页脚均为真实 `<a href>`；内链形成「门户 ↔ 产品 ↔ 共享底座」主题簇。
- **GEO（llms.txt）**：
  - 根 `llms.txt` 为总目录：品牌一句话 + 产品清单（名称、定位一句、URL、产品级 llms 链接）+ 共享事实（品牌、备案、许可、技术栈）+「当前边界」。
  - `/<slug>/llms.txt` 为产品详情：概念词表、已验证能力、当前边界、FAQ 摘要；与页面正文事实一致。
  - 现有根目录 `llms.txt` 是 LingSense 专用内容，迁移时必须拆为「根总目录 + `/lingsense/llms.txt`」，避免根摘要只描述一个产品。
- **双语（中 / 英，已生效）**：中文在根路径（`/`、`/<slug>/`），英文在 `/en/` 子路径（`/en/`、`/en/<slug>/`）；每对页面互指 `hreflang`（`zh-CN`、`en`、`x-default` → 中文根）并各自 canonical，独立 title / description / OG 封面 / JSON-LD / FAQ / `llms.txt`。浏览器语言自动跳转、手动选择持久化、爬虫不跳转与双份 `llms.txt` 规则见 [ADR 0004](../adr/0004-bilingual-site-routing-and-language-detection.md)。新增产品必须同时提供中英两页并同步 `sitemap.xml` 的 `xhtml:link` alternate；不在多产品同期增加第三种语言，避免测试矩阵膨胀。
- **发布检查**：title/description 唯一；canonical 与 `og:url` 一致；JSON-LD 可解析且 FAQ 一致；图片 alt 非空；sitemap 与 llms.txt 已更新；页脚 ICP 存在且链接到 `https://beian.miit.gov.cn/`。

## 6. 现有 `site/` 迁移方案（第二产品立项时执行）

1. **在品牌仓库建立门户 `/`**：品牌首屏（LingoMesh 定位一句话 + 品牌事实）、产品矩阵卡片（LingSense 卡片含一句定位、版本/许可、缩略图、进入按钮）、跨产品共享底座（Rust 原生、权限内建、私有化与国密、可审计）、关于与统一页脚。
2. **将现有 LingSense 页迁至 `/lingsense/`**：
   - `index.html` 与 `en/index.html` 分别移至 `lingsense/index.html` 与 `en/lingsense/index.html`，共享 CSS/JS/图片移至 `/assets/`；两页语言切换链接同步指向 `/lingsense/` 与 `/en/lingsense/`，并扩展 `locale.js` 的路径映射；
   - 绝对地址字段（canonical、hreflang、`og:url`、`og:image`、Twitter image、JSON-LD 的 `url` / `@id` / logo / `publisher` 引用）改为 `https://www.lingomesh.top/lingsense/`；
   - 资源路径按站点根路径（`/assets/...`）调整；`site.webmanifest` 仍指向根；
   - `<title>` 与 H1 保留产品词；`SoftwareApplication.@id` 改为 `/lingsense/#software`；Organization 与 WebSite 沿用全局 `@id`；新增 BreadcrumbList；
   - 顶栏加母标回 `/` 的链接、面包屑与产品切换器；页脚产品列加入门户与其他产品。
3. **AI 摘要与站点地图**：按语言拆分 `llms.txt`（`/llms.txt` + `/lingsense/llms.txt`，以及 `/en/llms.txt` + `/en/lingsense/llms.txt`）；`sitemap.xml` 增加门户与产品页并为每个 URL 补 `xhtml:link` alternate；`robots.txt`、`site.webmanifest` 保持母品牌。
4. **已上线情况处理**：若 `/` 已上线并被收录，改版前记录搜索表现；上线后提交新 sitemap 并观察；门户首屏显著链接 LingSense；`/#features` 等旧锚点落到门户属于可接受降级，不进 301 范围（`/` 仍是有效门户）。
5. **验收**：沿用现有检查——HTML 标签与锚点、JSON-LD 解析、FAQ 与结构化数据逐字一致、本地资源 200、无控制台报错、桌面 1440 / 平板 820 / 手机 360–390 无横向溢出、对比度达标。

## 7. 新增产品接入清单

- [ ] 确认产品名、slug（避开保留路径）、版本、许可、定位与强调色
- [ ] 补齐产品配置与素材（截图、OG 封面、alt）
- [ ] 门户新增产品卡片；注册产品切换器；产品页加面包屑
- [ ] 更新 `sitemap.xml`、根 `llms.txt`、`/<slug>/llms.txt`
- [ ] 运行 §5 发布检查与移动端、结构化数据回归
- [ ] 若产品由独立产品线转为独立品牌，触发 §8 的拆分评估

## 8. 演进与拆分条件

- **保持单域子路径**，直到出现以下任一条件再评估子域/独立域名：产品拥有独立品牌与独立公司主体；独立团队需要独立发布与 SLA；需要独立备案主体；产品被独立融资或收购。拆分时必须 301 保留旧路径 12 个月以上，并同步 canonical、sitemap 与搜索平台站点所有权。
- **保持无构建或轻量 Node**，直到出现：文档/博客/多语言、产品数 >3、多人高频编辑同一页面；届时再上静态框架，保留现有设计令牌与零外部依赖约束。

## 9. 未决问题

1. 第二个产品的名称、slug、定位、强调色，以及是否保留其自有 logo。
2. 多产品站的归属仓库（LingoMesh 品牌仓库 vs 独立 `website` 仓库）与发布方式（Nginx / 对象存储 / Pages）。
3. 是否需要英文版及 hreflang 策略。
4. 是否需要博客、文档中心或定价页；如需，是否与产品页同期建设。
5. 各产品是否允许自定义导航项；当前假定共用统一站点外壳，仅内容区块可增删。
