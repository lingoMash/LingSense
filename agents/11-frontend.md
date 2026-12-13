# PC 端前端

> AGENTS.md 子规范（检索入口见仓库根目录 AGENTS.md）。本文件只约束 `web/` 管理台的框架用法、主题与样式组织；项目定位、技术选型与目录结构以项目自身文档为准。

## 1. 框架手册

PC 管理台使用 Vue 3 + Vite + TypeScript + Naive UI。组件 API、主题变量与示例以本地离线手册为准，新增组件、调整主题或排查样式前先查手册，不凭记忆写 API。

- 手册索引：[INDEX.md](file:///D:/ai_pro/LingoMesh/docs/naive-ui/INDEX.md)
- 组件文档：`D:\ai_pro\LingoMesh\docs\naive-ui\components\<slug>.md`
- 指南文档：`D:\ai_pro\LingoMesh\docs\naive-ui\docs\<slug>.md`

## 2. 主题与样式

- 颜色、圆角、间距、字体等全局样式统一通过 `n-config-provider` 的 `theme-overrides` 定义；亮暗两套 token 同步维护，不在页面里散落硬编码色值。
- 页面自定义区块需要读取 Naive 主题变量时，根节点使用 `n-el`；否则 `--card-color`、`--divider-color` 等变量不会向下继承。
- 内容区间距由布局壳统一提供，页面内部不重复叠加外层 padding；卡片优先使用细描边 + 轻投影，避免默认无边框卡片失去轮廓。
- 主题色可被用户覆盖时，派生色（hover / pressed / 浅色底）必须由主色统一计算，不允许各组件各自硬编码。

## 3. 文案与可访问性

- 用户可见文案遵循 [10-i18n-time.md](10-i18n-time.md)：中英双语同步维护，不写死在组件模板里。
- 正文与背景对比度不低于 4.5:1，辅助文字与表头不低于 3:1；纯装饰元素才允许更低对比度。
- 交互元素保留键盘可达性与可见焦点态；动画遵守 `prefers-reduced-motion`。
