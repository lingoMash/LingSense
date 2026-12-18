# 双语站点采用 /en/ 子路径并按浏览器语言自动切换

首页需要同时提供中文与英文，并按浏览器语言自动呈现对应版本。为让两种语言都能被搜索引擎分别收录与分享（同一 URL 前端替换文本会让英文内容无法独立索引），站点采用独立 URL：中文在 `/`，英文在 `/en/`；每页声明 `hreflang`（`zh-CN`、`en`、`x-default` → 中文根）与自指 canonical，各自拥有独立 title、description、OG 封面、JSON-LD、FAQ 与 `llms.txt`。`locale.js` 在首屏渲染前执行：用户手动切换写入 `localStorage`（`lingsense.lang`）后优先于浏览器语言；否则读取 `navigator.languages`，中文环境留在 `/`，其他语言默认跳转 `/en/`，并保留 query 与 hash；搜索引擎与自动化环境（`navigator.webdriver` 或已知 bot UA）一律不跳转，保证两个 URL 都可抓取。页头语言切换是真实 `<a href>`，无 JS 也可用。

## Considered Options

- 单 URL + 前端文案替换：放弃，英文页面无法独立索引，canonical 与分享卡片只能落在一种语言上。
- 英文子域 `en.lingomesh.top`：放弃，权重分散且证书、部署与备案接入成本翻倍；子路径已能满足独立收录与切换。
- 服务端 `Accept-Language` 重定向：放弃，当前为纯静态托管；服务端强制跳转也会阻碍爬虫抓取另一语言版本。
- 只做自动检测、不记忆手动选择：放弃，英文浏览器用户切到中文后每次访问都会被弹回英文。
- 让 `x-default` 指向英文页：放弃，品牌主站与备案主体为中文，默认指向 `/`。

## Consequences

- 中英页面是两份独立静态文件（[site/index.html](../../site/index.html) 与 [site/en/index.html](../../site/en/index.html)），修改内容、导航、ICP 与 JSON-LD 时必须同步两份；FAQ 文案必须各自与同语言 `FAQPage` JSON-LD 逐字一致。
- 多产品迁移时语言路径成对出现：`/en/` ↔ `/`、`/<slug>/` ↔ `/en/<slug>/`；`sitemap.xml` 每个 URL 带一组 `xhtml:link` alternate。
- 自动跳转只作用于双语首页入口；新增非首页路径若需检测，必须同步扩展 `locale.js` 的路径映射并保持「爬虫不跳转」。
- 非中文环境（含未匹配的小语种）默认英文，无语言信息时回到中文根页；根 `llms.txt` 为中文主摘要并链接 `/en/llms.txt`。
